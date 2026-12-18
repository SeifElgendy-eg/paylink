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
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

use crate::audit::{self, ActorType, AuditEntry};
use crate::payment_processing::PaymentStatus;
use crate::shared::clock::{Clock, cairo_day_bounds};
use crate::shared::error::{AppError, AppResult};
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

const HEADER: &str = "reference,amount,status,settled_at";
const MISSING: &str = "MISSING";
const DUPLICATE: &str = "DUPLICATE";
/// Column sizes in migrations/0006 (payment_reference, source_file).
const MAX_REFERENCE: usize = 100;
const MAX_SOURCE_FILE: usize = 255;

/// Parses `reference,amount,status,settled_at` CSV. Errors name the line.
// shortcut: plain comma split, no quoted fields; fine for the contract's format.
pub fn parse_settlement(csv: &str) -> Result<Vec<SettlementRecord>, String> {
    let mut lines = csv
        .lines()
        .map(str::trim)
        .enumerate()
        .filter(|(_, line)| !line.is_empty());
    match lines.next() {
        Some((_, header)) if header == HEADER => {}
        _ => return Err(format!("line 1: header must be `{HEADER}`")),
    }
    lines
        .map(|(index, line)| {
            let n = index + 1;
            let [reference, amount, status, settled_at] = line
                .split(',')
                .map(str::trim)
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| format!("line {n}: expected 4 columns"))?;
            if reference.is_empty() || reference.chars().count() > MAX_REFERENCE {
                return Err(format!(
                    "line {n}: reference must be 1 to {MAX_REFERENCE} characters"
                ));
            }
            let amount: Money = amount
                .parse()
                .map_err(|_| format!("line {n}: bad amount `{amount}`"))?;
            if amount.is_sign_negative() || amount.normalize().scale() > 2 {
                return Err(format!(
                    "line {n}: amount must be >= 0 with at most 2 decimals, got `{amount}`"
                ));
            }
            Ok(SettlementRecord {
                reference: reference.to_owned(),
                amount,
                status: match status {
                    "SETTLED" => SettlementStatus::Settled,
                    "REVERSED" => SettlementStatus::Reversed,
                    other => return Err(format!("line {n}: bad status `{other}`")),
                },
                settled_at: DateTime::parse_from_rfc3339(settled_at)
                    .map_err(|_| format!("line {n}: bad settled_at `{settled_at}`"))?
                    .with_timezone(&Utc),
            })
        })
        .collect()
}

fn status_name(status: PaymentStatus) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// What PayLink counts as paid to the biller.
fn paylink_kept(payment: &PaylinkPayment) -> Money {
    if payment.status == PaymentStatus::Completed {
        payment.bill_amount
    } else {
        Money::ZERO
    }
}

