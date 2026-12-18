//! FR-5: balances derived from the ledger; locking + one-entry-per-type guards.
mod common;

use paylink::accounts_wallet::service::DbWallet;
use paylink::accounts_wallet::{LedgerEntryType, WalletService};
use paylink::payment_processing::PaymentStatus;
use paylink::shared::error::AppError;
use paylink::shared::money::dec;
use sqlx::PgPool;
use uuid::Uuid;

type AuditRow = (Option<Uuid>, String, String, String, Uuid, String);

async fn audit_rows(pool: &PgPool) -> Vec<AuditRow> {
    sqlx::query_as(
        "SELECT actor_account_id, actor_type, action, entity_type, entity_id, reason
         FROM audit_logs ORDER BY created_at ASC, id ASC",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn payment_for(pool: &PgPool, account: Uuid, reference: &str) -> Uuid {
    let code = format!("ELECTROCO-{reference}");
    let (_, service) = common::insert_biller_service(pool, &code).await;
    common::insert_payment(pool, account, service, reference, PaymentStatus::Initiated).await
}

#[sqlx::test]
async fn empty_wallet_balance_is_zero(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000601").await;
    let mut conn = pool.acquire().await.unwrap();
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(0));
    assert_eq!(balance.held, dec!(0));
}

#[sqlx::test]
async fn top_up_increases_available(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000602").await;
    common::seed_top_up(&pool, account, dec!(500)).await;
    let mut conn = pool.acquire().await.unwrap();
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(500));
    assert_eq!(balance.held, dec!(0));
}

#[sqlx::test]
async fn hold_moves_available_to_held(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000603").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-HOLD-1").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(70));
    assert_eq!(balance.held, dec!(30));
}

#[sqlx::test]
async fn capture_removes_held(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000604").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-CAP-1").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    DbWallet
        .capture(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(70));
    assert_eq!(balance.held, dec!(0));
}

#[sqlx::test]
async fn release_hold_returns_money_to_available(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000605").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-REL-1").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    DbWallet
        .release_hold(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(100));
    assert_eq!(balance.held, dec!(0));
}

#[sqlx::test]
async fn hold_more_than_available_is_rejected_with_no_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000606").await;
    common::seed_top_up(&pool, account, dec!(10)).await;
    let payment = payment_for(&pool, account, "PAY-INS-1").await;

    let mut conn = pool.acquire().await.unwrap();
    let result = DbWallet.hold(&mut conn, account, dec!(20), payment).await;
    assert!(
        matches!(result, Err(AppError::Rejected(_))),
        "got {result:?}"
    );

    let holds: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ledger_entries WHERE payment_id = $1")
            .bind(payment)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(holds, 0);
}

#[sqlx::test]
async fn non_positive_amounts_are_rejected(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000607").await;
    let payment = payment_for(&pool, account, "PAY-NEG-1").await;
    let mut conn = pool.acquire().await.unwrap();

    for amount in [dec!(0), dec!(-1)] {
        let result = DbWallet.hold(&mut conn, account, amount, payment).await;
        assert!(
            matches!(result, Err(AppError::BadRequest(_))),
            "amount {amount} must be rejected, got {result:?}"
        );
    }
}

#[sqlx::test]
async fn double_hold_same_payment_conflicts(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000608").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-DBL-1").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(10), payment)
        .await
        .unwrap();
    let second = DbWallet.hold(&mut conn, account, dec!(10), payment).await;
    assert!(second.is_err(), "a payment can only be held once");
}

#[sqlx::test]
async fn double_capture_same_payment_conflicts(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000609").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-DBL-2").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(10), payment)
        .await
        .unwrap();
    DbWallet
        .capture(&mut conn, account, dec!(10), payment)
        .await
        .unwrap();
    let second = DbWallet
        .capture(&mut conn, account, dec!(10), payment)
        .await;
    assert!(second.is_err(), "a payment can only be captured once");
}

#[sqlx::test]
async fn release_without_enough_held_is_rejected(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000610").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-REL-2").await;

    let mut conn = pool.acquire().await.unwrap();
    let result = DbWallet
        .release_hold(&mut conn, account, dec!(10), payment)
        .await;
    assert!(result.is_err(), "cannot release money that is not held");
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(100));
    assert_eq!(balance.held, dec!(0));
}

#[sqlx::test]
async fn balance_sums_multiple_entries_exactly(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000611").await;
    common::seed_top_up(&pool, account, dec!(0.10)).await;
    common::seed_top_up(&pool, account, dec!(0.20)).await;
    let mut conn = pool.acquire().await.unwrap();
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(0.30));
}

