//! Observer over RabbitMQ: a published PaymentEvent reaches a subscriber.
//! Needs a broker: runs when AMQP_URL is set (CI has a RabbitMQ service),
//! otherwise it prints "skipped" and passes.

use async_trait::async_trait;
use chrono::Utc;
use paylink::payment_processing::PaymentStatus;
use paylink::shared::events::{
    EventPublisher, EventSubscriber, PaymentEvent, RabbitMqPublisher, SubscriberError, consume,
    declare_queue,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Tests wait 2/4/8 × this between retries instead of 2/4/8 s.
const FAST_RETRY: Duration = Duration::from_millis(10);

#[derive(Default)]
struct Recorder(Mutex<Vec<PaymentEvent>>);

#[async_trait]
impl EventSubscriber for Recorder {
    async fn on_event(&self, event: &PaymentEvent) -> Result<(), SubscriberError> {
        self.0.lock().unwrap().push(event.clone());
        Ok(())
    }
}

#[tokio::test]
async fn published_event_reaches_the_subscriber() {
    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let recorder = Arc::new(Recorder::default());
    let queue = format!("test.{}", Uuid::new_v4());
    let (consumer_url, subscriber) = (url.clone(), recorder.clone());
    tokio::spawn(async move { consume(&consumer_url, &queue, true, FAST_RETRY, subscriber).await });

    let event = PaymentEvent {
        payment_id: Uuid::new_v4(),
        reference: "PAY-MQ-1".into(),
        customer_account_id: Uuid::new_v4(),
        status: PaymentStatus::Completed,
        reason: None,
        bill_amount: paylink::shared::money::dec!(350.00),
        service_fee: paylink::shared::money::dec!(2.50),
        total_amount: paylink::shared::money::dec!(352.50),
        occurred_at: Utc::now(),
    };
    let publisher = RabbitMqPublisher::new(url);

    // The consumer binds its queue asynchronously: publish until it arrives (max 10 s).
    let arrived = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            publisher.publish(event.clone()).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            // The exchange is fanout: parallel tests' events arrive here too.
            let seen = recorder.0.lock().unwrap().clone();
            if let Some(ours) = seen.into_iter().find(|e| e.payment_id == event.payment_id) {
                return ours;
            }
        }
    })
    .await
    .expect("event delivered within 10 s");
    assert_eq!(arrived, event);
}

mod common;

// Observer end to end: a Completed event published to RabbitMQ becomes an SMS
// and a push notification row, through the real consumer wiring.
#[sqlx::test]
async fn event_over_rabbitmq_creates_notifications(pool: sqlx::PgPool) {
    use common::*;
    use paylink::notifications::{NotificationSubscriber, spawn_workers};
    use paylink::shared::clock::FixedClock;

    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let customer = insert_customer(&pool, "01088888888").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(
        &pool,
        customer,
        service,
        "PAY-MQ-2",
        PaymentStatus::Completed,
    )
    .await;
    let sms = FakeSms::default();
    let subscriber = Arc::new(NotificationSubscriber::new(
        pool.clone(),
        Arc::new(sms.clone()),
        Arc::new(FixedClock::at(start_time())),
    ));
    spawn_workers(
        subscriber,
        url.clone(),
        &format!("test.{}", Uuid::new_v4()),
        true,
        FAST_RETRY,
    );

    let publisher = RabbitMqPublisher::new(url);
    let event = event(payment, customer, "PAY-MQ-2", PaymentStatus::Completed);
    let rows = tokio::time::timeout(Duration::from_secs(10), async {
        publisher.publish(event.clone()).await; // the queue may not be bound yet: resend
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let rows: i64 =
                sqlx::query_scalar("SELECT count(*) FROM notifications WHERE payment_id = $1")
                    .bind(payment)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            if rows > 0 {
                return rows;
            }
            publisher.publish(event.clone()).await;
        }
    })
    .await
    .expect("notifications within 10 s");
    assert!(rows >= 1);
    // The event may have been published (and delivered) several times above;
    // give in-flight copies a moment, then expect exactly one SMS + one push.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM notifications WHERE payment_id = $1")
        .bind(payment)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 2, "SMS + push, no duplicates");
    assert_eq!(sms.attempts(), 2);
}

