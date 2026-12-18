//! Shared helpers for Track 4's DB tests (notifications, reconciliation).
#![allow(dead_code)] // each test file uses a different subset

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use http_body_util::BodyExt;
use paylink::notifications::{Channel, SendError, SmsClient};
use paylink::payment_processing::PaymentStatus;
use paylink::shared::events::PaymentEvent;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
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

/// Insert a customer and its EGP wallet (every account has one).
pub async fn insert_customer(pool: &PgPool, phone: &str) -> Uuid {
    sqlx::query_scalar(
        "WITH new_account AS (
             INSERT INTO accounts (full_name, phone_number, email, password_hash, role, verification_level)
             VALUES ('Test Customer', $1, $1 || '@test.local', 'hash', 'CUSTOMER', 'BASIC')
             RETURNING id
         ), new_wallet AS (
             INSERT INTO wallets (account_id) SELECT id FROM new_account
         )
         SELECT id FROM new_account",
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

// ---------------------------------------------------------------- Track 1 helpers

/// The app built from a `#[sqlx::test]` pool.
pub fn app(pool: PgPool) -> Router {
    paylink::app::build_router(paylink::app::AppState::from_pool(pool))
}

pub fn bearer(token: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {token}")).expect("valid header"),
    );
    headers
}

pub fn json_request(
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("valid request"),
        None => builder.body(Body::empty()).expect("valid request"),
    }
}

pub async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.expect("router call");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, body)
}

pub async fn register(
    app: &Router,
    phone: &str,
    email: &str,
    password: &str,
) -> (StatusCode, Value) {
    send(
        app,
        json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": "Test User",
                "phone_number": phone,
                "email": email,
                "password": password,
            })),
        ),
    )
    .await
}

pub async fn login(app: &Router, identifier: &str, password: &str) -> (StatusCode, Value) {
    send(
        app,
        json_request(
            "POST",
            "/auth/login",
            None,
            Some(json!({ "identifier": identifier, "password": password })),
        ),
    )
    .await
}

/// Register a customer and log in; returns `(account_id, token)`.
pub async fn register_customer(app: &Router, phone: &str) -> (Uuid, String) {
    let email = format!("{phone}@test.local");
    let (status, body) = register(app, phone, &email, "password123").await;
    assert_eq!(status, StatusCode::CREATED, "register failed: {body}");
    let account_id = body["account_id"]
        .as_str()
        .expect("account_id")
        .parse()
        .expect("uuid");
    let (status, body) = login(app, &email, "password123").await;
    assert_eq!(status, StatusCode::OK, "login failed: {body}");
    (
        account_id,
        body["token"].as_str().expect("token").to_string(),
    )
}

/// Register a customer, promote it to SUPPORT in the database, then log in.
pub async fn register_support(app: &Router, pool: &PgPool, phone: &str) -> (Uuid, String) {
    let (account_id, _) = register_customer(app, phone).await;
    sqlx::query(
        "UPDATE accounts SET role = 'SUPPORT', verification_level = 'VERIFIED' WHERE id = $1",
    )
    .bind(account_id)
    .execute(pool)
    .await
    .expect("promote to support");
    let email = format!("{phone}@test.local");
    let (status, body) = login(app, &email, "password123").await;
    assert_eq!(status, StatusCode::OK, "support login failed: {body}");
    (
        account_id,
        body["token"].as_str().expect("token").to_string(),
    )
}

pub async fn wallet_id(pool: &PgPool, account_id: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT id FROM wallets WHERE account_id = $1")
        .bind(account_id)
        .fetch_one(pool)
        .await
        .expect("wallet")
}

/// Put money in a wallet without going through the endpoint.
pub async fn seed_top_up(pool: &PgPool, account_id: Uuid, amount: rust_decimal::Decimal) -> Uuid {
    let wallet_id = wallet_id(pool, account_id).await;
    let reference = format!("TOPUP-{}", Uuid::new_v4());
    let top_up_id: Uuid = sqlx::query_scalar(
        "INSERT INTO top_ups (wallet_id, amount, method, reference)
         VALUES ($1, $2, 'SIMULATED_CARD', $3) RETURNING id",
    )
    .bind(wallet_id)
    .bind(amount)
    .bind(&reference)
    .fetch_one(pool)
    .await
    .expect("top up");
    sqlx::query(
        "INSERT INTO ledger_entries (wallet_id, top_up_id, type, amount, reference)
         VALUES ($1, $2, 'TOP_UP', $3, $4)",
    )
    .bind(wallet_id)
    .bind(top_up_id)
    .bind(amount)
    .bind(&reference)
    .execute(pool)
    .await
    .expect("top-up ledger row");
    top_up_id
}
