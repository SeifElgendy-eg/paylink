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

use crate::payment_processing::PaymentStatus;
use crate::shared::clock::Clock;
use crate::shared::events::{EventSubscriber, PaymentEvent, SubscriberError, consume};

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
pub struct HttpSmsClient {
    base_url: String,
    http: reqwest::Client,
}

impl HttpSmsClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .expect("HTTP client"),
        }
    }

    /// From config: `SMS_URL`.
    pub fn from_env() -> Self {
        Self::new(sms_url(std::env::var("SMS_URL").ok()))
    }
}

/// `SMS_URL`, or the local mock with a warning (a forgotten variable would
/// otherwise look like an SMS outage).
fn sms_url(configured: Option<String>) -> String {
    configured.unwrap_or_else(|| {
        tracing::warn!("SMS_URL not set: sending SMS to the local mock at http://localhost:9004");
        "http://localhost:9004".into()
    })
}

#[async_trait]
impl SmsClient for HttpSmsClient {
    async fn send(&self, to: &str, channel: Channel, message: &str) -> Result<(), SendError> {
        let body = serde_json::json!({ "to": to, "channel": channel, "message": message });
        let response = self
            .http
            .post(format!("{}/send", self.base_url))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| SendError(e.to_string()))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(SendError(format!("HTTP {}", response.status())))
        }
    }
}

/// Customer text for a payment event; None for states nobody is told about.
pub fn message_for(event: &PaymentEvent) -> Option<String> {
    let reference = &event.reference;
    let total = event.total_amount;
    let text = match event.status {
        PaymentStatus::Completed => format!(
            "PayLink: payment {reference} completed: bill {} EGP + fee {} EGP = {total} EGP.",
            event.bill_amount, event.service_fee
        ),
        PaymentStatus::Failed => format!(
            "PayLink: payment {reference} failed: {}. The held {total} EGP is back in your wallet.",
            event.reason.as_deref().unwrap_or("the biller refused it")
        ),
        PaymentStatus::Refunded => {
            format!(
                "PayLink: payment {reference} was refunded: {total} EGP is back in your wallet."
            )
        }
        PaymentStatus::Unknown => format!(
            "PayLink: payment {reference} is still processing. Your {total} EGP stays held until the biller confirms."
        ),
        PaymentStatus::Initiated
        | PaymentStatus::FundsHeld
        | PaymentStatus::SentToBiller
        | PaymentStatus::Rejected => return None,
    };
    Some(text)
}

/// Status and next retry time after a failed attempt, given the retries done so far.
pub fn after_failure(
    retries_done: i16,
    now: DateTime<Utc>,
) -> (NotificationStatus, Option<DateTime<Utc>>) {
    if retries_done >= MAX_RETRIES {
        (NotificationStatus::Undelivered, None)
    } else {
        (NotificationStatus::Failed, Some(now + RETRY_AFTER))
    }
}

/// Observer: sends an SMS and a push for every Completed / Failed / Refunded /
/// Unknown payment event. Never touches the payment.
pub struct NotificationSubscriber {
    db: PgPool,
    sms: Arc<dyn SmsClient>,
    clock: Arc<dyn Clock>,
}

impl NotificationSubscriber {
    pub fn new(db: PgPool, sms: Arc<dyn SmsClient>, clock: Arc<dyn Clock>) -> Self {
        Self { db, sms, clock }
    }

    /// Sends every PENDING or FAILED notification whose `next_retry_at` has
    /// come (a PENDING one was never sent, e.g. after a crash). Returns how
    /// many were attempted.
    pub async fn retry_due(&self) -> Result<usize, sqlx::Error> {
        let mut attempted = 0;
        while self.send_one(None).await? {
            attempted += 1;
        }
        Ok(attempted)
    }