/// Fails the first `fail_times` deliveries of ITS event (like a database
/// outage), then succeeds. Other tests' events (fanout exchange) are ignored.
struct Flaky {
    payment_id: Uuid,
    fail_times: usize,
    calls: Mutex<usize>,
}

#[async_trait]
impl EventSubscriber for Flaky {
    async fn on_event(&self, event: &PaymentEvent) -> Result<(), SubscriberError> {
        if event.payment_id != self.payment_id {
            return Ok(());
        }
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        if *calls <= self.fail_times {
            Err(SubscriberError("database down".into()))
        } else {
            Ok(())
        }
    }
}

fn sample_event(payment_id: Uuid) -> PaymentEvent {
    PaymentEvent {
        payment_id,
        reference: "PAY-MQ-RETRY".into(),
        customer_account_id: Uuid::new_v4(),
        status: PaymentStatus::Failed,
        reason: None,
        bill_amount: paylink::shared::money::dec!(10.00),
        service_fee: paylink::shared::money::dec!(0.00),
        total_amount: paylink::shared::money::dec!(10.00),
        occurred_at: Utc::now(),
    }
}

/// Publishes ONE event to a fresh auto-delete queue and returns the call count
/// once it has stopped changing.
async fn deliveries_until_settled(url: String, subscriber: Arc<Flaky>, expected: usize) -> usize {
    let queue = format!("test.{}", Uuid::new_v4());
    declare_queue(&url, &queue, true).await.unwrap(); // bound before we publish
    RabbitMqPublisher::new(url.clone())
        .publish(sample_event(subscriber.payment_id))
        .await;
    let consumer = subscriber.clone();
    tokio::spawn(async move { consume(&url, &queue, true, FAST_RETRY, consumer).await });
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while *subscriber.calls.lock().unwrap() < expected {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1000)).await; // no extra deliveries
    *subscriber.calls.lock().unwrap()
}

// A failure is retried after a wait, so the event is handled once things recover.
#[tokio::test]
async fn failed_delivery_is_retried_and_handled_later() {
    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let flaky = Arc::new(Flaky {
        payment_id: Uuid::new_v4(),
        fail_times: 1,
        calls: Mutex::new(0),
    });
    assert_eq!(deliveries_until_settled(url, flaky, 2).await, 2);
}

// A message that always fails is given up after 3 redeliveries (4 tries), not looped forever.
#[tokio::test]
async fn always_failing_message_stops_after_three_redeliveries() {
    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let broken = Arc::new(Flaky {
        payment_id: Uuid::new_v4(),
        fail_times: usize::MAX,
        calls: Mutex::new(0),
    });
    assert_eq!(deliveries_until_settled(url, broken, 4).await, 4);
}

/// Always fails ITS event and notes when each try happened.
struct Timed {
    payment_id: Uuid,
    tries: Mutex<Vec<Instant>>,
}

#[async_trait]
impl EventSubscriber for Timed {
    async fn on_event(&self, event: &PaymentEvent) -> Result<(), SubscriberError> {
        if event.payment_id == self.payment_id {
            self.tries.lock().unwrap().push(Instant::now());
        }
        Err(SubscriberError("database down".into()))
    }
}

// A failing event waits 2, 4, 8 × base between tries, so a short database
// outage doesn't use up every try within a few milliseconds.
#[tokio::test]
async fn retries_back_off_2_4_8_times_the_base_delay() {
    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let base = Duration::from_millis(100);
    let timed = Arc::new(Timed {
        payment_id: Uuid::new_v4(),
        tries: Mutex::new(Vec::new()),
    });
    let queue = format!("test.{}", Uuid::new_v4());
    declare_queue(&url, &queue, true).await.unwrap();
    RabbitMqPublisher::new(url.clone())
        .publish(sample_event(timed.payment_id))
        .await;
    let consumer = timed.clone();
    tokio::spawn(async move { consume(&url, &queue, true, base, consumer).await });
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while timed.tries.lock().unwrap().len() < 4 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await; // no fifth try
    let tries = timed.tries.lock().unwrap().clone();
    assert_eq!(tries.len(), 4, "first try + 3 retries");
    let gaps: Vec<Duration> = tries.windows(2).map(|w| w[1] - w[0]).collect();
    for (gap, want) in gaps.iter().zip([200, 400, 800]) {
        assert!(
            *gap >= Duration::from_millis(want),
            "gaps {gaps:?} should be at least 200/400/800 ms"
        );
    }
}