#[sqlx::test]
async fn hold_writes_system_audit_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000613").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-AUD-1").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    drop(conn);

    let rows = audit_rows(&pool).await;
    assert_eq!(rows.len(), 1);
    let (actor, actor_type, action, entity_type, entity_id, reason) = &rows[0];
    assert_eq!(*actor, None);
    assert_eq!(actor_type, "SYSTEM");
    assert_eq!(action, "HOLD");
    assert_eq!(entity_type, "PAYMENT");
    assert_eq!(*entity_id, payment);
    assert!(reason.contains("30.00"), "reason missing amount: {reason}");
    assert!(
        reason.contains(&format!("PAYMENT-{payment}")),
        "reason missing reference: {reason}"
    );
}

#[sqlx::test]
async fn release_hold_writes_system_audit_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000614").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-AUD-2").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    DbWallet
        .release_hold(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    drop(conn);

    let rows = audit_rows(&pool).await;
    assert_eq!(rows.len(), 2);
    let (actor, actor_type, action, entity_type, entity_id, reason) = &rows[1];
    assert_eq!(*actor, None);
    assert_eq!(actor_type, "SYSTEM");
    assert_eq!(action, "RELEASE_HOLD");
    assert_eq!(entity_type, "PAYMENT");
    assert_eq!(*entity_id, payment);
    assert!(reason.contains("30.00"), "reason missing amount: {reason}");
    assert!(
        reason.contains(&format!("PAYMENT-{payment}")),
        "reason missing reference: {reason}"
    );
}

#[sqlx::test]
async fn capture_writes_system_audit_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000615").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-AUD-3").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    DbWallet
        .capture(&mut conn, account, dec!(30), payment)
        .await
        .unwrap();
    drop(conn);

    let rows = audit_rows(&pool).await;
    assert_eq!(rows.len(), 2);
    let (actor, actor_type, action, entity_type, entity_id, reason) = &rows[1];
    assert_eq!(*actor, None);
    assert_eq!(actor_type, "SYSTEM");
    assert_eq!(action, "FINAL_CHARGE");
    assert_eq!(entity_type, "PAYMENT");
    assert_eq!(*entity_id, payment);
    assert!(reason.contains("30.00"), "reason missing amount: {reason}");
    assert!(
        reason.contains(&format!("PAYMENT-{payment}")),
        "reason missing reference: {reason}"
    );
}

#[sqlx::test]
async fn credit_refund_writes_system_audit_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000616").await;
    let payment = payment_for(&pool, account, "PAY-AUD-4").await;
    let refund_id: Uuid = sqlx::query_scalar(
        "INSERT INTO refund_requests (payment_id, requested_by_account_id, reason, status)
         VALUES ($1, $2, 'not delivered', 'APPROVED') RETURNING id",
    )
    .bind(payment)
    .bind(account)
    .fetch_one(&pool)
    .await
    .unwrap();

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .credit(
            &mut conn,
            account,
            dec!(350),
            LedgerEntryType::Refund,
            "REFUND-AUD-1",
            Some(payment),
            Some(refund_id),
        )
        .await
        .unwrap();
    drop(conn);

    let rows = audit_rows(&pool).await;
    assert_eq!(rows.len(), 1);
    let (actor, actor_type, action, entity_type, entity_id, reason) = &rows[0];
    assert_eq!(*actor, None);
    assert_eq!(actor_type, "SYSTEM");
    assert_eq!(action, "REFUND");
    assert_eq!(entity_type, "REFUND_REQUEST");
    assert_eq!(*entity_id, refund_id);
    assert!(reason.contains("350.00"), "reason missing amount: {reason}");
    assert!(
        reason.contains("REFUND-AUD-1"),
        "reason missing reference: {reason}"
    );
    assert!(
        reason.contains(&refund_id.to_string()),
        "reason missing refund id: {reason}"
    );
}

#[sqlx::test]
async fn credit_fee_income_writes_system_audit_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000617").await;
    let payment = payment_for(&pool, account, "PAY-AUD-5").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .credit(
            &mut conn,
            paylink::accounts_wallet::SYSTEM_ACCOUNT_ID,
            dec!(2.50),
            LedgerEntryType::FeeIncome,
            "FEE-AUD-1",
            Some(payment),
            None,
        )
        .await
        .unwrap();
    drop(conn);

    let rows = audit_rows(&pool).await;
    assert_eq!(rows.len(), 1);
    let (actor, actor_type, action, entity_type, entity_id, reason) = &rows[0];
    assert_eq!(*actor, None);
    assert_eq!(actor_type, "SYSTEM");
    assert_eq!(action, "FEE_INCOME");
    assert_eq!(entity_type, "PAYMENT");
    assert_eq!(*entity_id, payment);
    assert!(reason.contains("2.50"), "reason missing amount: {reason}");
    assert!(
        reason.contains("FEE-AUD-1"),
        "reason missing reference: {reason}"
    );
}

