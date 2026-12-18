//! FR-22 / FR-23: SMS + push on payment events, retries, GET /notifications.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::Duration;
use common::*;
use http_body_util::BodyExt;
use paylink::accounts_wallet::AccountRole;
use paylink::accounts_wallet::auth::{TEST_JWT_SECRET, issue_token};
use paylink::app::{AppState, build_router};
use paylink::notifications::{Channel, NotificationStatus, NotificationSubscriber, RETRY_AFTER};
use paylink::payment_processing::PaymentStatus;
use paylink::shared::clock::FixedClock;
use paylink::shared::events::EventSubscriber;
use serde_json::Value;
use sqlx::PgPool;
use std::sync::Arc;
use tower::ServiceExt;

fn subscriber(pool: &PgPool, sms: &FakeSms, clock: &FixedClock) -> NotificationSubscriber {
    NotificationSubscriber::new(pool.clone(), Arc::new(sms.clone()), Arc::new(clock.clone()))
}

async fn rows(pool: &PgPool) -> Vec<(Channel, NotificationStatus, i16, String, String)> {
    sqlx::query_as("SELECT channel, status, retry_count, recipient, message FROM notifications ORDER BY channel")
        .fetch_all(pool)
        .await
        .unwrap()
}

// FR-22: completed payment -> one SMS and one push, both SENT.
#[sqlx::test]
async fn completed_payment_sends_sms_and_push(pool: PgPool) {
    let customer = insert_customer(&pool, "01011111111").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(
        &pool,
        customer,
        service,
        "PAY-N-1",
        PaymentStatus::Completed,
    )
    .await;
    let sms = FakeSms::default();
    let clock = FixedClock::at(start_time());

    subscriber(&pool, &sms, &clock)
        .on_event(&event(
            payment,
            customer,
            "PAY-N-1",
            PaymentStatus::Completed,
        ))
        .await
        .unwrap();

    let rows = rows(&pool).await;
    assert_eq!(rows.len(), 2);
    // ORDER BY channel is alphabetical: PUSH before SMS.
    assert_eq!(rows[0].0, Channel::Push);
    assert_eq!(rows[1].0, Channel::Sms);
    for (_, status, retries, recipient, message) in &rows {
        assert_eq!(*status, NotificationStatus::Sent);
        assert_eq!(*retries, 0);
        assert_eq!(recipient, "01011111111");
        assert!(message.contains("PAY-N-1"));
    }
    assert_eq!(sms.attempts(), 2);
    let sent_at: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT max(sent_at) FROM notifications")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sent_at, Some(start_time()));
}

#[sqlx::test]
async fn states_nobody_is_told_about_write_nothing(pool: PgPool) {
    let customer = insert_customer(&pool, "01022222222").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(
        &pool,
        customer,
        service,
        "PAY-N-2",
        PaymentStatus::SentToBiller,
    )
    .await;
    let sms = FakeSms::default();

    subscriber(&pool, &sms, &FixedClock::at(start_time()))
        .on_event(&event(
            payment,
            customer,
            "PAY-N-2",
            PaymentStatus::SentToBiller,
        ))
        .await
        .unwrap();

    assert!(rows(&pool).await.is_empty());
    assert_eq!(sms.attempts(), 0);
}

// FR-23: a failed SMS is retried once its time comes, and SENT when the provider is back.
#[sqlx::test]
async fn failed_notification_is_retried_when_due_and_sent(pool: PgPool) {
    let customer = insert_customer(&pool, "01033333333").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(&pool, customer, service, "PAY-N-3", PaymentStatus::Failed).await;
    let sms = FakeSms::down();
    let clock = FixedClock::at(start_time());
    let notifier = subscriber(&pool, &sms, &clock);

    notifier
        .on_event(&event(payment, customer, "PAY-N-3", PaymentStatus::Failed))
        .await
        .unwrap();
    assert!(
        rows(&pool)
            .await
            .iter()
            .all(|r| r.1 == NotificationStatus::Failed)
    );

    // not due yet: nothing is attempted
    clock.advance(RETRY_AFTER - Duration::seconds(1));
    assert_eq!(notifier.retry_due().await.unwrap(), 0);
    assert_eq!(sms.attempts(), 2);

    // provider back, retry due -> SENT, counted as 1 retry
    *sms.down.lock().unwrap() = false;
    clock.advance(Duration::seconds(1));
    assert_eq!(notifier.retry_due().await.unwrap(), 2);
    for (_, status, retries, _, _) in rows(&pool).await {
        assert_eq!(status, NotificationStatus::Sent);
        assert_eq!(retries, 1);
    }
    assert_eq!(
        notifier.retry_due().await.unwrap(),
        0,
        "nothing left to retry"
    );
}