/// Forwards every connection on `listener` to the real broker at `upstream`.
async fn proxy(listener: tokio::net::TcpListener, upstream: String) {
    while let Ok((mut inbound, _)) = listener.accept().await {
        let upstream = upstream.clone();
        tokio::spawn(async move {
            if let Ok(mut outbound) = tokio::net::TcpStream::connect(&upstream).await {
                let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
            }
        });
    }
}

// Broker unreachable when the payment publishes; it comes back; the event
// still arrives (kept in the publisher's queue and retried, not dropped).
#[tokio::test]
async fn event_published_while_broker_is_down_arrives_when_it_is_back() {
    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let real = reqwest::Url::parse(&url).unwrap();
    let upstream = format!(
        "{}:{}",
        real.host_str().unwrap(),
        real.port().unwrap_or(5672)
    );
    // A free port with nothing listening on it = broker unreachable.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut down = real.clone();
    down.set_host(Some("127.0.0.1")).unwrap();
    down.set_port(Some(port)).unwrap();

    let recorder = Arc::new(Recorder::default());
    let queue = format!("test.{}", Uuid::new_v4());
    declare_queue(&url, &queue, true).await.unwrap();
    let (consumer_url, subscriber) = (url.clone(), recorder.clone());
    tokio::spawn(async move { consume(&consumer_url, &queue, true, FAST_RETRY, subscriber).await });

    let event = sample_event(Uuid::new_v4());
    RabbitMqPublisher::new(down.to_string())
        .publish(event.clone())
        .await;
    tokio::time::sleep(Duration::from_millis(1500)).await; // first sends fail

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    tokio::spawn(proxy(listener, upstream)); // broker is back

    let arrived = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let seen = recorder.0.lock().unwrap().clone();
            if let Some(ours) = seen.into_iter().find(|e| e.payment_id == event.payment_id) {
                return ours;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("event delivered after the broker came back");
    assert_eq!(arrived, event);
}

/// RabbitMQ's view of `queue` (passive declare: changes nothing).
async fn inspect(url: &str, queue: &str) -> lapin::Queue {
    let connection = lapin::Connection::connect(url, lapin::ConnectionProperties::default())
        .await
        .unwrap();
    let channel = connection.create_channel().await.unwrap();
    channel
        .queue_declare(
            queue.into(),
            lapin::options::QueueDeclareOptions {
                passive: true,
                ..Default::default()
            },
            lapin::types::FieldTable::default(),
        )
        .await
        .unwrap()
}

async fn consumer_count(url: &str, queue: &str) -> u32 {
    inspect(url, queue).await.consumer_count()
}

/// Messages waiting in `queue`.
async fn queued(url: &str, queue: &str) -> u32 {
    inspect(url, queue).await.message_count()
}

// spawn_workers puts 8 consumers on the notification queue, so a slow SMS
// provider holds up one event, not all of them.
#[sqlx::test]
async fn notification_workers_run_8_consumers_on_one_queue(pool: sqlx::PgPool) {
    use common::*;
    use paylink::notifications::{NotificationSubscriber, spawn_workers};
    use paylink::shared::clock::FixedClock;

    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let queue = format!("test.{}", Uuid::new_v4());
    declare_queue(&url, &queue, true).await.unwrap();
    let subscriber = Arc::new(NotificationSubscriber::new(
        pool,
        Arc::new(FakeSms::default()),
        Arc::new(FixedClock::at(start_time())),
    ));
    spawn_workers(subscriber, url.clone(), &queue, true, FAST_RETRY);
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while consumer_count(&url, &queue).await < 8 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert_eq!(consumer_count(&url, &queue).await, 8);
}

// The same event delivered to several consumers at once (redelivery, or a
// payment that published twice) still sends one SMS and one push: the
// per-payment lock in notify() lets only the first insert rows.
#[sqlx::test]
async fn parallel_consumers_never_double_send(pool: sqlx::PgPool) {
    use common::*;
    use paylink::notifications::{NotificationSubscriber, spawn_workers};
    use paylink::shared::clock::FixedClock;

    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let customer = insert_customer(&pool, "01077777777").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(
        &pool,
        customer,
        service,
        "PAY-MQ-PAR",
        PaymentStatus::Completed,
    )
    .await;
    let sms = FakeSms::default();
    let queue = format!("test.{}", Uuid::new_v4());
    declare_queue(&url, &queue, true).await.unwrap();
    // Fill the queue first, then start the consumers, so 8 of them take a
    // copy at the same moment (published one by one they arrive spread out).
    let publisher = RabbitMqPublisher::new(url.clone());
    let event = event(payment, customer, "PAY-MQ-PAR", PaymentStatus::Completed);
    for _ in 0..10 {
        publisher.publish(event.clone()).await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while queued(&url, &queue).await < 10 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    spawn_workers(
        Arc::new(NotificationSubscriber::new(
            pool.clone(),
            Arc::new(sms.clone()),
            Arc::new(FixedClock::at(start_time())),
        )),
        url,
        &queue,
        true,
        FAST_RETRY,
    );
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while sms.attempts() < 2 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await; // let every copy finish
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM notifications WHERE payment_id = $1")
        .bind(payment)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 2, "one SMS row + one push row");
    assert_eq!(sms.attempts(), 2, "each sent once");
}

/// Messages in `queue`, or None if it doesn't exist (a passive declare of a
/// missing queue closes the channel, so each check uses its own connection).
async fn try_queued(url: &str, queue: &str) -> Option<u32> {
    let connection = lapin::Connection::connect(url, lapin::ConnectionProperties::default())
        .await
        .ok()?;
    let channel = connection.create_channel().await.ok()?;
    channel
        .queue_declare(
            queue.into(),
            lapin::options::QueueDeclareOptions {
                passive: true,
                ..Default::default()
            },
            lapin::types::FieldTable::default(),
        )
        .await
        .ok()
        .map(|q| q.message_count())
}

// The publisher declares and binds the subscriber queues itself, so an event
// the broker confirmed has a queue to land in even if no consumer has run
// since a broker restart (production: NOTIFICATION_QUEUE).
#[tokio::test]
async fn publisher_declares_the_subscriber_queue_before_sending() {
    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let queue = format!("test.publisher.{}", Uuid::new_v4());
    assert_eq!(try_queued(&url, &queue).await, None, "no queue yet");

    let event = sample_event(Uuid::new_v4());
    RabbitMqPublisher::with_queues(url.clone(), vec![queue.clone()])
        .publish(event.clone())
        .await;
    // Wait until the publisher has declared it (a basic_get on a missing
    // queue would close the channel).
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        while try_queued(&url, &queue).await.is_none() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    // The exchange is fanout: once bound, the queue also gets other tests'
    // events, so look for ours instead of counting.
    let connection = lapin::Connection::connect(&url, lapin::ConnectionProperties::default())
        .await
        .unwrap();
    let channel = connection.create_channel().await.unwrap();
    let found = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let got = channel
                .basic_get(
                    queue.as_str().into(),
                    lapin::options::BasicGetOptions { no_ack: true },
                )
                .await;
            match got {
                Ok(Some(message)) => {
                    if paylink::shared::events::decode(&message.data)
                        .is_some_and(|e| e.payment_id == event.payment_id)
                    {
                        return;
                    }
                }
                Ok(None) => tokio::time::sleep(Duration::from_millis(100)).await,
                Err(e) => panic!("queue was never declared: {e}"),
            }
        }
    })
    .await;

    // The queue is durable: remove it whatever happened.
    let cleanup = lapin::Connection::connect(&url, lapin::ConnectionProperties::default())
        .await
        .unwrap();
    cleanup
        .create_channel()
        .await
        .unwrap()
        .queue_delete(queue.as_str().into(), Default::default())
        .await
        .unwrap();
    assert!(found.is_ok(), "our event waited in the declared queue");
}

