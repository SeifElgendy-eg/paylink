//! Observer pattern contract (Track 4 owns the implementations).
//! Payment Processing publishes; Notifications and Reconciliation subscribe.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

use crate::payment_processing::PaymentStatus;
use crate::shared::money::Money;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaymentEvent {
    pub payment_id: Uuid,
    pub reference: String,
    pub customer_account_id: Uuid,
    pub status: PaymentStatus,
    /// Clear reason for failures/rejections (goes into the SMS).
    pub reason: Option<String>,
    /// FR-22: the SMS / push shows these.
    pub bill_amount: Money,
    pub service_fee: Money,
    pub total_amount: Money,
    pub occurred_at: DateTime<Utc>,
}

/// Use the one in `AppState::events`.
///
/// Publish only AFTER the payment's database transaction has committed. The
/// notification consumer treats "payment doesn't exist" as permanent and drops
/// the event, so an event published inside a still-open transaction can arrive
/// before the payment row is visible and the customer never gets an SMS.
#[async_trait]
pub trait EventPublisher: Send + Sync {
    /// Must never block or fail the payment. Log errors, don't return them up.
    async fn publish(&self, event: PaymentEvent);
}

/// A subscriber couldn't handle an event right now (e.g. its database is
/// down). The consumer waits and tries again, a few times.
#[derive(Debug, thiserror::Error)]
#[error("subscriber failed: {0}")]
pub struct SubscriberError(pub String);

impl From<sqlx::Error> for SubscriberError {
    fn from(e: sqlx::Error) -> Self {
        Self(e.to_string())
    }
}

#[async_trait]
pub trait EventSubscriber: Send + Sync {
    async fn on_event(&self, event: &PaymentEvent) -> Result<(), SubscriberError>;
}

/// In-memory publisher for unit tests: records every published event.
#[derive(Debug, Default, Clone)]
pub struct InMemoryPublisher {
    pub published: Arc<Mutex<Vec<PaymentEvent>>>,
}

#[async_trait]
impl EventPublisher for InMemoryPublisher {
    async fn publish(&self, event: PaymentEvent) {
        self.published.lock().expect("lock poisoned").push(event);
    }
}

// ------------------------------------------------------------ RabbitMQ (Track 4)

/// Fanout exchange every payment event goes to; each subscriber has its own queue.
pub const EXCHANGE: &str = "paylink.payment_events";

/// Publishes payment events to RabbitMQ. `publish` only puts the event in an
/// in-process queue, so a slow or dead broker never delays the payment that
/// published (hard case #5). One sender task owns the connection: it sends
/// events in order, waits for the broker to confirm each one, and keeps
/// retrying the event at the head of the queue until the broker is back.
/// Must be created inside a Tokio runtime (it starts the sender task).
#[derive(Clone)]
pub struct RabbitMqPublisher {
    queue: tokio::sync::mpsc::Sender<PaymentEvent>,
}

/// Events kept while the broker is down; past this, new events are dropped
/// and logged. shortcut: in memory, so a restart during an outage loses the
/// queued events; an outbox table is the upgrade if that matters.
const PUBLISH_QUEUE: usize = 10_000;
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const CONFIRM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const RESEND_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

impl RabbitMqPublisher {
    /// Declares the notification queue on connect (see `with_queues`).
    pub fn new(amqp_url: impl Into<String>) -> Self {
        Self::with_queues(
            amqp_url,
            vec![crate::notifications::NOTIFICATION_QUEUE.to_owned()],
        )
    }

    /// Declares and binds `queues` (durable) every time it connects, so a
    /// confirmed event always has a queue to land in, even right after a
    /// broker restart before any consumer is back.
    pub fn with_queues(amqp_url: impl Into<String>, queues: Vec<String>) -> Self {
        let (queue, events) = tokio::sync::mpsc::channel(PUBLISH_QUEUE);
        tokio::spawn(send_loop(amqp_url.into(), queues, events));
        Self { queue }
    }
}

