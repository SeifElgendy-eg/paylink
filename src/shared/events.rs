//! Observer pattern contract (Track 4 owns the implementations).
//! Payment Processing publishes; Notifications and Reconciliation subscribe.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

use crate::payment_processing::PaymentStatus;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaymentEvent {
    pub payment_id: Uuid,
    pub reference: String,
    pub customer_account_id: Uuid,
    pub status: PaymentStatus,
    /// Clear reason for failures/rejections (goes into the SMS).
    pub reason: Option<String>,
    pub occurred_at: DateTime<Utc>,
}

#[async_trait]
pub trait EventPublisher: Send + Sync {
    /// Must never block or fail the payment. Log errors, don't return them up.
    async fn publish(&self, event: PaymentEvent);
}

#[async_trait]
pub trait EventSubscriber: Send + Sync {
    async fn on_event(&self, event: &PaymentEvent);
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
pub struct RabbitMqPublisher {}

impl RabbitMqPublisher {
    pub fn new(_amqp_url: impl Into<String>) -> Self {
        Self {}
    }
}

#[async_trait]
impl EventPublisher for RabbitMqPublisher {
    async fn publish(&self, _event: PaymentEvent) {
        todo!()
    }
}

/// A message body back into an event; None (and a log line) if it isn't one.
pub fn decode(_body: &[u8]) -> Option<PaymentEvent> {
    todo!()
}

/// Binds `queue` to the exchange and hands every event to `subscriber`.
/// Runs until the connection drops; the caller restarts it.
pub async fn consume(
    _amqp_url: &str,
    _queue: &str,
    _subscriber: Arc<dyn EventSubscriber>,
) -> Result<(), lapin::Error> {
    todo!()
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
}