#[sqlx::test]
async fn credit_commission_writes_system_audit_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000618").await;
    let payment = payment_for(&pool, account, "PAY-AUD-6").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .credit(
            &mut conn,
            account,
            dec!(1.25),
            LedgerEntryType::Commission,
            "COMM-AUD-1",
            Some(payment),
            None,
        )
        .await
        .unwrap();
    drop(conn);

    let rows = audit_rows(&pool).await;
    assert_eq!(rows.len(), 1);
    let (actor, actor_type, action, entity_type, entity_id, reason) = &rows[0];
    assert_eq!(*actor, None);
    assert_eq!(actor_type, "SYSTEM");
    assert_eq!(action, "COMMISSION");
    assert_eq!(entity_type, "PAYMENT");
    assert_eq!(*entity_id, payment);
    assert!(reason.contains("1.25"), "reason missing amount: {reason}");
    assert!(
        reason.contains("COMM-AUD-1"),
        "reason missing reference: {reason}"
    );
}

#[sqlx::test]
async fn credit_top_up_writes_user_audit_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000619").await;
    let wallet = common::wallet_id(&pool, account).await;
    let top_up_id: Uuid = sqlx::query_scalar(
        "INSERT INTO top_ups (wallet_id, amount, method, reference)
         VALUES ($1, 25.00, 'SIMULATED_CARD', 'TOPUP-AUD-1') RETURNING id",
    )
    .bind(wallet)
    .fetch_one(&pool)
    .await
    .unwrap();

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .credit_top_up(
            &mut conn,
            account,
            dec!(25),
            top_up_id,
            "TOPUP-AUD-1",
            "SIMULATED_CARD",
        )
        .await
        .unwrap();
    drop(conn);

    let rows = audit_rows(&pool).await;
    assert_eq!(rows.len(), 1);
    let (actor, actor_type, action, entity_type, entity_id, reason) = &rows[0];
    assert_eq!(*actor, Some(account));
    assert_eq!(actor_type, "USER");
    assert_eq!(action, "TOP_UP");
    assert_eq!(entity_type, "TOP_UP");
    assert_eq!(*entity_id, top_up_id);
    assert!(reason.contains("25.00"), "reason missing amount: {reason}");
    assert!(
        reason.contains("TOPUP-AUD-1"),
        "reason missing reference: {reason}"
    );
    assert!(
        reason.contains("SIMULATED_CARD"),
        "reason missing method: {reason}"
    );
}

#[sqlx::test]
async fn rolled_back_hold_leaves_no_ledger_or_audit(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000620").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-AUD-7").await;

    let mut tx = pool.begin().await.unwrap();
    DbWallet
        .hold(&mut tx, account, dec!(30), payment)
        .await
        .unwrap();
    tx.rollback().await.unwrap();

    let ledger: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ledger_entries WHERE payment_id = $1")
            .bind(payment)
            .fetch_one(&pool)
            .await
            .unwrap();
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE entity_id = $1")
        .bind(payment)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((ledger, audits), (0, 0));
}

#[sqlx::test]
async fn release_hold_for_a_different_payment_is_rejected(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000621").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment_a = payment_for(&pool, account, "PAY-SPLIT-A").await;
    let payment_b = payment_for(&pool, account, "PAY-SPLIT-B").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(50), payment_a)
        .await
        .unwrap();
    let result = DbWallet
        .release_hold(&mut conn, account, dec!(50), payment_b)
        .await;
    assert!(
        matches!(result, Err(AppError::Rejected(_))),
        "releasing another payment's hold must be rejected, got {result:?}"
    );
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(50));
    assert_eq!(balance.held, dec!(50));
    drop(conn);

    let ledger_b: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ledger_entries WHERE payment_id = $1")
            .bind(payment_b)
            .fetch_one(&pool)
            .await
            .unwrap();
    let audits_b: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE entity_id = $1")
        .bind(payment_b)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((ledger_b, audits_b), (0, 0));
}

#[sqlx::test]
async fn capture_more_than_payment_hold_is_rejected(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000622").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment_a = payment_for(&pool, account, "PAY-SPLIT-C").await;
    let payment_b = payment_for(&pool, account, "PAY-SPLIT-D").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(50), payment_a)
        .await
        .unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(50), payment_b)
        .await
        .unwrap();
    let result = DbWallet
        .capture(&mut conn, account, dec!(100), payment_a)
        .await;
    assert!(
        matches!(result, Err(AppError::Rejected(_))),
        "capturing another payment's held funds must be rejected, got {result:?}"
    );
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(0));
    assert_eq!(balance.held, dec!(100));
    drop(conn);

    let charges: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ledger_entries WHERE payment_id = $1 AND type = 'FINAL_CHARGE'",
    )
    .bind(payment_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(charges, 0);
    let audits = audit_rows(&pool).await;
    assert_eq!(audits.len(), 2, "only the two successful holds are audited");
}