async fn send_loop(
    url: String,
    queues: Vec<String>,
    mut events: tokio::sync::mpsc::Receiver<PaymentEvent>,
) {
    let mut link = None;
    while let Some(event) = events.recv().await {
        let body = serde_json::to_vec(&event).expect("PaymentEvent serializes");
        while let Err(e) = send(&url, &queues, &mut link, &body).await {
            link = None; // reconnect on the next try
            tracing::warn!(payment_id = %event.payment_id, "payment event not published yet, retrying: {e}");
            tokio::time::sleep(RESEND_AFTER).await;
        }
    }
}

/// Sends one body, connecting first if needed; Ok only once the broker confirms it.
async fn send(
    url: &str,
    queues: &[String],
    link: &mut Option<(lapin::Connection, lapin::Channel)>,
    body: &[u8],
) -> Result<(), String> {
    use lapin::options::{BasicPublishOptions, ConfirmSelectOptions};
    if link.is_none() {
        let (connection, channel) = tokio::time::timeout(CONNECT_TIMEOUT, open(url))
            .await
            .map_err(|_| "connect timed out".to_string())?
            .map_err(|e| e.to_string())?;
        channel
            .confirm_select(ConfirmSelectOptions::default())
            .await
            .map_err(|e| e.to_string())?;
        for queue in queues {
            bind_queue(&channel, queue, false)
                .await
                .map_err(|e| e.to_string())?;
        }
        *link = Some((connection, channel));
    }
    let (_, channel) = link.as_ref().expect("just opened");
    let publish = async {
        channel
            .basic_publish(
                EXCHANGE.into(),
                "".into(),
                BasicPublishOptions::default(),
                body,
                lapin::BasicProperties::default()
                    .with_content_type("application/json".into())
                    .with_delivery_mode(2), // persistent
            )
            .await?
            .await
    };
    // A broker that hangs on an open connection must not stall the sender:
    // give up, reconnect and resend (a duplicate is fine, subscribers dedupe).
    let confirmation = tokio::time::timeout(CONFIRM_TIMEOUT, publish)
        .await
        .map_err(|_| "no confirm from the broker in time".to_string())?
        .map_err(|e| e.to_string())?;
    if confirmation.is_nack() {
        return Err("broker refused the event".into());
    }
    Ok(())
}

/// Connection + channel with the fanout exchange declared.
async fn open(url: &str) -> Result<(lapin::Connection, lapin::Channel), lapin::Error> {
    use lapin::options::ExchangeDeclareOptions;
    let connection =
        lapin::Connection::connect(url, lapin::ConnectionProperties::default()).await?;
    let channel = connection.create_channel().await?;
    channel
        .exchange_declare(
            EXCHANGE.into(),
            lapin::ExchangeKind::Fanout,
            ExchangeDeclareOptions {
                durable: true,
                ..Default::default()
            },
            lapin::types::FieldTable::default(),
        )
        .await?;
    Ok((connection, channel))
}

#[async_trait]
impl EventPublisher for RabbitMqPublisher {
    async fn publish(&self, event: PaymentEvent) {
        let payment_id = event.payment_id;
        if let Err(e) = self.queue.try_send(event) {
            tracing::error!(%payment_id, "payment event dropped: {e}");
        }
    }
}

/// A message body back into an event; None (and a log line) if it isn't one.
pub fn decode(body: &[u8]) -> Option<PaymentEvent> {
    serde_json::from_slice(body)
        .map_err(|e| tracing::warn!("dropping a message that isn't a PaymentEvent: {e}"))
        .ok()
}

/// Retries of a failing event before it is acked (dropped) and logged.
pub const MAX_REDELIVERIES: u32 = 3;

/// Production base delay: retries wait 2, 4 and 8 seconds.
pub const RETRY_BASE: std::time::Duration = std::time::Duration::from_secs(1);

/// Wait before retry number `attempt` (1-based): 2, 4, 8 × `base`.
pub fn retry_delay(attempt: u32, base: std::time::Duration) -> std::time::Duration {
    base * 2u32.pow(attempt)
}

