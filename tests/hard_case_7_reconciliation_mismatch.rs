//! Hard case #7 — Reconciliation mismatch.
//! The nightly settlement file lists a payment PayLink marked FAILED ->
//! the difference is flagged in the reconciliation report for support review.
//! PayLink does not change the payment or debit the customer by itself.

mod common;

use common::*;
use paylink::payment_processing::PaymentStatus;
use paylink::reconciliation::{self, RunRequest};
use paylink::shared::clock::FixedClock;
use paylink::shared::money::dec;
use sqlx::PgPool;

#[sqlx::test]
async fn settlement_lists_a_payment_paylink_marked_failed_discrepancy_flagged(pool: PgPool) {
    let customer = insert_customer(&pool, "01077777777").await;
    let (biller, service) = insert_biller_service(&pool, "ELECTROCO").await;
    let failed = insert_payment(&pool, customer, service, "PAY-HC7", PaymentStatus::Failed).await;

    let report = reconciliation::run(
        &pool,
        &FixedClock::at(start_time()),
        RunRequest {
            biller_code: "ELECTROCO".into(),
            settlement_date: start_time().date_naive(),
            source_file: "ELECTROCO-2026-12-18.csv".into(),
            content:
                "reference,amount,status,settled_at\nPAY-HC7,350.00,SETTLED,2026-12-18T21:00:00Z\n"
                    .into(),
        },
    )
    .await
    .unwrap();

    // Flagged in the report, open for support.
    assert_eq!(report.biller_id, biller);
    assert_eq!(report.total_matched, 0);
    assert_eq!(report.total_discrepancies, 1);
    assert_eq!(report.generated_at, start_time());
    let d = &report.discrepancies[0];
    assert_eq!(d.payment_id, Some(failed));
    assert_eq!(d.payment_reference, "PAY-HC7");
    assert_eq!(d.paylink_status, "FAILED");
    assert_eq!(d.biller_status, "SETTLED");
    assert_eq!(d.amount_difference, dec!(350.00));
    assert!(!d.resolved);

    // Stored, not just returned.
    let stored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM reconciliation_discrepancies WHERE report_id = $1 AND NOT resolved",
    )
    .bind(report.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, 1);

    // The payment is left as it was.
    let status: PaymentStatus = sqlx::query_scalar("SELECT status FROM payments WHERE id = $1")
        .bind(failed)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, PaymentStatus::Failed);
}
