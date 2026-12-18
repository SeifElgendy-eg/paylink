//! Reconciliation — OWNER: Track 4 (Person 4)
//! Tables: reconciliation_reports, reconciliation_discrepancies
//! FR: FR-26   Pattern: OBSERVER   Hard case: #7
//! Resolves Unknown payments only through Payment Processing's public API
//! (never writes payments.status directly).
//! Settlement file format: docs/contracts/mock-billers.md § "Settlement files".

pub mod routes;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::payment_processing::PaymentStatus;
use crate::shared::clock::Clock;
use crate::shared::error::AppResult;
use crate::shared::money::Money;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SettlementStatus {
    /// The biller kept the money.
    Settled,
    /// The biller gave it back.
    Reversed,
}

/// One line of a biller's settlement CSV.
#[derive(Debug, Clone, PartialEq)]
pub struct SettlementRecord {
    pub reference: String,
    pub amount: Money,
    pub status: SettlementStatus,
    pub settled_at: DateTime<Utc>,
}

/// What reconciliation needs to know about a PayLink payment (read-only).
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct PaylinkPayment {
    pub id: Uuid,
    pub reference: String,
    pub status: PaymentStatus,
    pub bill_amount: Money,
}

/// A difference between PayLink and the biller, before it is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub payment_id: Option<Uuid>,
    pub payment_reference: String,
    /// PaymentStatus name, or "MISSING" when PayLink has no such payment.
    pub paylink_status: String,
    /// "SETTLED" / "REVERSED", or "MISSING" when the file doesn't list it.
    pub biller_status: String,
    /// What the biller kept minus what PayLink counts as paid to it.
    pub amount_difference: Money,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub matched: i32,
    pub findings: Vec<Finding>,
}

