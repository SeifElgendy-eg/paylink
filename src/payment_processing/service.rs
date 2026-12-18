//! Payment Processing core engine — OWNER: Track 3.
//! Depends only on module traits (`WalletService`, `FeeService`, `FraudChecker`,
//! `BillerAdapter`, `EventPublisher`, `Clock`) so every flow is testable with fakes.

use crate::accounts_wallet::{
    LedgerEntryType, SYSTEM_ACCOUNT_ID, VerificationLevel, WalletService,
};
use crate::biller_integration::{BillerOutcome, PaymentRequest};
use crate::fraud_checks::{FraudChecker, FraudContext};
use crate::payment_processing::{PaymentStatus, ResolutionSource};
use crate::shared::clock::Clock;
use crate::shared::clock::cairo_day_bounds;
use crate::shared::events::{EventPublisher, PaymentEvent};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::biller_integration::{BillerAdapter, BillerError};
use crate::fees_commissions::FeeService;
use crate::shared::error::{AppError, AppResult};
use crate::shared::money::Money;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct InquiryResponse {
    #[schema(value_type = String)]
    pub bill_amount: Money,
    #[schema(value_type = String)]
    pub service_fee: Money,
    #[schema(value_type = String)]
    pub total_amount: Money,
    pub customer_name: Option<String>,
}

/// FR-8: ask the biller for the amount due (unless the customer supplied it,
/// e.g. mobile top-up), then ask `FeeService` for the fee and total.
pub async fn inquire_payment(
    db: &PgPool,
    service_id: Uuid,
    fields: &Value,
    supplied_amount: Option<Money>,
    biller: &dyn BillerAdapter,
    fees: &dyn FeeService,
) -> AppResult<InquiryResponse> {
    let (bill_amount, customer_name) = match supplied_amount {
        Some(amount) => (amount, None),
        None => {
            let quote = biller.inquire(fields).await.map_err(|err| match err {
                BillerError::BadResponse(msg) => AppError::BadRequest(msg),
                BillerError::Timeout => AppError::Internal("biller inquiry timed out".into()),
                BillerError::Unreachable(msg) => AppError::Internal(msg),
            })?;
            (quote.bill_amount, quote.customer_name)
        }
    };

    let fee_quote = fees.quote(db, service_id, bill_amount).await?;

    Ok(InquiryResponse {
        bill_amount: fee_quote.bill_amount,
        service_fee: fee_quote.service_fee,
        total_amount: fee_quote.total_amount,
        customer_name,
    })
}

/// FR-10: 64-char lowercase hex SHA-256 of the payment request fields.
/// Stored in `payments.request_hash` to detect same Idempotency-Key + different body (409).
pub fn compute_request_hash(
    biller_service_id: Uuid,
    bill_amount: Money,
    biller_input_data: &Value,
) -> String {
    let canonical = serde_json::json!({
        "biller_service_id": biller_service_id,
        "bill_amount": bill_amount.normalize().to_string(),
        "biller_input_data": biller_input_data,
    });
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string().as_bytes());
    hex::encode(hasher.finalize())
}

/// FR-13: Unknown payment re-query backoff schedule:
/// - retry 0 -> +1 min
/// - retry 1 -> +5 min
/// - retry 2 -> +15 min
/// - retry >= 3 -> None (wait for nightly reconciliation)
pub fn next_requery_at(retry_count: i16, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let delay_mins = match retry_count {
        0 => 1,
        1 => 5,
        2 => 15,
        _ => return None,
    };
    Some(now + chrono::Duration::minutes(delay_mins))
}

pub struct PaymentDeps<'a> {
    pub wallet: &'a dyn WalletService,
    pub fees: &'a dyn FeeService,
    pub fraud: &'a dyn FraudChecker,
    pub biller: &'a dyn BillerAdapter,
    pub events: &'a dyn EventPublisher,
    pub clock: &'a dyn Clock,
}

