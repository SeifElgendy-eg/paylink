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

#[async_trait]
pub trait EventPublisher: Send + Sync {
    /// Must never block or fail the payment. Log errors, don't return them up.
    async fn publish(&self, event: PaymentEvent);
}

/// A subscriber couldn't handle an event right now (e.g. its database is
/// down). The consumer requeues the event and tries again, a few times.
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

/// Publishes payment events to RabbitMQ. Connects lazily and reconnects after
/// a failure; a publish failure is logged, never returned (hard case #5).
/// The send runs in the background, so a slow or dead broker never delays
/// the payment that published.
#[derive(Clone)]
pub struct RabbitMqPublisher {
    inner: Arc<PublisherInner>,
}

struct PublisherInner {
    url: String,
    /// Connection kept next to its channel so it isn't dropped.
    link: tokio::sync::Mutex<Option<(lapin::Connection, lapin::Channel)>>,
}

const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

impl RabbitMqPublisher {
    pub fn new(amqp_url: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(PublisherInner {
                url: amqp_url.into(),
                link: tokio::sync::Mutex::new(None),
            }),
        }
    }
}

impl PublisherInner {
    async fn send(&self, body: &[u8]) -> Result<(), String> {
        use lapin::options::BasicPublishOptions;
        let mut link = self.link.lock().await;
        if link.is_none() {
            let opened = tokio::time::timeout(CONNECT_TIMEOUT, open(&self.url))
                .await
                .map_err(|_| "connect timed out".to_string())?
                .map_err(|e| e.to_string())?;
            *link = Some(opened);
        }
        let (_, channel) = link.as_ref().expect("just opened");
        let sent = channel
            .basic_publish(
                EXCHANGE.into(),
                "".into(),
                BasicPublishOptions::default(),
                body,
                lapin::BasicProperties::default()
                    .with_content_type("application/json".into())
                    .with_delivery_mode(2), // persistent
            )
            .await;
        if let Err(e) = sent {
            *link = None; // reconnect next time
            return Err(e.to_string());
        }
        Ok(())
    }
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
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let body = serde_json::to_vec(&event).expect("PaymentEvent serializes");
            if let Err(e) = inner.send(&body).await {
                tracing::error!(payment_id = %event.payment_id, "payment event not published: {e}");
            }
        });
    }
}

/// A message body back into an event; None (and a log line) if it isn't one.
pub fn decode(body: &[u8]) -> Option<PaymentEvent> {
    serde_json::from_slice(body)
        .map_err(|e| tracing::warn!("dropping a message that isn't a PaymentEvent: {e}"))
        .ok()
}

/// Redeliveries of a failing message before it is acked (dropped) and logged.
pub const MAX_REDELIVERIES: u32 = 3;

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
/// On a subscriber error the event is nacked and requeued; after
/// `MAX_REDELIVERIES` it is acked and logged so it can't loop forever.
/// Runs until the connection drops; the caller restarts it.
pub async fn consume(
    amqp_url: &str,
    queue: &str,
    auto_delete: bool,
    subscriber: Arc<dyn EventSubscriber>,
) -> Result<(), lapin::Error> {
    use futures_lite::StreamExt;
    use lapin::options::{BasicAckOptions, BasicConsumeOptions, BasicNackOptions};
    use lapin::types::FieldTable;

    let (_connection, channel) = open(amqp_url).await?;
    bind_queue(&channel, queue, auto_delete).await?;
    let mut deliveries = channel
        .basic_consume(
            queue.into(),
            "paylink".into(),
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await?;
    // Failures per message body. shortcut: in memory, so a restart resets the
    // count (still bounded); fine for one consumer per queue.
    let mut failures: std::collections::HashMap<Vec<u8>, u32> = Default::default();
    while let Some(delivery) = deliveries.next().await {
        let delivery = delivery?;
        let Some(event) = decode(&delivery.data) else {
            delivery.ack(BasicAckOptions::default()).await?;
            continue;
        };
        match subscriber.on_event(&event).await {
            Ok(()) => {
                failures.remove(&delivery.data);
                delivery.ack(BasicAckOptions::default()).await?;
            }
            Err(e) => {
                let count = failures.entry(delivery.data.clone()).or_default();
                *count += 1;
                if *count > MAX_REDELIVERIES {
                    tracing::error!(payment_id = %event.payment_id, "giving up on event after {MAX_REDELIVERIES} redeliveries: {e}");
                    failures.remove(&delivery.data);
                    delivery.ack(BasicAckOptions::default()).await?;
                } else {
                    tracing::warn!(payment_id = %event.payment_id, attempt = *count, "requeueing event: {e}");
                    delivery
                        .nack(BasicNackOptions {
                            requeue: true,
                            ..Default::default()
                        })
                        .await?;
                }
            }
        }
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
