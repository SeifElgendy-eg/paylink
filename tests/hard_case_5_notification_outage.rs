//! Hard case #5 — Notification outage.
//! SMS provider is down when a payment completes -> the payment still completes
//! (untouched); the SMS is retried 3 times and finally marked UNDELIVERED.
//! No sleeping: retry time comes from FixedClock.

mod common;

use common::*;
use paylink::notifications::{NotificationStatus, NotificationSubscriber, RETRY_AFTER};
use paylink::payment_processing::PaymentStatus;
use paylink::shared::clock::FixedClock;
use paylink::shared::events::EventSubscriber;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Debug, PartialEq, sqlx::FromRow)]
struct PaymentSnapshot {
    status: PaymentStatus,
    completed_at: Option<chrono::DateTime<chrono::Utc>>,
    updated_at: chrono::DateTime<chrono::Utc>,
}

async fn snapshot(pool: &PgPool, id: uuid::Uuid) -> PaymentSnapshot {
    sqlx::query_as("SELECT status, completed_at, updated_at FROM payments WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn notifications(
    pool: &PgPool,
) -> Vec<(
    NotificationStatus,
    i16,
    Option<chrono::DateTime<chrono::Utc>>,
)> {
    sqlx::query_as("SELECT status, retry_count, next_retry_at FROM notifications ORDER BY channel")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn sms_down_payment_stays_completed_retried_3_times_then_undelivered(pool: PgPool) {
    let customer = insert_customer(&pool, "01099999999").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let payment = insert_payment(
        &pool,
        customer,
        service,
        "PAY-HC5",
        PaymentStatus::Completed,
    )
    .await;
    sqlx::query("UPDATE payments SET completed_at = $2 WHERE id = $1")
        .bind(payment)
        .bind(start_time())
        .execute(&pool)
        .await
        .unwrap();
    let before = snapshot(&pool, payment).await;

    let sms = FakeSms::down();
    let clock = FixedClock::at(start_time());
    let notifier =
        NotificationSubscriber::new(pool.clone(), Arc::new(sms.clone()), Arc::new(clock.clone()));

    // The Completed event is handled: no panic, no error back to the publisher.
    notifier
        .on_event(&event(
            payment,
            customer,
            "PAY-HC5",
            PaymentStatus::Completed,
        ))
        .await
        .unwrap();

    // Payment untouched.
    assert_eq!(snapshot(&pool, payment).await, before);
    assert_eq!(before.status, PaymentStatus::Completed);

    // First attempt failed for SMS and push -> FAILED, retry in a minute.
    let rows = notifications(&pool).await;
    assert_eq!(rows.len(), 2);
    for (status, retries, next) in &rows {
        assert_eq!(*status, NotificationStatus::Failed);
        assert_eq!(*retries, 0);
        assert_eq!(*next, Some(start_time() + RETRY_AFTER));
    }

    // 3 retries, each when due.
    for retry in 1..=3 {
        clock.advance(RETRY_AFTER);
        assert_eq!(notifier.retry_due().await.unwrap(), 2, "retry {retry}");
        for (_, retries, _) in notifications(&pool).await {
            assert_eq!(retries, retry);
        }
    }

    // Then UNDELIVERED, nothing scheduled, nothing more attempted.
    for (status, retries, next) in notifications(&pool).await {
        assert_eq!(status, NotificationStatus::Undelivered);
        assert_eq!(retries, 3);
        assert_eq!(next, None);
    }
    assert_eq!(
        sms.attempts(),
        2 * 4,
        "1 attempt + 3 retries, for SMS and push"
    );
    clock.advance(RETRY_AFTER * 10);
    assert_eq!(notifier.retry_due().await.unwrap(), 0);
    assert_eq!(sms.attempts(), 8);

    // Still Completed at the end.
    assert_eq!(snapshot(&pool, payment).await, before);
}
