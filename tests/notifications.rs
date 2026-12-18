//! FR-22 / FR-23: SMS + push on payment events, retries, GET /notifications.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::Duration;
use common::*;
use http_body_util::BodyExt;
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
        .await;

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
        .await;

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
        .await;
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

async fn get(app: axum::Router, account: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::get("/notifications");
    if let Some(id) = account {
        req = req.header("x-account-id", id);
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
        .await;
    notifier
        .on_event(&event(pay_b, bob, "PAY-B", PaymentStatus::Completed))
        .await;

    let (status, body) = get(
        build_router(AppState::from_pool(pool)),
        Some(&alice.to_string()),
    )
    .await;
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
        get(app, Some("not-a-uuid")).await.0,
        StatusCode::UNAUTHORIZED
    );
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

    notifier.on_event(&event).await;
    notifier.on_event(&event).await;

    assert_eq!(rows(&pool).await.len(), 2, "one SMS + one push");
    assert_eq!(sms.attempts(), 2, "each sent once");
}