/// Declares `queue` and binds it to the exchange. Durable for production;
/// `auto_delete` (tests) makes a throwaway queue that goes with its consumer.
async fn bind_queue(
    channel: &lapin::Channel,
    queue: &str,
    auto_delete: bool,
) -> Result<(), lapin::Error> {
    use lapin::options::{QueueBindOptions, QueueDeclareOptions};
    use lapin::types::FieldTable;
    channel
        .queue_declare(
            queue.into(),
            QueueDeclareOptions {
                durable: !auto_delete,
                auto_delete,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await?;
    channel
        .queue_bind(
            queue.into(),
            EXCHANGE.into(),
            "".into(),
            QueueBindOptions::default(),
            FieldTable::default(),
        )
        .await
}

/// Creates and binds `queue` without consuming (so events published next are kept).
pub async fn declare_queue(
    amqp_url: &str,
    queue: &str,
    auto_delete: bool,
) -> Result<(), lapin::Error> {
    let (_connection, channel) = open(amqp_url).await?;
    bind_queue(&channel, queue, auto_delete).await
}

/// Binds `queue` to the exchange and hands every event to `subscriber`.
/// On a subscriber error the event stays unacked and is retried after
/// 2, 4 and 8 × `retry_base`; after `MAX_REDELIVERIES` retries it is acked and
/// logged so it can't loop forever. Retrying here (not nack + requeue) keeps
/// the count right when several consumers share the queue, and a crash while
/// waiting still gives the unacked event back to RabbitMQ.
/// Runs until the connection drops; the caller restarts it.
pub async fn consume(
    amqp_url: &str,
    queue: &str,
    auto_delete: bool,
    retry_base: std::time::Duration,
    subscriber: Arc<dyn EventSubscriber>,
) -> Result<(), lapin::Error> {
    use futures_lite::StreamExt;
    use lapin::options::{BasicAckOptions, BasicConsumeOptions, BasicQosOptions};
    use lapin::types::FieldTable;

    let (_connection, channel) = open(amqp_url).await?;
    bind_queue(&channel, queue, auto_delete).await?;
    // One unacked event per consumer, so RabbitMQ hands the next one to a free consumer.
    channel.basic_qos(1, BasicQosOptions::default()).await?;
    let mut deliveries = channel
        .basic_consume(
            queue.into(),
            "paylink".into(),
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await?;
    while let Some(delivery) = deliveries.next().await {
        let delivery = delivery?;
        if let Some(event) = decode(&delivery.data) {
            let mut attempt = 0;
            while let Err(e) = subscriber.on_event(&event).await {
                if attempt == MAX_REDELIVERIES {
                    tracing::error!(payment_id = %event.payment_id, "giving up on event after {MAX_REDELIVERIES} retries: {e}");
                    break;
                }
                attempt += 1;
                tracing::warn!(payment_id = %event.payment_id, attempt, "retrying event: {e}");
                tokio::time::sleep(retry_delay(attempt, retry_base)).await;
            }
        }
        delivery.ack(BasicAckOptions::default()).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payment_processing::PaymentStatus;

    fn event() -> PaymentEvent {
        PaymentEvent {
            payment_id: Uuid::new_v4(),
            reference: "PAY-1".into(),
            customer_account_id: Uuid::new_v4(),
            status: PaymentStatus::Completed,
            reason: None,
            bill_amount: crate::shared::money::dec!(350.00),
            service_fee: crate::shared::money::dec!(2.50),
            total_amount: crate::shared::money::dec!(352.50),
            occurred_at: Utc::now(),
        }
    }

    #[test]
    fn an_event_survives_the_wire_format() {
        let e = event();
        assert_eq!(decode(&serde_json::to_vec(&e).unwrap()), Some(e));
    }

    #[test]
    fn garbage_is_not_an_event() {
        assert_eq!(decode(b"not json"), None);
        assert_eq!(decode(br#"{"payment_id": 1}"#), None);
    }

    // RabbitMQ down: publish returns (nothing to unwrap, no panic) and quickly.
    #[tokio::test]
    async fn publish_with_broker_down_is_logged_not_returned() {
        let publisher = RabbitMqPublisher::new("amqp://guest:guest@127.0.0.1:1/%2f");
        let started = std::time::Instant::now();
        publisher.publish(event()).await;
        publisher.publish(event()).await;
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn retries_wait_twice_as_long_each_time() {
        let base = std::time::Duration::from_secs(1);
        assert_eq!(
            [1, 2, 3].map(|attempt| retry_delay(attempt, base)),
            [2, 4, 8].map(std::time::Duration::from_secs)
        );
    }
}
