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
