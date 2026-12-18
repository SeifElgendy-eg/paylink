//! Shared helpers for Track 4's DB tests (notifications, reconciliation).
#![allow(dead_code)] // each test file uses a different subset

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use paylink::notifications::{Channel, SendError, SmsClient};
use paylink::payment_processing::PaymentStatus;
use paylink::shared::events::PaymentEvent;
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

pub fn start_time() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 18, 10, 0, 0).unwrap()
}

/// Fake SMS/push provider: records every attempt; `down` makes it fail like a 503.
#[derive(Default, Clone)]
pub struct FakeSms {
    pub down: Arc<Mutex<bool>>,
    pub attempts: Arc<Mutex<Vec<(String, Channel, String)>>>,
}

impl FakeSms {
    pub fn down() -> Self {
        let fake = Self::default();
        *fake.down.lock().unwrap() = true;
        fake
    }

    pub fn attempts(&self) -> usize {
        self.attempts.lock().unwrap().len()
    }
}

#[async_trait]
impl SmsClient for FakeSms {
    async fn send(&self, to: &str, channel: Channel, message: &str) -> Result<(), SendError> {
        self.attempts
            .lock()
            .unwrap()
            .push((to.into(), channel, message.into()));
        if *self.down.lock().unwrap() {
            Err(SendError("503 provider unavailable".into()))
        } else {
            Ok(())
        }
    }
}

pub async fn insert_customer(pool: &PgPool, phone: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO accounts (full_name, phone_number, email, password_hash, role, verification_level)
         VALUES ('Test Customer', $1, $1 || '@test.local', 'hash', 'CUSTOMER', 'BASIC') RETURNING id",
    )
    .bind(phone)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// shortcut: Track 2's seed migration (billers) isn't merged yet, so tests insert
/// their own biller; switch to the seeded ElectroCo once it lands (AGENTS rule 14).
pub async fn insert_biller_service(pool: &PgPool, code: &str) -> (Uuid, Uuid) {
    let biller_id: Uuid = sqlx::query_scalar(
        "INSERT INTO billers (name, code, protocol, adapter_key, is_active)
         VALUES ($1, $1, 'REST', 'electroco', true) RETURNING id",
    )
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap();
    let service_id = sqlx::query_scalar(
        "INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount, is_active)
         VALUES ($1, 'Electricity bill', '[\"meter_number\"]', 1.00, 5000.00, true) RETURNING id",
    )
    .bind(biller_id)
    .fetch_one(pool)
    .await
    .unwrap();
    (biller_id, service_id)
}

/// Test fixture: a payment already in `status` (as Payment Processing would leave it).
pub async fn insert_payment(
    pool: &PgPool,
    customer: Uuid,
    service: Uuid,
    reference: &str,
    status: PaymentStatus,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO payments (customer_account_id, biller_service_id, reference, idempotency_key,
             request_hash, biller_input_data, bill_amount, service_fee, total_amount, status)
         VALUES ($1, $2, $3, $3, repeat('a', 64), '{\"meter_number\": \"12345678\"}',
                 350.00, 2.50, 352.50, $4) RETURNING id",
    )
    .bind(customer)
    .bind(service)
    .bind(reference)
    .bind(status)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub fn event(
    payment_id: Uuid,
    customer: Uuid,
    reference: &str,
    status: PaymentStatus,
) -> PaymentEvent {
    PaymentEvent {
        payment_id,
        reference: reference.into(),
        customer_account_id: customer,
        status,
        reason: None,
        // same amounts insert_payment stores
        bill_amount: paylink::shared::money::dec!(350.00),
        service_fee: paylink::shared::money::dec!(2.50),
        total_amount: paylink::shared::money::dec!(352.50),
        occurred_at: start_time(),
    }
}

pub async fn insert_support(pool: &PgPool, phone: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO accounts (full_name, phone_number, email, password_hash, role, verification_level)
         VALUES ('Support Agent', $1, $1 || '@test.local', 'hash', 'SUPPORT', 'VERIFIED') RETURNING id",
    )
    .bind(phone)
    .fetch_one(pool)
    .await
    .unwrap()
}
