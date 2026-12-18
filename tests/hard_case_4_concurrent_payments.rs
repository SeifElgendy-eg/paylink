//! Hard case #4: two concurrent payments on a wallet that covers only one.
//! Exactly one hold succeeds, the other is rejected, balance never goes negative.
mod common;

use paylink::accounts_wallet::WalletService;
use paylink::accounts_wallet::service::DbWallet;
use paylink::payment_processing::PaymentStatus;
use paylink::shared::error::AppError;
use paylink::shared::money::dec;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Barrier;
use uuid::Uuid;

async fn hold_once(
    pool: PgPool,
    barrier: Arc<Barrier>,
    account: Uuid,
    payment: Uuid,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.expect("begin");
    barrier.wait().await;
    match DbWallet.hold(&mut tx, account, dec!(80), payment).await {
        Ok(()) => {
            tx.commit().await.expect("commit");
            Ok(())
        }
        Err(error) => {
            tx.rollback().await.expect("rollback");
            Err(error)
        }
    }
}

#[sqlx::test]
async fn one_of_two_concurrent_holds_succeeds_other_rejected(pool: PgPool) {
    let customer = common::insert_customer(&pool, "01000000701").await;
    common::seed_top_up(&pool, customer, dec!(100)).await;
    let (_, service) = common::insert_biller_service(&pool, "ELECTROCO-HC4").await;
    let payment_a = common::insert_payment(
        &pool,
        customer,
        service,
        "PAY-HC4-A",
        PaymentStatus::Initiated,
    )
    .await;
    let payment_b = common::insert_payment(
        &pool,
        customer,
        service,
        "PAY-HC4-B",
        PaymentStatus::Initiated,
    )
    .await;

    let barrier = Arc::new(Barrier::new(2));
    let (a, b) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            hold_once(pool.clone(), barrier.clone(), customer, payment_a),
            hold_once(pool.clone(), barrier, customer, payment_b)
        )
    })
    .await
    .expect("concurrent holds deadlocked");

    let successes = [&a, &b].iter().filter(|result| result.is_ok()).count();
    let rejections = [&a, &b]
        .iter()
        .filter(|result| matches!(result, Err(AppError::Rejected(_))))
        .count();
    assert_eq!(successes, 1, "exactly one hold must succeed: {a:?} / {b:?}");
    assert_eq!(
        rejections, 1,
        "the other hold must be rejected: {a:?} / {b:?}"
    );

    let mut conn = pool.acquire().await.unwrap();
    let balance = DbWallet.balance(&mut conn, customer).await.unwrap();
    assert_eq!(balance.available, dec!(20));
    assert_eq!(balance.held, dec!(80));
    drop(conn);

    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_logs WHERE action = 'HOLD' AND actor_type = 'SYSTEM'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audits, 1, "only the committed hold is audited");
}

#[sqlx::test]
async fn exact_balance_concurrent_holds_only_one_wins(pool: PgPool) {
    let customer = common::insert_customer(&pool, "01000000702").await;
    common::seed_top_up(&pool, customer, dec!(100)).await;
    let (_, service) = common::insert_biller_service(&pool, "ELECTROCO-HC4B").await;
    let payment_a = common::insert_payment(
        &pool,
        customer,
        service,
        "PAY-HC4-C",
        PaymentStatus::Initiated,
    )
    .await;
    let payment_b = common::insert_payment(
        &pool,
        customer,
        service,
        "PAY-HC4-D",
        PaymentStatus::Initiated,
    )
    .await;

    let barrier = Arc::new(Barrier::new(2));
    let run = |payment: Uuid| {
        let pool = pool.clone();
        let barrier = barrier.clone();
        async move {
            let mut tx = pool.begin().await.expect("begin");
            barrier.wait().await;
            let result = DbWallet.hold(&mut tx, customer, dec!(100), payment).await;
            match result {
                Ok(()) => {
                    tx.commit().await.expect("commit");
                    Ok(())
                }
                Err(error) => {
                    tx.rollback().await.expect("rollback");
                    Err(error)
                }
            }
        }
    };

    let (a, b) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(run(payment_a), run(payment_b))
    })
    .await
    .expect("concurrent holds deadlocked");

    let successes = [&a, &b].iter().filter(|result| result.is_ok()).count();
    let rejections = [&a, &b]
        .iter()
        .filter(|result| matches!(result, Err(AppError::Rejected(_))))
        .count();
    assert_eq!(
        successes, 1,
        "only one full-balance hold may succeed: {a:?} / {b:?}"
    );
    assert_eq!(
        rejections, 1,
        "the losing hold must be rejected for insufficient funds: {a:?} / {b:?}"
    );

    let mut conn = pool.acquire().await.unwrap();
    let balance = DbWallet.balance(&mut conn, customer).await.unwrap();
    assert_eq!(balance.available, dec!(0));
    assert_eq!(balance.held, dec!(100));
    drop(conn);

    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_logs WHERE action = 'HOLD' AND actor_type = 'SYSTEM'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audits, 1, "only the winning hold is audited");
}