#[derive(Debug, Clone)]
pub struct ExecutePaymentInput {
    pub customer_account_id: Uuid,
    pub agent_account_id: Option<Uuid>,
    pub biller_service_id: Uuid,
    pub idempotency_key: String,
    pub bill_amount: Money,
    pub biller_input_data: Value,
    pub verification_level: VerificationLevel,
    pub is_blocked: bool,
    pub blocked_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct PaymentRecord {
    pub id: Uuid,
    pub customer_account_id: Uuid,
    pub agent_account_id: Option<Uuid>,
    pub biller_service_id: Uuid,
    pub reference: String,
    pub idempotency_key: String,
    pub request_hash: String,
    pub bill_amount: Money,
    pub service_fee: Money,
    pub total_amount: Money,
    pub status: PaymentStatus,
    pub failure_reason: Option<String>,
    pub biller_reference: Option<String>,
    pub biller_response_code: Option<String>,
    pub resolved_by: Option<ResolutionSource>,
    pub retry_count: i16,
    pub next_requery_at: Option<DateTime<Utc>>,
}

const PAYMENT_COLUMNS: &str = "
    id, customer_account_id, agent_account_id, biller_service_id,
    reference, idempotency_key, request_hash,
    bill_amount, service_fee, total_amount,
    status, failure_reason, biller_reference, biller_response_code,
    resolved_by, retry_count, next_requery_at
";

pub async fn execute_payment(
    db: &PgPool,
    input: ExecutePaymentInput,
    deps: &PaymentDeps<'_>,
) -> AppResult<PaymentRecord> {
    let request_hash = compute_request_hash(
        input.biller_service_id,
        input.bill_amount,
        &input.biller_input_data,
    );

    // 1. FR-10 Idempotency check
    let existing = sqlx::query_as::<_, PaymentRecord>(&format!(
        "SELECT {PAYMENT_COLUMNS} FROM payments
         WHERE customer_account_id = $1 AND idempotency_key = $2"
    ))
    .bind(input.customer_account_id)
    .bind(&input.idempotency_key)
    .fetch_optional(db)
    .await?;

    if let Some(record) = existing {
        if record.request_hash == request_hash {
            return Ok(record);
        }
        return Err(AppError::Conflict(
            "idempotency key reused with a different request body".into(),
        ));
    }

    // 2. Fee quote
    let fee_quote = deps
        .fees
        .quote(db, input.biller_service_id, input.bill_amount)
        .await?;

    let now = deps.clock.now();
    let payment_id = Uuid::new_v4();
    let reference = format!(
        "PAY-{}-{}",
        now.format("%Y%m%d"),
        payment_id.simple().to_string()[..8].to_uppercase()
    );

    // 3. Transaction 1: Fraud check -> Hold -> SentToBiller (or Rejected)
    let mut tx = db.begin().await?;

    let (day_start, day_end) = cairo_day_bounds(now);
    let window_start = now - chrono::Duration::seconds(60);

    let payments_in_window: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM payments
         WHERE customer_account_id = $1 AND initiated_at >= $2",
    )
    .bind(input.customer_account_id)
    .bind(window_start)
    .fetch_one(&mut *tx)
    .await?;

    let paid_today: Money = sqlx::query_scalar(
        "SELECT COALESCE(SUM(total_amount), 0) FROM payments
         WHERE customer_account_id = $1
           AND initiated_at >= $2 AND initiated_at < $3
           AND status NOT IN ('REJECTED', 'FAILED', 'REFUNDED')",
    )
    .bind(input.customer_account_id)
    .bind(day_start)
    .bind(day_end)
    .fetch_one(&mut *tx)
    .await?;

    let fraud_ctx = FraudContext {
        account_id: input.customer_account_id,
        verification_level: input.verification_level,
        is_blocked: input.is_blocked,
        blocked_until: input.blocked_until,
        amount: fee_quote.total_amount,
        payments_in_window: payments_in_window as u32,
        paid_today,
        now,
    };

    if let Err(rejection) = deps.fraud.check(&fraud_ctx) {
        let record = sqlx::query_as::<_, PaymentRecord>(&format!(
            "INSERT INTO payments (
                id, customer_account_id, agent_account_id, biller_service_id,
                reference, idempotency_key, request_hash, biller_input_data,
                bill_amount, service_fee, total_amount, status, failure_reason,
                initiated_at, rejected_at, updated_at
             ) VALUES (
                $1, $2, $3, $4, $5, $6, $7, $8,
                $9, $10, $11, $12, $13, $14, $14, $14
             ) RETURNING {PAYMENT_COLUMNS}"
        ))
        .bind(payment_id)
        .bind(input.customer_account_id)
        .bind(input.agent_account_id)
        .bind(input.biller_service_id)
        .bind(&reference)
        .bind(&input.idempotency_key)
        .bind(&request_hash)
        .bind(&input.biller_input_data)
        .bind(fee_quote.bill_amount)
        .bind(fee_quote.service_fee)
        .bind(fee_quote.total_amount)
        .bind(PaymentStatus::Rejected)
        .bind(&rejection.reason)
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;