/// A proxy whose open connections can be frozen: the sockets stay open but no
/// more bytes pass, like a broker that hangs. New connections still work.
#[derive(Default)]
struct Freezer {
    opened: std::sync::atomic::AtomicUsize,
    frozen_below: std::sync::atomic::AtomicUsize,
}

async fn freezing_proxy(
    listener: tokio::net::TcpListener,
    upstream: String,
    freezer: Arc<Freezer>,
) {
    use std::sync::atomic::Ordering::SeqCst;
    while let Ok((inbound, _)) = listener.accept().await {
        let id = freezer.opened.fetch_add(1, SeqCst);
        let Ok(outbound) = tokio::net::TcpStream::connect(&upstream).await else {
            continue;
        };
        let (from_client, to_client) = inbound.into_split();
        let (from_broker, to_broker) = outbound.into_split();
        tokio::spawn(pipe(from_client, to_broker, id, freezer.clone()));
        tokio::spawn(pipe(from_broker, to_client, id, freezer.clone()));
    }
}

async fn pipe(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    id: usize,
    freezer: Arc<Freezer>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = vec![0; 16 * 1024];
    loop {
        let n = match from.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        if id
            < freezer
                .frozen_below
                .load(std::sync::atomic::Ordering::SeqCst)
        {
            std::future::pending::<()>().await; // hold the socket, pass nothing
        }
        if to.write_all(&buf[..n]).await.is_err() {
            return;
        }
    }
}