/// Compares the file with PayLink's payments (those it names + the ones the
/// biller should have listed). Pure: no database.
pub fn reconcile(records: &[SettlementRecord], payments: &[PaylinkPayment]) -> Outcome {
    let by_reference: HashMap<&str, &PaylinkPayment> =
        payments.iter().map(|p| (p.reference.as_str(), p)).collect();
    let mut outcome = Outcome {
        matched: 0,
        findings: Vec::new(),
    };

    let biller_kept = |r: &SettlementRecord| match r.status {
        SettlementStatus::Settled => r.amount,
        SettlementStatus::Reversed => Money::ZERO,
    };
    let mut times_listed: HashMap<&str, usize> = HashMap::new();
    for record in records {
        *times_listed.entry(record.reference.as_str()).or_default() += 1;
    }
    let mut reported_duplicates: HashSet<&str> = HashSet::new();

    for record in records {
        let reference = record.reference.as_str();
        // Listed more than once: one DUPLICATE finding for all its lines, never a match.
        if times_listed[reference] > 1 {
            if reported_duplicates.insert(reference) {
                let payment = by_reference.get(reference);
                let listed_total: Money = records
                    .iter()
                    .filter(|r| r.reference == reference)
                    .map(biller_kept)
                    .sum();
                outcome.findings.push(Finding {
                    payment_id: payment.map(|p| p.id),
                    payment_reference: reference.to_owned(),
                    paylink_status: payment
                        .map_or_else(|| MISSING.into(), |p| status_name(p.status)),
                    biller_status: DUPLICATE.into(),
                    amount_difference: listed_total
                        - payment.map_or(Money::ZERO, |p| paylink_kept(p)),
                });
            }
            continue;
        }
        let (biller_kept, biller_status) = match record.status {
            SettlementStatus::Settled => (record.amount, "SETTLED"),
            SettlementStatus::Reversed => (Money::ZERO, "REVERSED"),
        };
        let Some(payment) = by_reference.get(record.reference.as_str()) else {
            outcome.findings.push(Finding {
                payment_id: None,
                payment_reference: record.reference.clone(),
                paylink_status: MISSING.into(),
                biller_status: biller_status.into(),
                amount_difference: biller_kept,
            });
            continue;
        };
        let agrees = match (payment.status, record.status) {
            (PaymentStatus::Completed, SettlementStatus::Settled) => {
                payment.bill_amount == record.amount
            }
            (PaymentStatus::Failed | PaymentStatus::Refunded, SettlementStatus::Reversed) => true,
            // Unknown always needs a decision; everything else disagrees.
            _ => false,
        };
        if agrees {
            outcome.matched += 1;
        } else {
            outcome.findings.push(Finding {
                payment_id: Some(payment.id),
                payment_reference: record.reference.clone(),
                paylink_status: status_name(payment.status),
                biller_status: biller_status.into(),
                amount_difference: biller_kept - paylink_kept(payment),
            });
        }
    }

    let listed: HashSet<&str> = records.iter().map(|r| r.reference.as_str()).collect();
    for payment in payments {
        let expected = matches!(
            payment.status,
            PaymentStatus::Completed | PaymentStatus::Unknown
        );
        if expected && !listed.contains(payment.reference.as_str()) {
            outcome.findings.push(Finding {
                payment_id: Some(payment.id),
                payment_reference: payment.reference.clone(),
                paylink_status: status_name(payment.status),
                biller_status: MISSING.into(),
                amount_difference: -paylink_kept(payment),
            });
        }
    }
    outcome
}

/// Runs reconciliation for one settlement file and stores the report.
/// Audited as a SYSTEM action (scheduled runs); support staff use [`run_by`].
pub async fn run(db: &PgPool, clock: &dyn Clock, request: RunRequest) -> AppResult<Report> {
    run_as(db, clock, None, request).await
}

/// A support user's run: audited with their account (AGENTS rule 4).
pub async fn run_by(
    db: &PgPool,
    clock: &dyn Clock,
    actor_account_id: Uuid,
    request: RunRequest,
) -> AppResult<Report> {
    run_as(db, clock, Some(actor_account_id), request).await
}