// ---------------------------------------------------------------- GET /notifications

/// A login token for `account`, as Track 1's `/auth/login` would issue.
fn token(account: uuid::Uuid) -> String {
    issue_token(
        TEST_JWT_SECRET,
        account,
        AccountRole::Customer,
        chrono::Utc::now(),
    )
}

async fn get(app: axum::Router, token: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::get("/notifications");
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    let res = app.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[sqlx::test]
async fn get_notifications_lists_only_the_customers_own(pool: PgPool) {
    let alice = insert_customer(&pool, "01044444444").await;
    let bob = insert_customer(&pool, "01055555555").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let pay_a = insert_payment(&pool, alice, service, "PAY-A", PaymentStatus::Completed).await;
    let pay_b = insert_payment(&pool, bob, service, "PAY-B", PaymentStatus::Completed).await;
    let notifier = subscriber(&pool, &FakeSms::default(), &FixedClock::at(start_time()));
    notifier
        .on_event(&event(pay_a, alice, "PAY-A", PaymentStatus::Completed))
        .await
        .unwrap();
    notifier
        .on_event(&event(pay_b, bob, "PAY-B", PaymentStatus::Completed))
        .await
        .unwrap();

    let (status, body) = get(build_router(AppState::from_pool(pool)), Some(&token(alice))).await;
    assert_eq!(status, StatusCode::OK);
    let list = body.as_array().unwrap();
    assert_eq!(list.len(), 2);
    for n in list {
        assert_eq!(n["payment_id"], pay_a.to_string());
        assert_eq!(n["status"], "SENT");
        assert!(n["message"].as_str().unwrap().contains("PAY-A"));
    }
}

#[sqlx::test]
async fn get_notifications_without_a_customer_is_401(pool: PgPool) {
    let app = build_router(AppState::from_pool(pool));
    assert_eq!(get(app.clone(), None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        get(app, Some("not-a-token")).await.0,
        StatusCode::UNAUTHORIZED
    );
}

// The old X-Account-Id stand-in let anyone read anyone's notifications.
#[sqlx::test]
async fn a_bare_account_id_header_is_not_a_login(pool: PgPool) {
    let alice = insert_customer(&pool, "01044444444").await;
    let res = build_router(AppState::from_pool(pool))
        .oneshot(
            Request::get("/notifications")
                .header("x-account-id", alice.to_string())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

// A repeated PaymentEvent (RabbitMQ redelivery) must not notify twice.
#[sqlx::test]
async fn repeated_event_creates_no_duplicate_rows_or_sends(pool: PgPool) {
    let customer = insert_customer(&pool, "01066666666").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(
        &pool,
        customer,
        service,
        "PAY-N-DUP",
        PaymentStatus::Completed,
    )
    .await;
    let sms = FakeSms::default();
    let notifier = subscriber(&pool, &sms, &FixedClock::at(start_time()));
    let event = event(payment, customer, "PAY-N-DUP", PaymentStatus::Completed);

    notifier.on_event(&event).await.unwrap();
    notifier.on_event(&event).await.unwrap();

    assert_eq!(rows(&pool).await.len(), 2, "one SMS + one push");
    assert_eq!(sms.attempts(), 2, "each sent once");
}

// Crash between insert and first send: the PENDING row is picked up by the
// retry worker once its next_retry_at comes, instead of being lost forever.
#[sqlx::test]
async fn pending_row_left_by_a_crash_is_sent_by_retry_due(pool: PgPool) {
    let customer = insert_customer(&pool, "01012121212").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(
        &pool,
        customer,
        service,
        "PAY-N-CRASH",
        PaymentStatus::Completed,
    )
    .await;
    sqlx::query(
        "INSERT INTO notifications (payment_id, account_id, channel, recipient, message, status, next_retry_at)
         VALUES ($1, $2, $3, '01012121212', 'PayLink: payment PAY-N-CRASH completed.', $4, $5)",
    )
    .bind(payment)
    .bind(customer)
    .bind(Channel::Sms)
    .bind(NotificationStatus::Pending)
    .bind(start_time() + RETRY_AFTER)
    .execute(&pool)
    .await
    .unwrap();
    let sms = FakeSms::default();
    let clock = FixedClock::at(start_time());
    let notifier = subscriber(&pool, &sms, &clock);

    assert_eq!(notifier.retry_due().await.unwrap(), 0, "not due yet");
    clock.advance(RETRY_AFTER);
    assert_eq!(notifier.retry_due().await.unwrap(), 1);
    let rows = rows(&pool).await;
    assert_eq!(rows[0].1, NotificationStatus::Sent);
    assert_eq!(rows[0].2, 0, "that was the first attempt, not a retry");
    assert_eq!(sms.attempts(), 1);
}

// New rows carry a retry time from the start, so a crash before the first
// send still leaves them due: the provider sees next_retry_at already set.
struct ProbeSms(
    PgPool,
    std::sync::Mutex<Vec<Option<chrono::DateTime<chrono::Utc>>>>,
);

#[async_trait::async_trait]
impl paylink::notifications::SmsClient for ProbeSms {
    async fn send(
        &self,
        _to: &str,
        channel: Channel,
        _message: &str,
    ) -> Result<(), paylink::notifications::SendError> {
        let next: Option<chrono::DateTime<chrono::Utc>> =
            sqlx::query_scalar("SELECT next_retry_at FROM notifications WHERE channel = $1")
                .bind(channel)
                .fetch_one(&self.0)
                .await
                .unwrap();
        self.1.lock().unwrap().push(next);
        Ok(())
    }
}

#[sqlx::test]
async fn new_rows_are_due_for_retry_before_the_first_send(pool: PgPool) {
    let customer = insert_customer(&pool, "01013131313").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(
        &pool,
        customer,
        service,
        "PAY-N-DUE",
        PaymentStatus::Completed,
    )
    .await;
    let probe = Arc::new(ProbeSms(pool.clone(), Default::default()));
    let notifier = NotificationSubscriber::new(
        pool.clone(),
        probe.clone(),
        Arc::new(FixedClock::at(start_time())),
    );
    notifier
        .on_event(&event(
            payment,
            customer,
            "PAY-N-DUE",
            PaymentStatus::Completed,
        ))
        .await
        .unwrap();

    let seen = probe.1.lock().unwrap().clone();
    assert_eq!(seen, vec![Some(start_time() + RETRY_AFTER); 2]);
    // After a successful send nothing is scheduled any more.
    let next: Vec<Option<chrono::DateTime<chrono::Utc>>> =
        sqlx::query_scalar("SELECT next_retry_at FROM notifications")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(next, vec![None, None]);
}

// An event for an account or payment this database doesn't have can never
// succeed: log it and move on (Ok), instead of making the consumer wait
// 2 + 4 + 8 s on retries that can't help.
#[sqlx::test]
async fn event_for_a_missing_account_or_payment_is_dropped_not_retried(pool: PgPool) {
    let sms = FakeSms::default();
    let notifier = subscriber(&pool, &sms, &FixedClock::at(start_time()));

    let no_account = event(
        uuid::Uuid::new_v4(),
        uuid::Uuid::new_v4(),
        "PAY-GHOST-1",
        PaymentStatus::Completed,
    );
    assert!(
        notifier.on_event(&no_account).await.is_ok(),
        "missing account"
    );

    let customer = insert_customer(&pool, "01066666666").await;
    let no_payment = event(
        uuid::Uuid::new_v4(),
        customer,
        "PAY-GHOST-2",
        PaymentStatus::Completed,
    );
    assert!(
        notifier.on_event(&no_payment).await.is_ok(),
        "missing payment"
    );

    assert!(rows(&pool).await.is_empty());
    assert_eq!(sms.attempts(), 0);
}