        tx.commit().await?;
        publish_event(deps.events, &record, Some(rejection.reason), now).await;
        return Ok(record);
    }

    sqlx::query(
        "INSERT INTO payments (
            id, customer_account_id, agent_account_id, biller_service_id,
            reference, idempotency_key, request_hash, biller_input_data,
            bill_amount, service_fee, total_amount, status,
            initiated_at, funds_held_at, sent_to_biller_at, updated_at
         ) VALUES (
            $1, $2, $3, $4, $5, $6, $7, $8,
            $9, $10, $11, $12, $13, $13, $13, $13
         )",
    )
    .bind(payment_id)
    .bind(input.customer_account_id)
    .bind(input.agent_account_id)
    .bind(input.biller_service_id)
    .bind(&reference)
    .bind(&input.idempotency_key)
    .bind(&request_hash)
    .bind(&input.biller_input_data)
    .bind(fee_quote.bill_amount)
    .bind(fee_quote.service_fee)
    .bind(fee_quote.total_amount)
    .bind(PaymentStatus::SentToBiller)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // After the payment row: the HOLD ledger entry references it (foreign key).
    // Same transaction, so a failed hold (not enough money) undoes the insert.
    deps.wallet
        .hold(
            &mut tx,
            input.customer_account_id,
            fee_quote.total_amount,
            payment_id,
        )
        .await?;

    tx.commit().await?;

    // 4. Call biller outside any DB transaction
    let biller_req = PaymentRequest {
        reference: reference.clone(),
        fields: input.biller_input_data.clone(),
        bill_amount: fee_quote.bill_amount,
    };
    let biller_outcome = deps.biller.pay(&biller_req).await;

    // 5. Transaction 2: Finalize state + ledger + publish event after commit
    let done_at = deps.clock.now();
    let mut tx = db.begin().await?;

    let (record, event_reason, should_publish) = match biller_outcome {
        Ok(res) if res.outcome == BillerOutcome::Success => {
            deps.wallet
                .capture(
                    &mut tx,
                    input.customer_account_id,
                    fee_quote.total_amount,
                    payment_id,
                )
                .await?;
            if fee_quote.service_fee > Money::ZERO {
                deps.wallet
                    .credit(
                        &mut tx,
                        SYSTEM_ACCOUNT_ID,
                        fee_quote.service_fee,
                        LedgerEntryType::FeeIncome,
                        &reference,
                        Some(payment_id),
                        None,
                    )
                    .await?;
            }
            if let Some(agent_id) = input.agent_account_id {
                let commission = deps.fees.agent_commission(fee_quote.service_fee);
                if commission > Money::ZERO {
                    deps.wallet
                        .credit(
                            &mut tx,
                            agent_id,
                            commission,
                            LedgerEntryType::Commission,
                            &reference,
                            Some(payment_id),
                            None,
                        )
                        .await?;
                }
            }

            let record = sqlx::query_as::<_, PaymentRecord>(&format!(
                "UPDATE payments
                 SET status = $2, biller_reference = $3, resolved_by = $4,
                     completed_at = $5, updated_at = $5
                 WHERE id = $1
                 RETURNING {PAYMENT_COLUMNS}"
            ))
            .bind(payment_id)
            .bind(PaymentStatus::Completed)
            .bind(&res.biller_reference)
            .bind(ResolutionSource::Direct)
            .bind(done_at)
            .fetch_one(&mut *tx)
            .await?;

            (record, None, true)
        }
        Ok(res) if res.outcome == BillerOutcome::Refused => {
            deps.wallet
                .release_hold(
                    &mut tx,
                    input.customer_account_id,
                    fee_quote.total_amount,
                    payment_id,
                )
                .await?;

            let reason = res
                .message
                .clone()
                .or_else(|| res.response_code.clone())
                .unwrap_or_else(|| "biller refused payment".into());

            let record = sqlx::query_as::<_, PaymentRecord>(&format!(
                "UPDATE payments
                 SET status = $2, failure_reason = $3, biller_reference = $4,
                     biller_response_code = $5, resolved_by = $6,
                     failed_at = $7, refunded_at = $7, updated_at = $7
                 WHERE id = $1
                 RETURNING {PAYMENT_COLUMNS}"
            ))
            .bind(payment_id)
            .bind(PaymentStatus::Refunded)
            .bind(&reason)
            .bind(&res.biller_reference)
            .bind(&res.response_code)
            .bind(ResolutionSource::Direct)
            .bind(done_at)
            .fetch_one(&mut *tx)
            .await?;

            (record, Some(reason), true)
        }
        Ok(res) => {
            // BillerOutcome::Pending (e.g. TopUpNet 202 ACCEPTED)
            let record = sqlx::query_as::<_, PaymentRecord>(&format!(
                "UPDATE payments
                 SET biller_reference = $2, updated_at = $3
                 WHERE id = $1
                 RETURNING {PAYMENT_COLUMNS}"
            ))
            .bind(payment_id)
            .bind(&res.biller_reference)
            .bind(done_at)
            .fetch_one(&mut *tx)
            .await?;

            (record, None, false)
        }
        Err(_) => {
            // Timeout / Unreachable -> Unknown, keep hold, schedule +1 min re-query
            let next_req = next_requery_at(0, done_at);
            let reason = "biller did not respond in time; payment is processing".to_string();

            let record = sqlx::query_as::<_, PaymentRecord>(&format!(
                "UPDATE payments
                 SET status = $2, next_requery_at = $3, unknown_at = $4, updated_at = $4
                 WHERE id = $1
                 RETURNING {PAYMENT_COLUMNS}"
            ))
            .bind(payment_id)
            .bind(PaymentStatus::Unknown)
            .bind(next_req)
            .bind(done_at)
            .fetch_one(&mut *tx)
            .await?;

            (record, Some(reason), true)
        }
    };

    tx.commit().await?;

    if should_publish {
        publish_event(deps.events, &record, event_reason, done_at).await;
    }

    Ok(record)
}