#[sqlx::test]
async fn partial_release_is_rejected(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000623").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-PART-1").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(50), payment)
        .await
        .unwrap();
    let result = DbWallet
        .release_hold(&mut conn, account, dec!(30), payment)
        .await;
    assert!(
        matches!(result, Err(AppError::Rejected(_))),
        "release must equal the payment's full hold, got {result:?}"
    );
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(50));
    assert_eq!(balance.held, dec!(50));
    drop(conn);
    assert_eq!(audit_rows(&pool).await.len(), 1);
}

#[sqlx::test]
async fn partial_capture_is_rejected(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000624").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let payment = payment_for(&pool, account, "PAY-PART-2").await;

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .hold(&mut conn, account, dec!(50), payment)
        .await
        .unwrap();
    let result = DbWallet
        .capture(&mut conn, account, dec!(30), payment)
        .await;
    assert!(
        matches!(result, Err(AppError::Rejected(_))),
        "capture must equal the payment's full hold, got {result:?}"
    );
    let balance = DbWallet.balance(&mut conn, account).await.unwrap();
    assert_eq!(balance.available, dec!(50));
    assert_eq!(balance.held, dec!(50));
    drop(conn);
    assert_eq!(audit_rows(&pool).await.len(), 1);
}

#[sqlx::test]
async fn credit_rejects_non_credit_entry_types(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000625").await;
    let payment = payment_for(&pool, account, "PAY-CREDIT-BAD").await;
    let mut conn = pool.acquire().await.unwrap();

    for entry_type in [
        LedgerEntryType::TopUp,
        LedgerEntryType::Hold,
        LedgerEntryType::ReleaseHold,
        LedgerEntryType::FinalCharge,
    ] {
        let result = DbWallet
            .credit(
                &mut conn,
                account,
                dec!(10),
                entry_type,
                "BAD-CREDIT",
                Some(payment),
                None,
            )
            .await;
        assert!(
            matches!(result, Err(AppError::BadRequest(_))),
            "credit must reject {entry_type:?}, got {result:?}"
        );
    }
    drop(conn);

    let ledger: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ledger_entries WHERE payment_id = $1")
            .bind(payment)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(ledger, 0);
    assert!(audit_rows(&pool).await.is_empty());
}

#[sqlx::test]
async fn credit_requires_payment_id(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000626").await;
    let mut conn = pool.acquire().await.unwrap();

    for entry_type in [LedgerEntryType::FeeIncome, LedgerEntryType::Commission] {
        let result = DbWallet
            .credit(
                &mut conn,
                account,
                dec!(10),
                entry_type,
                "NO-PAYMENT",
                None,
                None,
            )
            .await;
        assert!(
            matches!(result, Err(AppError::BadRequest(_))),
            "credit {entry_type:?} without payment_id must be rejected, got {result:?}"
        );
    }
    drop(conn);
    assert!(audit_rows(&pool).await.is_empty());
}

#[sqlx::test]
async fn credit_refund_requires_refund_request_id(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000627").await;
    let payment = payment_for(&pool, account, "PAY-REFUND-BAD").await;
    let mut conn = pool.acquire().await.unwrap();
    let result = DbWallet
        .credit(
            &mut conn,
            account,
            dec!(10),
            LedgerEntryType::Refund,
            "NO-REFUND-REQUEST",
            Some(payment),
            None,
        )
        .await;
    assert!(
        matches!(result, Err(AppError::BadRequest(_))),
        "REFUND without refund_request_id must be rejected, got {result:?}"
    );
    drop(conn);
    assert!(audit_rows(&pool).await.is_empty());
}

#[sqlx::test]
async fn credit_top_up_links_the_top_up_row(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000612").await;
    let wallet = common::wallet_id(&pool, account).await;
    let top_up_id: Uuid = sqlx::query_scalar(
        "INSERT INTO top_ups (wallet_id, amount, method, reference)
         VALUES ($1, 25.00, 'SIMULATED_CARD', 'REF-1') RETURNING id",
    )
    .bind(wallet)
    .fetch_one(&pool)
    .await
    .unwrap();

    let mut conn = pool.acquire().await.unwrap();
    DbWallet
        .credit_top_up(
            &mut conn,
            account,
            dec!(25),
            top_up_id,
            "REF-1",
            "SIMULATED_CARD",
        )
        .await
        .unwrap();
    let linked: Option<Uuid> = sqlx::query_scalar(
        "SELECT top_up_id FROM ledger_entries WHERE wallet_id = $1 AND type = 'TOP_UP'",
    )
    .bind(wallet)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(linked, Some(top_up_id));
}