async fn arrives(recorder: &Recorder, payment_id: Uuid, within: Duration) -> bool {
    tokio::time::timeout(within, async {
        while !recorder
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.payment_id == payment_id)
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .is_ok()
}

// The broker stops answering on an open connection: the sender gives up on
// the confirm after a timeout, reconnects and resends, instead of hanging.
#[tokio::test]
async fn stalled_broker_does_not_hang_the_publisher() {
    let Ok(url) = std::env::var("AMQP_URL") else {
        eprintln!("skipped: AMQP_URL not set");
        return;
    };
    let real = reqwest::Url::parse(&url).unwrap();
    let upstream = format!(
        "{}:{}",
        real.host_str().unwrap(),
        real.port().unwrap_or(5672)
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut via = real.clone();
    via.set_host(Some("127.0.0.1")).unwrap();
    via.set_port(Some(listener.local_addr().unwrap().port()))
        .unwrap();
    let freezer = Arc::new(Freezer::default());
    tokio::spawn(freezing_proxy(listener, upstream, freezer.clone()));

    let recorder = Arc::new(Recorder::default());
    let queue = format!("test.{}", Uuid::new_v4());
    declare_queue(&url, &queue, true).await.unwrap();
    let (consumer_url, subscriber) = (url.clone(), recorder.clone());
    tokio::spawn(async move { consume(&consumer_url, &queue, true, FAST_RETRY, subscriber).await });

    let publisher = RabbitMqPublisher::with_queues(via.to_string(), vec![]);
    let first = sample_event(Uuid::new_v4());
    publisher.publish(first.clone()).await;
    assert!(
        arrives(&recorder, first.payment_id, Duration::from_secs(10)).await,
        "connected"
    );

    use std::sync::atomic::Ordering::SeqCst;
    freezer
        .frozen_below
        .store(freezer.opened.load(SeqCst), SeqCst); // the broker hangs
    let second = sample_event(Uuid::new_v4());
    publisher.publish(second.clone()).await;
    assert!(
        arrives(&recorder, second.payment_id, Duration::from_secs(15)).await,
        "resent on a new connection after the confirm timed out"
    );
}