    /// Locks ONE sendable row (`id`, or else the next due one), sends it and
    /// stores the result in the same transaction, so a lock is held for one
    /// send only and two workers never send the same row. False if none.
    async fn send_one(&self, id: Option<Uuid>) -> Result<bool, sqlx::Error> {
        let mut tx = self.db.begin().await?;
        let row: Option<(Uuid, Channel, String, String, NotificationStatus, i16)> = sqlx::query_as(
            "SELECT id, channel, recipient, message, status, retry_count FROM notifications
                 WHERE status IN ($1, $2)
                   AND (id = $3 OR ($3::uuid IS NULL AND next_retry_at <= $4))
                 ORDER BY next_retry_at LIMIT 1
                 FOR UPDATE SKIP LOCKED",
        )
        .bind(NotificationStatus::Pending)
        .bind(NotificationStatus::Failed)
        .bind(id)
        .bind(self.clock.now())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((id, channel, recipient, message, status, retries)) = row else {
            return Ok(false);
        };
        // A PENDING row's send is its first attempt, not a retry.
        let retry_count = if status == NotificationStatus::Pending {
            retries
        } else {
            retries + 1
        };
        self.attempt(&mut tx, id, channel, &recipient, &message, retry_count)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Sends once and stores the result. `retry_count` = retries done including this one.
    async fn attempt(
        &self,
        conn: &mut sqlx::PgConnection,
        id: Uuid,
        channel: Channel,
        recipient: &str,
        message: &str,
        retry_count: i16,
    ) -> Result<(), sqlx::Error> {
        let now = self.clock.now();
        let (status, next_retry_at, sent_at) =
            match self.sms.send(recipient, channel, message).await {
                Ok(()) => (NotificationStatus::Sent, None, Some(now)),
                Err(e) => {
                    tracing::warn!(%id, ?channel, retry_count, "notification not delivered: {e}");
                    let (status, next) = after_failure(retry_count, now);
                    (status, next, None)
                }
            };
        sqlx::query(
            "UPDATE notifications SET status = $2, retry_count = $3, next_retry_at = $4, sent_at = $5
             WHERE id = $1",
        )
        .bind(id)
        .bind(status)
        .bind(retry_count)
        .bind(next_retry_at)
        .bind(sent_at)
        .execute(conn)
        .await?;
        Ok(())
    }

    async fn notify(&self, event: &PaymentEvent, message: &str) -> Result<(), sqlx::Error> {
        // accounts is Track 1's table: read-only, for the customer's phone.
        let phone: String = sqlx::query_scalar("SELECT phone_number FROM accounts WHERE id = $1")
            .bind(event.customer_account_id)
            .fetch_one(&self.db)
            .await?;
        // A redelivered event must not notify twice: per-payment lock, then
        // insert only if this (payment, channel, message) isn't there yet.
        let mut tx = self.db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1::text))")
            .bind(event.payment_id)
            .execute(&mut *tx)
            .await?;
        let mut new_rows = Vec::new();
        for channel in [Channel::Sms, Channel::Push] {
            // shortcut: push goes to the phone number too; no device tokens in the schema.
            let id: Option<Uuid> = sqlx::query_scalar(
                "INSERT INTO notifications (payment_id, account_id, channel, recipient, message, status, next_retry_at)
                 SELECT $1, $2, $3, $4, $5, $6, $7
                 WHERE NOT EXISTS (SELECT 1 FROM notifications
                                   WHERE payment_id = $1 AND channel = $3 AND message = $5)
                 RETURNING id",
            )
            .bind(event.payment_id)
            .bind(event.customer_account_id)
            .bind(channel)
            .bind(&phone)
            .bind(message)
            .bind(NotificationStatus::Pending)
            // Due from the start: if we crash before sending, retry_due finds it.
            .bind(self.clock.now() + RETRY_AFTER)
            .fetch_optional(&mut *tx)
            .await?;
            new_rows.extend(id);
        }
        tx.commit().await?;
        for id in new_rows {
            self.send_one(Some(id)).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl EventSubscriber for NotificationSubscriber {
    /// A provider outage is not an error (the row is stored and retried).
    /// An unknown account or payment is logged and dropped (retrying can't help).
    /// Any other database error is returned so the consumer retries the event; it
    /// never reaches the payment, which published and moved on (hard case #5).
    async fn on_event(&self, event: &PaymentEvent) -> Result<(), SubscriberError> {
        let Some(message) = message_for(event) else {
            return Ok(());
        };
        match self.notify(event, &message).await {
            Ok(()) => Ok(()),
            // No such account / payment here: a retry can't make it appear.
            Err(e) if is_permanent(&e) => {
                tracing::warn!(payment_id = %event.payment_id, "dropping event for an unknown account or payment: {e}");
                Ok(())
            }
            Err(e) => {
                tracing::error!(payment_id = %event.payment_id, "could not record notification: {e}");
                Err(e.into())
            }
        }
    }
}

/// The account lookup found nothing, or the payment doesn't exist (foreign key).
fn is_permanent(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::RowNotFound)
        || e.as_database_error()
            .is_some_and(|d| d.is_foreign_key_violation())
}

/// Queue the notification subscriber reads (bound to the payment-events exchange).
pub const NOTIFICATION_QUEUE: &str = "paylink.notifications";

/// Consumers sharing the notification queue: a slow SMS call holds up one
/// event, not all of them. The per-payment lock in `notify` keeps them from
/// double-sending.
const CONSUMERS: usize = 8;

/// Production wiring: `CONSUMERS` consumers move payment events from `queue`
/// into `subscriber` (each reconnecting forever), plus its retry loop.
/// `auto_delete` and a short `retry_base` are for tests; production passes
/// `false` and `shared::events::RETRY_BASE`.
pub fn spawn_workers(
    subscriber: Arc<NotificationSubscriber>,
    amqp_url: String,
    queue: &str,
    auto_delete: bool,
    retry_base: std::time::Duration,
) {
    for _ in 0..CONSUMERS {
        let (amqp_url, queue, consumer) = (amqp_url.clone(), queue.to_owned(), subscriber.clone());
        tokio::spawn(async move {
            loop {
                match consume(&amqp_url, &queue, auto_delete, retry_base, consumer.clone()).await {
                    Ok(()) => tracing::warn!("event consumer stopped; reconnecting"),
                    Err(e) => tracing::error!("event consumer failed: {e}; reconnecting"),
                }
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            tick.tick().await;
            if let Err(e) = subscriber.retry_due().await {
                tracing::error!("notification retry failed: {e}");
            }
        }
    });
}

/// The logged-in customer's notifications, newest first.
pub async fn list_for_account(
    db: &PgPool,
    account_id: Uuid,
) -> Result<Vec<Notification>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, payment_id, channel, recipient, message, status, retry_count, next_retry_at, sent_at
         FROM notifications WHERE account_id = $1
         ORDER BY coalesce(sent_at, next_retry_at) DESC NULLS LAST, id",
    )
    .bind(account_id)
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Collects log output so a test can read it.
    #[derive(Clone, Default)]
    struct LogBuffer(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for LogBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn missing_sms_url_falls_back_to_localhost_with_a_warning() {
        let logs = LogBuffer::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .finish();
        let url = tracing::subscriber::with_default(subscriber, || sms_url(None));
        assert_eq!(url, "http://localhost:9004");
        let logged = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert!(
            logged.contains("WARN") && logged.contains("SMS_URL"),
            "{logged}"
        );
        assert_eq!(sms_url(Some("http://sms:1".into())), "http://sms:1");
    }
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
            bill_amount: crate::shared::money::dec!(350.00),
            service_fee: crate::shared::money::dec!(2.50),
            total_amount: crate::shared::money::dec!(352.50),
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

    // FR-22: the SMS shows bill amount, fee and total.
    #[test]
    fn completed_message_has_the_amounts() {
        let text = message_for(&event(PaymentStatus::Completed, None)).unwrap();
        assert!(text.contains("350.00"), "{text}");
        assert!(text.contains("2.50"), "{text}");
        assert!(text.contains("352.50"), "{text}");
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
