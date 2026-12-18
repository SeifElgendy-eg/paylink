//! Observer over RabbitMQ: a published PaymentEvent reaches a subscriber.
//! Needs a broker: runs when AMQP_URL is set (CI has a RabbitMQ service),
//! otherwise it prints "skipped" and passes.

use async_trait::async_trait;
use chrono::Utc;
use paylink::payment_processing::PaymentStatus;
use paylink::shared::events::{
    EventPublisher, EventSubscriber, PaymentEvent, RabbitMqPublisher, consume,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

#[derive(Default)]
struct Recorder(Mutex<Vec<PaymentEvent>>);

#[async_trait]
impl EventSubscriber for Recorder {
    async fn on_event(&self, event: &PaymentEvent) {
        self.0.lock().unwrap().push(event.clone());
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
    tokio::spawn(async move { consume(&consumer_url, &queue, subscriber).await });

    let event = PaymentEvent {
        payment_id: Uuid::new_v4(),
        reference: "PAY-MQ-1".into(),
        customer_account_id: Uuid::new_v4(),
        status: PaymentStatus::Completed,
        reason: None,
        occurred_at: Utc::now(),
    };
    let publisher = RabbitMqPublisher::new(url);

    // The consumer binds its queue asynchronously: publish until it arrives (max 10 s).
    let arrived = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            publisher.publish(event.clone()).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            if let Some(first) = recorder.0.lock().unwrap().first().cloned() {
                return first;
            }
        }
    })
    .await
    .expect("event delivered within 10 s");
    assert_eq!(arrived, event);
}