/// `POST /reconciliation/run` body: one biller's settlement file for one day.
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct RunRequest {
    pub biller_code: String,
    pub settlement_date: NaiveDate,
    pub source_file: String,
    /// The CSV text itself.
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct Discrepancy {
    pub id: Uuid,
    pub report_id: Uuid,
    pub payment_id: Option<Uuid>,
    pub payment_reference: String,
    pub paylink_status: String,
    pub biller_status: String,
    #[schema(value_type = String)]
    pub amount_difference: Money,
    pub resolved: bool,
    pub resolved_by_account_id: Option<Uuid>,
    pub resolved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct Report {
    pub id: Uuid,
    pub biller_id: Uuid,
    pub settlement_date: NaiveDate,
    pub source_file: String,
    pub total_matched: i32,
    pub total_discrepancies: i32,
    pub generated_at: DateTime<Utc>,
    #[sqlx(skip)]
    pub discrepancies: Vec<Discrepancy>,
}

/// Parses `reference,amount,status,settled_at` CSV. Errors name the line.
pub fn parse_settlement(_csv: &str) -> Result<Vec<SettlementRecord>, String> {
    todo!()
}

/// Compares the file with PayLink's payments (those it names + the ones the
/// biller should have listed). Pure: no database.
pub fn reconcile(_records: &[SettlementRecord], _payments: &[PaylinkPayment]) -> Outcome {
    todo!()
}

/// Runs reconciliation for one settlement file and stores the report.
pub async fn run(_db: &PgPool, _clock: &dyn Clock, _request: RunRequest) -> AppResult<Report> {
    todo!()
}

/// Newest reports first, with their discrepancies.
pub async fn list_reports(_db: &PgPool) -> AppResult<Vec<Report>> {
    todo!()
}

/// Support marks a discrepancy as handled; audited in the same transaction.
pub async fn resolve(
    _db: &PgPool,
    _clock: &dyn Clock,
    _discrepancy_id: Uuid,
    _actor_account_id: Uuid,
    _reason: &str,
) -> AppResult<Discrepancy> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::money::dec;
    use chrono::TimeZone;

    const CSV: &str = "reference,amount,status,settled_at
PAY-1,350.00,SETTLED,2026-12-18T21:00:00Z
PAY-2,120.00,REVERSED,2026-12-18T21:00:00Z
";

    fn record(reference: &str, amount: Money, status: SettlementStatus) -> SettlementRecord {
        SettlementRecord {
            reference: reference.into(),
            amount,
            status,
            settled_at: Utc.with_ymd_and_hms(2026, 12, 18, 21, 0, 0).unwrap(),
        }
    }

    fn payment(reference: &str, status: PaymentStatus, amount: Money) -> PaylinkPayment {
        PaylinkPayment {
            id: Uuid::new_v4(),
            reference: reference.into(),
            status,
            bill_amount: amount,
        }
    }

    // ------------------------------------------------ parsing

    #[test]
    fn parses_the_settlement_csv_with_exact_decimals() {
        let records = parse_settlement(CSV).unwrap();
        assert_eq!(
            records,
            vec![
                record("PAY-1", dec!(350.00), SettlementStatus::Settled),
                record("PAY-2", dec!(120.00), SettlementStatus::Reversed),
            ]
        );
    }

    #[test]
    fn windows_line_endings_and_blank_lines_are_fine() {
        let csv = CSV.replace('\n', "\r\n") + "\r\n";
        assert_eq!(parse_settlement(&csv).unwrap().len(), 2);
    }

    #[test]
    fn bad_files_are_rejected_with_the_line_number() {
        assert!(parse_settlement("ref,amt\nPAY-1,1.00").is_err());
        let bad_amount =
            "reference,amount,status,settled_at\nPAY-1,abc,SETTLED,2026-12-18T21:00:00Z";
        assert!(parse_settlement(bad_amount).unwrap_err().contains("line 2"));
        let bad_status = "reference,amount,status,settled_at\nPAY-1,1.00,PAID,2026-12-18T21:00:00Z";
        assert!(parse_settlement(bad_status).unwrap_err().contains("line 2"));
        let bad_date = "reference,amount,status,settled_at\nPAY-1,1.00,SETTLED,yesterday";
        assert!(parse_settlement(bad_date).is_err());
        let too_few = "reference,amount,status,settled_at\nPAY-1,1.00,SETTLED";
        assert!(parse_settlement(too_few).is_err());
    }

    // ------------------------------------------------ matching

    #[test]
    fn completed_and_settled_for_the_same_amount_matches() {
        let outcome = reconcile(
            &[record("PAY-1", dec!(350.00), SettlementStatus::Settled)],
            &[payment("PAY-1", PaymentStatus::Completed, dec!(350.00))],
        );
        assert_eq!(outcome.matched, 1);
        assert!(outcome.findings.is_empty());
    }

    #[test]
    fn failed_and_reversed_matches() {
        let outcome = reconcile(
            &[record("PAY-1", dec!(120.00), SettlementStatus::Reversed)],
            &[payment("PAY-1", PaymentStatus::Failed, dec!(120.00))],
        );
        assert_eq!(outcome.matched, 1);
        assert!(outcome.findings.is_empty());
    }

    // FR-26 story 3: 350.00 vs 300.00 -> 50.00 variance; Completed missing from file.
    #[test]
    fn amount_variance_and_missing_completed_are_flagged_exactly() {
        let short = payment("PAY-1", PaymentStatus::Completed, dec!(350.00));
        let missing = payment("PAY-2", PaymentStatus::Completed, dec!(200.00));
        let outcome = reconcile(
            &[record("PAY-1", dec!(300.00), SettlementStatus::Settled)],
            &[short.clone(), missing.clone()],
        );
        assert_eq!(outcome.matched, 0);
        assert_eq!(
            outcome.findings,
            vec![
                Finding {
                    payment_id: Some(short.id),
                    payment_reference: "PAY-1".into(),
                    paylink_status: "COMPLETED".into(),
                    biller_status: "SETTLED".into(),
                    amount_difference: dec!(-50.00),
                },
                Finding {
                    payment_id: Some(missing.id),
                    payment_reference: "PAY-2".into(),
                    paylink_status: "COMPLETED".into(),
                    biller_status: "MISSING".into(),
                    amount_difference: dec!(-200.00),
                },
            ]
        );
    }

    // Hard case #7: PayLink says Failed, the biller says it kept the money.
    #[test]
    fn failed_in_paylink_but_settled_by_biller_is_flagged() {
        let failed = payment("PAY-1", PaymentStatus::Failed, dec!(120.00));
        let outcome = reconcile(
            &[record("PAY-1", dec!(120.00), SettlementStatus::Settled)],
            std::slice::from_ref(&failed),
        );
        assert_eq!(
            outcome.findings,
            vec![Finding {
                payment_id: Some(failed.id),
                payment_reference: "PAY-1".into(),
                paylink_status: "FAILED".into(),
                biller_status: "SETTLED".into(),
                amount_difference: dec!(120.00),
            }]
        );
    }

    #[test]
    fn unknown_payments_are_always_flagged_for_resolution() {
        let settled = payment("PAY-1", PaymentStatus::Unknown, dec!(350.00));
        let absent = payment("PAY-2", PaymentStatus::Unknown, dec!(90.00));
        let outcome = reconcile(
            &[record("PAY-1", dec!(350.00), SettlementStatus::Settled)],
            &[settled, absent],
        );
        let statuses: Vec<_> = outcome
            .findings
            .iter()
            .map(|f| {
                (
                    f.payment_reference.as_str(),
                    f.paylink_status.as_str(),
                    f.biller_status.as_str(),
                )
            })
            .collect();
        assert_eq!(
            statuses,
            vec![
                ("PAY-1", "UNKNOWN", "SETTLED"),
                ("PAY-2", "UNKNOWN", "MISSING")
            ]
        );
    }

    #[test]
    fn a_reference_paylink_never_had_is_flagged() {
        let outcome = reconcile(
            &[record("GHOST", dec!(10.00), SettlementStatus::Settled)],
            &[],
        );
        assert_eq!(
            outcome.findings,
            vec![Finding {
                payment_id: None,
                payment_reference: "GHOST".into(),
                paylink_status: "MISSING".into(),
                biller_status: "SETTLED".into(),
                amount_difference: dec!(10.00),
            }]
        );
    }

    #[test]
    fn a_failed_payment_the_biller_never_got_is_fine() {
        let outcome = reconcile(&[], &[payment("PAY-1", PaymentStatus::Failed, dec!(5.00))]);
        assert_eq!(outcome.matched, 0);
        assert!(outcome.findings.is_empty());
    }
}