async fn publish_event(
    events: &dyn EventPublisher,
    record: &PaymentRecord,
    reason: Option<String>,
    occurred_at: DateTime<Utc>,
) {
    events
        .publish(PaymentEvent {
            payment_id: record.id,
            reference: record.reference.clone(),
            customer_account_id: record.customer_account_id,
            status: record.status,
            reason,
            bill_amount: record.bill_amount,
            service_fee: record.service_fee,
            total_amount: record.total_amount,
            occurred_at,
        })
        .await;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallbackOutcome {
    pub payment: PaymentRecord,
    pub duplicate: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct LedgerEntrySummary {
    pub id: Uuid,
    #[sqlx(rename = "type")]
    pub entry_type: LedgerEntryType,
    pub amount: Money,
    pub reference: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaymentDetails {
    pub payment: PaymentRecord,
    pub timeline: Vec<(PaymentStatus, DateTime<Utc>)>,
    pub ledger_entries: Vec<LedgerEntrySummary>,
}

/// Shared settlement helper for callbacks (FR-14) and re-queries (FR-13).
async fn settle_payment(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    record: &PaymentRecord,
    res: &crate::biller_integration::BillerResult,
    source: ResolutionSource,
    deps: &PaymentDeps<'_>,
    now: DateTime<Utc>,
) -> AppResult<(PaymentRecord, Option<String>)> {
    match res.outcome {
        BillerOutcome::Success => {
            deps.wallet
                .capture(
                    tx,
                    record.customer_account_id,
                    record.total_amount,
                    record.id,
                )
                .await?;
            if record.service_fee > Money::ZERO {
                deps.wallet
                    .credit(
                        tx,
                        SYSTEM_ACCOUNT_ID,
                        record.service_fee,
                        LedgerEntryType::FeeIncome,
                        &record.reference,
                        Some(record.id),
                        None,
                    )
                    .await?;
            }
            if let Some(agent_id) = record.agent_account_id {
                let commission = deps.fees.agent_commission(record.service_fee);
                if commission > Money::ZERO {
                    deps.wallet
                        .credit(
                            tx,
                            agent_id,
                            commission,
                            LedgerEntryType::Commission,
                            &record.reference,
                            Some(record.id),
                            None,
                        )
                        .await?;
                }
            }

            let updated = sqlx::query_as::<_, PaymentRecord>(&format!(
                "UPDATE payments
                 SET status = $2, biller_reference = COALESCE($3, biller_reference),
                     resolved_by = $4, next_requery_at = NULL,
                     completed_at = $5, updated_at = $5
                 WHERE id = $1
                 RETURNING {PAYMENT_COLUMNS}"
            ))
            .bind(record.id)
            .bind(PaymentStatus::Completed)
            .bind(&res.biller_reference)
            .bind(source)
            .bind(now)
            .fetch_one(&mut **tx)
            .await?;

            Ok((updated, None))
        }
        BillerOutcome::Refused => {
            deps.wallet
                .release_hold(
                    tx,
                    record.customer_account_id,
                    record.total_amount,
                    record.id,
                )
                .await?;

            let reason = res
                .message
                .clone()
                .or_else(|| res.response_code.clone())
                .unwrap_or_else(|| "biller refused payment".into());

            let updated = sqlx::query_as::<_, PaymentRecord>(&format!(
                "UPDATE payments
                 SET status = $2, failure_reason = $3,
                     biller_reference = COALESCE($4, biller_reference),
                     biller_response_code = $5, resolved_by = $6,
                     next_requery_at = NULL,
                     failed_at = $7, refunded_at = $7, updated_at = $7
                 WHERE id = $1
                 RETURNING {PAYMENT_COLUMNS}"
            ))
            .bind(record.id)
            .bind(PaymentStatus::Refunded)
            .bind(&reason)
            .bind(&res.biller_reference)
            .bind(&res.response_code)
            .bind(source)
            .bind(now)
            .fetch_one(&mut **tx)
            .await?;

            Ok((updated, Some(reason)))
        }
        BillerOutcome::Pending => Ok((record.clone(), None)),
    }
}

/// FR-14: Process an async TopUpNet callback. Duplicates on an already-resolved
/// payment are ignored and logged (`duplicate: true`).
pub async fn handle_topupnet_callback(
    db: &PgPool,
    payload: &Value,
    deps: &PaymentDeps<'_>,
) -> AppResult<CallbackOutcome> {
    let biller_result =
        crate::biller_integration::topupnet::parse_callback(payload).map_err(|err| match err {
            BillerError::BadResponse(msg) => AppError::BadRequest(msg),
            other => AppError::Internal(other.to_string()),
        })?;

    let now = deps.clock.now();
    let mut tx = db.begin().await?;

    let record = sqlx::query_as::<_, PaymentRecord>(&format!(
        "SELECT {PAYMENT_COLUMNS} FROM payments WHERE reference = $1 FOR UPDATE"
    ))
    .bind(&biller_result.payment_reference)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        AppError::NotFound(format!(
            "payment {} not found",
            biller_result.payment_reference
        ))
    })?;

    if !matches!(
        record.status,
        PaymentStatus::SentToBiller | PaymentStatus::Unknown
    ) {
        tracing::info!(
            reference = %record.reference,
            status = ?record.status,
            "ignoring duplicate TopUpNet callback for already-resolved payment"
        );
        tx.commit().await?;
        return Ok(CallbackOutcome {
            payment: record,
            duplicate: true,
        });
    }

    let (updated, reason) = settle_payment(
        &mut tx,
        &record,
        &biller_result,
        ResolutionSource::Callback,
        deps,
        now,
    )
    .await?;

    tx.commit().await?;
    publish_event(deps.events, &updated, reason, now).await;

    Ok(CallbackOutcome {
        payment: updated,
        duplicate: false,
    })
}

/// FR-13: Re-query all `Unknown` payments where `next_requery_at <= clock.now()`,
/// all through `deps.biller`. Use [`requery_due_payments_for_service`] when
/// payments of different billers may be due.
pub async fn requery_due_payments(
    db: &PgPool,
    deps: &PaymentDeps<'_>,
) -> AppResult<Vec<PaymentRecord>> {
    requery_due(db, None, deps).await
}

/// Biller services that have at least one `Unknown` payment due for a re-query.
pub async fn services_with_due_requeries(db: &PgPool, now: DateTime<Utc>) -> AppResult<Vec<Uuid>> {
    let services = sqlx::query_scalar(
        "SELECT DISTINCT biller_service_id FROM payments
         WHERE status = $1 AND next_requery_at IS NOT NULL AND next_requery_at <= $2",
    )
    .bind(PaymentStatus::Unknown)
    .bind(now)
    .fetch_all(db)
    .await?;
    Ok(services)
}

/// FR-13: like [`requery_due_payments`], but only the payments of one biller
/// service, so `deps.biller` is always that service's own adapter.
pub async fn requery_due_payments_for_service(
    db: &PgPool,
    biller_service_id: Uuid,
    deps: &PaymentDeps<'_>,
) -> AppResult<Vec<PaymentRecord>> {
    requery_due(db, Some(biller_service_id), deps).await
}

async fn requery_due(
    db: &PgPool,
    biller_service_id: Option<Uuid>,
    deps: &PaymentDeps<'_>,
) -> AppResult<Vec<PaymentRecord>> {
    let now = deps.clock.now();

    let due = sqlx::query_as::<_, PaymentRecord>(&format!(
        "SELECT {PAYMENT_COLUMNS} FROM payments
         WHERE status = 'UNKNOWN'
           AND next_requery_at IS NOT NULL
           AND next_requery_at <= $1
           AND ($2::uuid IS NULL OR biller_service_id = $2)
         ORDER BY next_requery_at ASC"
    ))
    .bind(now)
    .bind(biller_service_id)
    .fetch_all(db)
    .await?;

    let mut results = Vec::with_capacity(due.len());

    for payment in due {
        let query_res = deps.biller.query_status(&payment.reference).await;

        let mut tx = db.begin().await?;
        let current = sqlx::query_as::<_, PaymentRecord>(&format!(
            "SELECT {PAYMENT_COLUMNS} FROM payments WHERE id = $1 FOR UPDATE"
        ))
        .bind(payment.id)
        .fetch_one(&mut *tx)
        .await?;

        if current.status != PaymentStatus::Unknown {
            tx.commit().await?;
            continue;
        }

        match query_res {
            Ok(res) if matches!(res.outcome, BillerOutcome::Success | BillerOutcome::Refused) => {
                let (updated, reason) = settle_payment(
                    &mut tx,
                    &current,
                    &res,
                    ResolutionSource::Requery,
                    deps,
                    now,
                )
                .await?;
                tx.commit().await?;
                publish_event(deps.events, &updated, reason, now).await;
                results.push(updated);
            }
            _ => {
                let next_retry = current.retry_count + 1;
                let next_at = next_requery_at(next_retry, now);
                let updated = sqlx::query_as::<_, PaymentRecord>(&format!(
                    "UPDATE payments
                     SET retry_count = $2, next_requery_at = $3, updated_at = $4
                     WHERE id = $1
                     RETURNING {PAYMENT_COLUMNS}"
                ))
                .bind(current.id)
                .bind(next_retry)
                .bind(next_at)
                .bind(now)
                .fetch_one(&mut *tx)
                .await?;
                tx.commit().await?;
                results.push(updated);
            }
        }
    }

    Ok(results)
}

#[derive(sqlx::FromRow)]
struct TimelineRow {
    initiated_at: DateTime<Utc>,
    funds_held_at: Option<DateTime<Utc>>,
    sent_to_biller_at: Option<DateTime<Utc>>,
    unknown_at: Option<DateTime<Utc>>,
    completed_at: Option<DateTime<Utc>>,
    failed_at: Option<DateTime<Utc>>,
    rejected_at: Option<DateTime<Utc>>,
    refunded_at: Option<DateTime<Utc>>,
}

/// FR-20: Fetch a payment by reference with its timeline and ledger entries.
pub async fn get_payment_by_reference(db: &PgPool, reference: &str) -> AppResult<PaymentDetails> {
    let payment = sqlx::query_as::<_, PaymentRecord>(&format!(
        "SELECT {PAYMENT_COLUMNS} FROM payments WHERE reference = $1"
    ))
    .bind(reference)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("payment {reference} not found")))?;

    let row = sqlx::query_as::<_, TimelineRow>(
        "SELECT initiated_at, funds_held_at, sent_to_biller_at, unknown_at,
                completed_at, failed_at, rejected_at, refunded_at
         FROM payments WHERE id = $1",
    )
    .bind(payment.id)
    .fetch_one(db)
    .await?;

    let mut timeline = vec![(PaymentStatus::Initiated, row.initiated_at)];
    for (status, ts) in [
        (PaymentStatus::FundsHeld, row.funds_held_at),
        (PaymentStatus::SentToBiller, row.sent_to_biller_at),
        (PaymentStatus::Unknown, row.unknown_at),
        (PaymentStatus::Completed, row.completed_at),
        (PaymentStatus::Failed, row.failed_at),
        (PaymentStatus::Rejected, row.rejected_at),
        (PaymentStatus::Refunded, row.refunded_at),
    ] {
        if let Some(at) = ts {
            timeline.push((status, at));
        }
    }
    timeline.sort_by_key(|(_, at)| *at);

    let ledger_entries = sqlx::query_as::<_, LedgerEntrySummary>(
        "SELECT id, type, amount, reference, created_at
         FROM ledger_entries
         WHERE payment_id = $1
         ORDER BY created_at ASC",
    )
    .bind(payment.id)
    .fetch_all(db)
    .await?;

    Ok(PaymentDetails {
        payment,
        timeline,
        ledger_entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use serde_json::json;
    use sqlx::postgres::PgPoolOptions;

    use crate::biller_integration::{BillQuote, BillerError, BillerResult, PaymentRequest};
    use crate::fees_commissions::FeeQuote;
    use crate::shared::error::AppError;
    use crate::shared::money::dec;

    struct FakeBiller {
        quote: Result<BillQuote, String>,
    }

    #[async_trait]
    impl BillerAdapter for FakeBiller {
        async fn inquire(&self, _fields: &Value) -> Result<BillQuote, BillerError> {
            match &self.quote {
                Ok(q) => Ok(q.clone()),
                Err(msg) => Err(BillerError::BadResponse(msg.clone())),
            }
        }
        async fn pay(&self, _request: &PaymentRequest) -> Result<BillerResult, BillerError> {
            unreachable!()
        }
        async fn query_status(
            &self,
            _payment_reference: &str,
        ) -> Result<BillerResult, BillerError> {
            unreachable!()
        }
    }

    struct FakeFees {
        fee: Money,
    }

    #[async_trait]
    impl FeeService for FakeFees {
        async fn quote(
            &self,
            _db: &PgPool,
            _service_id: Uuid,
            bill_amount: Money,
        ) -> AppResult<FeeQuote> {
            Ok(FeeQuote {
                bill_amount,
                service_fee: self.fee,
                total_amount: bill_amount + self.fee,
            })
        }

        fn agent_commission(&self, service_fee: Money) -> Money {
            service_fee * dec!(0.40)
        }
    }

    fn lazy_pool() -> PgPool {
        PgPoolOptions::new()
            .connect_lazy("postgres://localhost/paylink")
            .expect("lazy pool")
    }

    #[tokio::test]
    async fn inquiry_returns_amount_fee_total_and_customer_name() {
        let biller = FakeBiller {
            quote: Ok(BillQuote {
                bill_amount: dec!(350.00),
                customer_name: Some("Ahmed Ali".into()),
            }),
        };
        let fees = FakeFees { fee: dec!(2.50) };

        let res = inquire_payment(
            &lazy_pool(),
            Uuid::new_v4(),
            &json!({"meter_number": "12345678"}),
            None,
            &biller,
            &fees,
        )
        .await
        .unwrap();

        assert_eq!(res.bill_amount, dec!(350.00));
        assert_eq!(res.service_fee, dec!(2.50));
        assert_eq!(res.total_amount, dec!(352.50));
        assert_eq!(res.customer_name.as_deref(), Some("Ahmed Ali"));
    }

    #[tokio::test]
    async fn inquiry_with_supplied_amount_skips_biller_and_quotes_fee() {
        let biller = FakeBiller {
            quote: Err("TopUpNet does not support inquiry".into()),
        };
        let fees = FakeFees { fee: dec!(1.00) };

        let res = inquire_payment(
            &lazy_pool(),
            Uuid::new_v4(),
            &json!({"phone_number": "01012345678"}),
            Some(dec!(50.00)),
            &biller,
            &fees,
        )
        .await
        .unwrap();

        assert_eq!(res.bill_amount, dec!(50.00));
        assert_eq!(res.service_fee, dec!(1.00));
        assert_eq!(res.total_amount, dec!(51.00));
        assert_eq!(res.customer_name, None);
    }

    #[tokio::test]
    async fn inquiry_maps_biller_refusal_to_bad_request() {
        let biller = FakeBiller {
            quote: Err("E100 Meter not found".into()),
        };
        let fees = FakeFees { fee: dec!(2.50) };

        let err = inquire_payment(
            &lazy_pool(),
            Uuid::new_v4(),
            &json!({"meter_number": "000"}),
            None,
            &biller,
            &fees,
        )
        .await
        .unwrap_err();

        assert!(matches!(err, AppError::BadRequest(msg) if msg.contains("E100")));
    }

    #[test]
    fn request_hash_is_64_hex_chars_and_detects_body_changes() {
        let service_id = Uuid::new_v4();
        let fields = json!({"meter_number": "12345678"});

        let h1 = compute_request_hash(service_id, dec!(350.00), &fields);
        let h2 = compute_request_hash(service_id, dec!(350.00), &fields);
        let h_diff_amount = compute_request_hash(service_id, dec!(351.00), &fields);
        let h_diff_fields = compute_request_hash(
            service_id,
            dec!(350.00),
            &json!({"meter_number": "99999999"}),
        );

        assert_eq!(h1.len(), 64);
        assert_eq!(h1, h2);
        assert_ne!(h1, h_diff_amount);
        assert_ne!(h1, h_diff_fields);
    }

    #[test]
    fn requery_schedule_is_1_5_15_min_then_none_for_reconciliation() {
        use crate::shared::clock::{Clock, FixedClock};
        use chrono::{Duration, TimeZone};

        let t0 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
            .unwrap();
        let clock = FixedClock::at(t0);

        let r1 = next_requery_at(0, clock.now()).unwrap();
        assert_eq!(r1, t0 + Duration::minutes(1));

        clock.advance(Duration::minutes(1));
        let r2 = next_requery_at(1, clock.now()).unwrap();
        assert_eq!(r2, clock.now() + Duration::minutes(5));

        clock.advance(Duration::minutes(5));
        let r3 = next_requery_at(2, clock.now()).unwrap();
        assert_eq!(r3, clock.now() + Duration::minutes(15));

        clock.advance(Duration::minutes(15));
        assert_eq!(next_requery_at(3, clock.now()), None);
    }

    async fn seeded_service_id(db: &PgPool) -> Uuid {
        let biller_id: Uuid = sqlx::query_scalar(
            "INSERT INTO billers (name, code, protocol, adapter_key)
             VALUES ('ElectroCo', 'ELECTROCO', 'REST', 'electroco_v1')
             RETURNING id",
        )
        .fetch_one(db)
        .await
        .expect("insert test biller");

        sqlx::query_scalar(
            "INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount)
             VALUES ($1, 'Electricity Bill', '[\"meter_number\"]'::jsonb, 5.00, 10000.00)
             RETURNING id",
        )
        .bind(biller_id)
        .fetch_one(db)
        .await
        .expect("insert test biller_service")
    }

    fn sample_input(service_id: Uuid, key: &str, amount: Money) -> ExecutePaymentInput {
        ExecutePaymentInput {
            customer_account_id: SYSTEM_ACCOUNT_ID,
            agent_account_id: None,
            biller_service_id: service_id,
            idempotency_key: key.into(),
            bill_amount: amount,
            biller_input_data: json!({"meter_number": "12345678"}),
            verification_level: VerificationLevel::Verified,
            is_blocked: false,
            blocked_until: None,
        }
    }

    #[sqlx::test]
    async fn execute_payment_happy_path_captures_credits_fee_and_publishes_event(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{
            AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet,
        };
        use chrono::TimeZone;

        let service_id = seeded_service_id(&db).await;
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Succeed);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(
            chrono::Utc
                .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
                .unwrap(),
        );

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let payment = execute_payment(&db, sample_input(service_id, "key-1", dec!(100.00)), &deps)
            .await
            .unwrap();

        assert_eq!(payment.status, PaymentStatus::Completed);
        assert_eq!(payment.resolved_by, Some(ResolutionSource::Direct));
        assert_eq!(payment.total_amount, dec!(102.50));
        assert_eq!(*biller.pay_calls.lock().unwrap(), 1);

        let published = events.published.lock().unwrap();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].status, PaymentStatus::Completed);
    }

    #[sqlx::test]
    async fn idempotency_returns_first_result_and_rejects_different_body_with_409(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{
            AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet,
        };
        use chrono::TimeZone;

        let service_id = seeded_service_id(&db).await;
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Succeed);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(
            chrono::Utc
                .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
                .unwrap(),
        );

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let first = execute_payment(
            &db,
            sample_input(service_id, "dup-key", dec!(100.00)),
            &deps,
        )
        .await
        .unwrap();
        let second = execute_payment(
            &db,
            sample_input(service_id, "dup-key", dec!(100.00)),
            &deps,
        )
        .await
        .unwrap();

        assert_eq!(first.id, second.id);
        assert_eq!(*biller.pay_calls.lock().unwrap(), 1);

        let conflict = execute_payment(
            &db,
            sample_input(service_id, "dup-key", dec!(200.00)),
            &deps,
        )
        .await
        .unwrap_err();
        assert!(matches!(conflict, AppError::Conflict(_)));
    }

    #[sqlx::test]
    async fn biller_refusal_transitions_failed_to_refunded_and_releases_hold(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{
            AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet,
        };
        use chrono::TimeZone;

        let service_id = seeded_service_id(&db).await;
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Refuse {
            code: "AQ-102".into(),
        });
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(
            chrono::Utc
                .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
                .unwrap(),
        );

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let payment = execute_payment(
            &db,
            sample_input(service_id, "ref-key", dec!(100.00)),
            &deps,
        )
        .await
        .unwrap();

        assert_eq!(payment.status, PaymentStatus::Refunded);
        assert_eq!(payment.biller_response_code.as_deref(), Some("AQ-102"));
        assert_eq!(wallet.balance_of(SYSTEM_ACCOUNT_ID).available, dec!(500.00));
        assert_eq!(wallet.balance_of(SYSTEM_ACCOUNT_ID).held, dec!(0));
    }

    #[sqlx::test]
    async fn biller_timeout_transitions_to_unknown_keeps_hold_and_schedules_requery(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{
            AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet,
        };
        use chrono::{Duration, TimeZone};

        let service_id = seeded_service_id(&db).await;
        let t0 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
            .unwrap();
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Timeout);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(t0);

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let payment = execute_payment(&db, sample_input(service_id, "to-key", dec!(100.00)), &deps)
            .await
            .unwrap();

        assert_eq!(payment.status, PaymentStatus::Unknown);
        assert_eq!(payment.next_requery_at, Some(t0 + Duration::minutes(1)));
        assert_eq!(wallet.balance_of(SYSTEM_ACCOUNT_ID).held, dec!(102.50));
        assert_eq!(
            events.published.lock().unwrap()[0].status,
            PaymentStatus::Unknown
        );
    }
    #[sqlx::test]
    async fn topupnet_callback_completes_once_and_ignores_duplicate(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{
            AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet,
        };
        use chrono::TimeZone;

        let service_id = seeded_service_id(&db).await;
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(1.00) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Pending);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(
            chrono::Utc
                .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
                .unwrap(),
        );

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let pending = execute_payment(&db, sample_input(service_id, "cb-key", dec!(50.00)), &deps)
            .await
            .unwrap();
        assert_eq!(pending.status, PaymentStatus::SentToBiller);

        let payload = json!({
            "transaction_id": "TN-999",
            "reference": pending.reference,
            "status": "success",
            "error_code": null
        });

        let first = handle_topupnet_callback(&db, &payload, &deps)
            .await
            .unwrap();
        assert!(!first.duplicate);
        assert_eq!(first.payment.status, PaymentStatus::Completed);
        assert_eq!(first.payment.resolved_by, Some(ResolutionSource::Callback));

        let second = handle_topupnet_callback(&db, &payload, &deps)
            .await
            .unwrap();
        assert!(second.duplicate);
        assert_eq!(second.payment.status, PaymentStatus::Completed);
        assert_eq!(events.published.lock().unwrap().len(), 1);
    }

    #[sqlx::test]
    async fn requery_advances_1_5_15_min_then_stops_for_reconciliation(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{
            AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet,
        };
        use chrono::{Duration, TimeZone};

        let service_id = seeded_service_id(&db).await;
        let t0 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
            .unwrap();
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Timeout);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(t0);

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        execute_payment(&db, sample_input(service_id, "rq-key", dec!(100.00)), &deps)
            .await
            .unwrap();

        // +1 min -> retry 1, next at +5 min
        clock.advance(Duration::minutes(1));
        let r1 = requery_due_payments(&db, &deps).await.unwrap();
        assert_eq!(r1.len(), 1);
        assert_eq!(r1[0].retry_count, 1);
        assert_eq!(
            r1[0].next_requery_at,
            Some(clock.now() + Duration::minutes(5))
        );

        // +5 min -> retry 2, next at +15 min
        clock.advance(Duration::minutes(5));
        let r2 = requery_due_payments(&db, &deps).await.unwrap();
        assert_eq!(r2[0].retry_count, 2);
        assert_eq!(
            r2[0].next_requery_at,
            Some(clock.now() + Duration::minutes(15))
        );

        // +15 min -> retry 3, next is None (wait for reconciliation)
        clock.advance(Duration::minutes(15));
        let r3 = requery_due_payments(&db, &deps).await.unwrap();
        assert_eq!(r3[0].retry_count, 3);
        assert_eq!(r3[0].next_requery_at, None);
    }

    #[sqlx::test]
    async fn requery_resolves_unknown_payment_when_biller_confirms(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{
            AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet,
        };
        use chrono::{Duration, TimeZone};

        let service_id = seeded_service_id(&db).await;
        let t0 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
            .unwrap();
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let timeout_biller = FakeBiller::new(FakeBillerBehaviour::Timeout);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(t0);

        let deps_timeout = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &timeout_biller,
            events: &events,
            clock: &clock,
        };

        execute_payment(
            &db,
            sample_input(service_id, "rq-ok", dec!(100.00)),
            &deps_timeout,
        )
        .await
        .unwrap();

        clock.advance(Duration::minutes(1));
        let ok_biller = FakeBiller::new(FakeBillerBehaviour::Succeed);
        let deps_ok = PaymentDeps {
            biller: &ok_biller,
            ..deps_timeout
        };

        let resolved = requery_due_payments(&db, &deps_ok).await.unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].status, PaymentStatus::Completed);
        assert_eq!(resolved[0].resolved_by, Some(ResolutionSource::Requery));
        assert_eq!(resolved[0].next_requery_at, None);
    }

    #[sqlx::test]
    async fn get_payment_by_reference_returns_details_or_404(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{
            AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet,
        };
        use chrono::TimeZone;

        let err = get_payment_by_reference(&db, "PAY-DOES-NOT-EXIST")
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));

        let service_id = seeded_service_id(&db).await;
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Succeed);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(
            chrono::Utc
                .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
                .unwrap(),
        );

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let payment = execute_payment(
            &db,
            sample_input(service_id, "get-key", dec!(100.00)),
            &deps,
        )
        .await
        .unwrap();

        let details = get_payment_by_reference(&db, &payment.reference)
            .await
            .unwrap();
        assert_eq!(details.payment.id, payment.id);
        assert_eq!(details.payment.status, PaymentStatus::Completed);
        assert!(!details.timeline.is_empty());
    }
}