async fn run_as(
    db: &PgPool,
    clock: &dyn Clock,
    actor_account_id: Option<Uuid>,
    request: RunRequest,
) -> AppResult<Report> {
    if request.source_file.chars().count() > MAX_SOURCE_FILE {
        return Err(AppError::BadRequest(format!(
            "source_file longer than {MAX_SOURCE_FILE} characters"
        )));
    }
    let records = parse_settlement(&request.content).map_err(AppError::BadRequest)?;
    let biller_id: Uuid = sqlx::query_scalar("SELECT id FROM billers WHERE code = $1")
        .bind(&request.biller_code)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("biller {}", request.biller_code)))?;

    // "That day" is the Cairo day of the settlement date (AGENTS rule 12).
    let noon = request
        .settlement_date
        .and_hms_opt(12, 0, 0)
        .expect("valid time")
        .and_utc();
    let (day_start, day_end) = cairo_day_bounds(noon);
    let references: Vec<&str> = records.iter().map(|r| r.reference.as_str()).collect();
    // payments is Track 3's table: read-only here.
    let payments: Vec<PaylinkPayment> = sqlx::query_as(
        "SELECT p.id, p.reference, p.status, p.bill_amount
         FROM payments p JOIN biller_services s ON s.id = p.biller_service_id
         WHERE s.biller_id = $2
           AND (p.reference = ANY($1)
                OR (p.status = $3 AND p.completed_at >= $5 AND p.completed_at < $6)
                OR (p.status = $4 AND p.unknown_at < $6))
         ORDER BY p.reference",
    )
    .bind(&references)
    .bind(biller_id)
    .bind(PaymentStatus::Completed)
    .bind(PaymentStatus::Unknown)
    .bind(day_start)
    .bind(day_end)
    .fetch_all(db)
    .await?;

    let outcome = reconcile(&records, &payments);
    // TODO(Track 3): for UNKNOWN findings, call Payment Processing's public
    // resolve API (Unknown -> Completed when SETTLED, Unknown -> Failed when
    // MISSING, resolved_by = RECONCILIATION) once it exists. Until then they
    // stay as discrepancies; this module never writes payments.status.

    let mut tx = db.begin().await?;
    // Same file twice -> 409. The lock makes two concurrent runs of it queue up.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!(
            "reconciliation:{biller_id}:{}:{}",
            request.settlement_date, request.source_file
        ))
        .execute(&mut *tx)
        .await?;
    let already_run: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM reconciliation_reports
                        WHERE biller_id = $1 AND settlement_date = $2 AND source_file = $3)",
    )
    .bind(biller_id)
    .bind(request.settlement_date)
    .bind(&request.source_file)
    .fetch_one(&mut *tx)
    .await?;
    if already_run {
        return Err(AppError::Conflict(format!(
            "{} for {} was already reconciled",
            request.source_file, request.settlement_date
        )));
    }
    let mut report: Report = sqlx::query_as(
        "INSERT INTO reconciliation_reports
             (biller_id, settlement_date, source_file, total_matched, total_discrepancies, generated_at)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
    )
    .bind(biller_id)
    .bind(request.settlement_date)
    .bind(&request.source_file)
    .bind(outcome.matched)
    .bind(outcome.findings.len() as i32)
    .bind(clock.now())
    .fetch_one(&mut *tx)
    .await?;
    for finding in outcome.findings {
        let discrepancy: Discrepancy = sqlx::query_as(
            "INSERT INTO reconciliation_discrepancies
                 (report_id, payment_id, payment_reference, paylink_status, biller_status, amount_difference)
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
        )
        .bind(report.id)
        .bind(finding.payment_id)
        .bind(&finding.payment_reference)
        .bind(&finding.paylink_status)
        .bind(&finding.biller_status)
        .bind(finding.amount_difference)
        .fetch_one(&mut *tx)
        .await?;
        report.discrepancies.push(discrepancy);
    }
    audit::record(
        &mut tx,
        AuditEntry {
            actor_account_id,
            actor_type: if actor_account_id.is_some() {
                ActorType::User
            } else {
                ActorType::System
            },
            action: "RECONCILIATION_RUN".into(),
            entity_type: "reconciliation_report".into(),
            entity_id: report.id,
            reason: format!(
                "{} {}: {} matched, {} discrepancies",
                request.biller_code,
                request.settlement_date,
                report.total_matched,
                report.total_discrepancies
            ),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(report)
}

/// Newest reports first (last 50), with their discrepancies.
pub async fn list_reports(db: &PgPool) -> AppResult<Vec<Report>> {
    let mut reports: Vec<Report> = sqlx::query_as(
        "SELECT * FROM reconciliation_reports ORDER BY generated_at DESC, id LIMIT 50",
    )
    .fetch_all(db)
    .await?;
    let ids: Vec<Uuid> = reports.iter().map(|r| r.id).collect();
    let discrepancies: Vec<Discrepancy> = sqlx::query_as(
        "SELECT * FROM reconciliation_discrepancies WHERE report_id = ANY($1) ORDER BY payment_reference",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    for d in discrepancies {
        if let Some(report) = reports.iter_mut().find(|r| r.id == d.report_id) {
            report.discrepancies.push(d);
        }
    }
    Ok(reports)
}

/// Support marks a discrepancy as handled; audited in the same transaction.
pub async fn resolve(
    db: &PgPool,
    clock: &dyn Clock,
    discrepancy_id: Uuid,
    actor_account_id: Uuid,
    reason: &str,
) -> AppResult<Discrepancy> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(AppError::BadRequest("a reason is required".into()));
    }
    let mut tx = db.begin().await?;
    let resolved: Option<Discrepancy> = sqlx::query_as(
        "UPDATE reconciliation_discrepancies
         SET resolved = true, resolved_by_account_id = $2, resolved_at = $3
         WHERE id = $1 AND NOT resolved RETURNING *",
    )
    .bind(discrepancy_id)
    .bind(actor_account_id)
    .bind(clock.now())
    .fetch_optional(&mut *tx)
    .await?;
    let Some(discrepancy) = resolved else {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM reconciliation_discrepancies WHERE id = $1)",
        )
        .bind(discrepancy_id)
        .fetch_one(&mut *tx)
        .await?;
        return Err(if exists {
            AppError::Conflict("discrepancy already resolved".into())
        } else {
            AppError::NotFound("discrepancy".into())
        });
    };
    audit::record(
        &mut tx,
        AuditEntry {
            actor_account_id: Some(actor_account_id),
            actor_type: ActorType::User,
            action: "RECONCILIATION_DISCREPANCY_RESOLVED".into(),
            entity_type: "reconciliation_discrepancy".into(),
            entity_id: discrepancy_id,
            reason: reason.into(),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(discrepancy)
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

    #[test]
    fn too_long_reference_is_rejected_with_the_line() {
        let csv = format!(
            "reference,amount,status,settled_at\nPAY-1,1.00,SETTLED,2026-12-18T21:00:00Z\n{},1.00,SETTLED,2026-12-18T21:00:00Z",
            "R".repeat(101)
        );
        let err = parse_settlement(&csv).unwrap_err();
        assert!(err.contains("line 3") && err.contains("100"), "{err}");
        let ok = format!(
            "reference,amount,status,settled_at\n{},1.00,SETTLED,2026-12-18T21:00:00Z",
            "R".repeat(100)
        );
        assert!(parse_settlement(&ok).is_ok());
    }

    #[test]
    fn negative_or_sub_piaster_amounts_are_rejected_with_the_line() {
        let negative =
            "reference,amount,status,settled_at\nPAY-1,-5.00,SETTLED,2026-12-18T21:00:00Z";
        assert!(parse_settlement(negative).unwrap_err().contains("line 2"));
        let three_places =
            "reference,amount,status,settled_at\nPAY-1,1.005,SETTLED,2026-12-18T21:00:00Z";
        assert!(
            parse_settlement(three_places)
                .unwrap_err()
                .contains("line 2")
        );
        let trailing_zero =
            "reference,amount,status,settled_at\nPAY-1,1.500,SETTLED,2026-12-18T21:00:00Z";
        assert_eq!(
            parse_settlement(trailing_zero).unwrap()[0].amount,
            dec!(1.50)
        );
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

    // Listed twice: one discrepancy, never two matches.
    #[test]
    fn a_reference_listed_twice_is_a_discrepancy_not_two_matches() {
        let paid = payment("PAY-1", PaymentStatus::Completed, dec!(350.00));
        let outcome = reconcile(
            &[
                record("PAY-1", dec!(350.00), SettlementStatus::Settled),
                record("PAY-1", dec!(350.00), SettlementStatus::Settled),
            ],
            std::slice::from_ref(&paid),
        );
        assert_eq!(outcome.matched, 0);
        assert_eq!(
            outcome.findings,
            vec![Finding {
                payment_id: Some(paid.id),
                payment_reference: "PAY-1".into(),
                paylink_status: "COMPLETED".into(),
                biller_status: "DUPLICATE".into(),
                amount_difference: dec!(350.00),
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
