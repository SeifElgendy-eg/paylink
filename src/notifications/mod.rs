//! Notifications — OWNER: Track 4 (Person 4)
//! Table: notifications
//! FRs: FR-22, FR-23   Pattern: OBSERVER (subscribes to PaymentEvent)
//! Hard case #5: SMS outage never blocks or rolls back a payment.
//! 3 retries, then UNDELIVERED. Use shared::clock for retry timing in tests.

pub mod routes;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

use crate::shared::clock::Clock;
use crate::shared::events::{EventSubscriber, PaymentEvent};

/// Retries after the first attempt, before a notification is UNDELIVERED (FR-23).
pub const MAX_RETRIES: i16 = 3;
/// Wait between attempts.
pub const RETRY_AFTER: Duration = Duration::minutes(1);

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, utoipa::ToSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Channel {
    Sms,
    Push,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, utoipa::ToSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotificationStatus {
    Pending,
    Sent,
    /// Last attempt failed; another is due at `next_retry_at`.
    Failed,
    Undelivered,
}

/// One row of `notifications`, as `GET /notifications` returns it.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct Notification {
    pub id: Uuid,
    pub payment_id: Uuid,
    pub channel: Channel,
    pub recipient: String,
    pub message: String,
    pub status: NotificationStatus,
    pub retry_count: i16,
    pub next_retry_at: Option<DateTime<Utc>>,
    pub sent_at: Option<DateTime<Utc>>,
}

#[derive(Debug, thiserror::Error)]
#[error("notification provider failed: {0}")]
pub struct SendError(pub String);

/// The SMS / push provider. Real one: `HttpSmsClient`; tests use a fake.
#[async_trait]
pub trait SmsClient: Send + Sync {
    async fn send(&self, to: &str, channel: Channel, message: &str) -> Result<(), SendError>;
}

/// Calls the provider's `POST {SMS_URL}/send` (docs/contracts/mock-billers.md).
pub struct HttpSmsClient {}

impl HttpSmsClient {
    pub fn new(_base_url: impl Into<String>) -> Self {
        Self {}
    }
}

#[async_trait]
impl SmsClient for HttpSmsClient {
    async fn send(&self, _to: &str, _channel: Channel, _message: &str) -> Result<(), SendError> {
        todo!()
    }
}

/// Customer text for a payment event; None for states nobody is told about.
pub fn message_for(_event: &PaymentEvent) -> Option<String> {
    todo!()
}

/// Status and next retry time after a failed attempt, given the retries done so far.
pub fn after_failure(
    _retries_done: i16,
    _now: DateTime<Utc>,
) -> (NotificationStatus, Option<DateTime<Utc>>) {
    todo!()
}

/// Observer: sends an SMS and a push for every Completed / Failed / Refunded /
/// Unknown payment event. Never touches the payment.
pub struct NotificationSubscriber {}

impl NotificationSubscriber {
    pub fn new(_db: PgPool, _sms: Arc<dyn SmsClient>, _clock: Arc<dyn Clock>) -> Self {
        Self {}
    }

    /// Retries every FAILED notification whose `next_retry_at` has come.
    /// Returns how many were attempted.
    pub async fn retry_due(&self) -> Result<usize, sqlx::Error> {
        todo!()
    }
}

#[async_trait]
impl EventSubscriber for NotificationSubscriber {
    async fn on_event(&self, _event: &PaymentEvent) {
        todo!()
    }
}

/// The logged-in customer's notifications, newest first.
pub async fn list_for_account(
    _db: &PgPool,
    _account_id: Uuid,
) -> Result<Vec<Notification>, sqlx::Error> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payment_processing::PaymentStatus;
    use axum::http::StatusCode;
    use axum::routing::post;
    use axum::{Json, Router};
    use chrono::TimeZone;
    use serde_json::Value;

    fn event(status: PaymentStatus, reason: Option<&str>) -> PaymentEvent {
        PaymentEvent {
            payment_id: Uuid::nil(),
            reference: "PAY-20261218-0001".into(),
            customer_account_id: Uuid::nil(),
            status,
            reason: reason.map(Into::into),
            occurred_at: Utc::now(),
        }
    }

    #[test]
    fn completed_failed_refunded_unknown_get_a_message_with_the_reference() {
        for status in [
            PaymentStatus::Completed,
            PaymentStatus::Failed,
            PaymentStatus::Refunded,
            PaymentStatus::Unknown,
        ] {
            let text = message_for(&event(status, None)).expect("message");
            assert!(text.contains("PAY-20261218-0001"), "{status:?}: {text}");
        }
    }

    #[test]
    fn failure_message_has_the_reason_and_says_money_is_back() {
        let text = message_for(&event(
            PaymentStatus::Failed,
            Some("Amount exceeds bill balance"),
        ))
        .unwrap();
        assert!(text.contains("Amount exceeds bill balance"));
        assert!(text.to_lowercase().contains("wallet"));
    }

    #[test]
    fn unknown_message_says_it_is_still_processing() {
        let text = message_for(&event(PaymentStatus::Unknown, None)).unwrap();
        assert!(text.to_lowercase().contains("processing"));
    }

    #[test]
    fn other_states_get_no_message() {
        for status in [
            PaymentStatus::Initiated,
            PaymentStatus::FundsHeld,
            PaymentStatus::SentToBiller,
            PaymentStatus::Rejected,
        ] {
            assert_eq!(message_for(&event(status, None)), None, "{status:?}");
        }
    }

    #[test]
    fn failed_attempts_retry_three_times_then_undelivered() {
        let now = Utc.with_ymd_and_hms(2026, 12, 18, 10, 0, 0).unwrap();
        // first attempt (0 retries done) and retries 1, 2 -> try again in a minute
        for done in 0..MAX_RETRIES {
            assert_eq!(
                after_failure(done, now),
                (NotificationStatus::Failed, Some(now + RETRY_AFTER))
            );
        }
        // the 3rd retry failed -> give up
        assert_eq!(
            after_failure(MAX_RETRIES, now),
            (NotificationStatus::Undelivered, None)
        );
    }

    async fn fake_provider(status: StatusCode) -> String {
        let app = Router::new().route(
            "/send",
            post(move |Json(body): Json<Value>| async move {
                assert!(body["to"].is_string() && body["message"].is_string());
                assert!(matches!(body["channel"].as_str(), Some("SMS" | "PUSH")));
                status
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn http_client_ok_on_200() {
        let client = HttpSmsClient::new(fake_provider(StatusCode::OK).await);
        assert!(client.send("01012345678", Channel::Sms, "hi").await.is_ok());
        assert!(
            client
                .send("01012345678", Channel::Push, "hi")
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn http_client_error_on_503_or_unreachable() {
        let client = HttpSmsClient::new(fake_provider(StatusCode::SERVICE_UNAVAILABLE).await);
        assert!(
            client
                .send("01012345678", Channel::Sms, "hi")
                .await
                .is_err()
        );
        let client = HttpSmsClient::new("http://127.0.0.1:1");
        assert!(
            client
                .send("01012345678", Channel::Sms, "hi")
                .await
                .is_err()
        );
    }
}
