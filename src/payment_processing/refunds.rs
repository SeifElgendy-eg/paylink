//! FR-27 refunds — OWNER: Track 2 (Person 2). Table: refund_requests.
//!
//! A customer asks for money back on a COMPLETED payment; support approves or
//! rejects. Approval credits the payment's total to the customer's wallet
//! with one `REFUND` ledger entry. The payment itself STAYS COMPLETED (a
//! completed payment never changes state, AGENTS rule 5).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{patch, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use super::PaymentStatus;
use crate::accounts_wallet::auth::AuthUser;
use crate::accounts_wallet::service::DbWallet;
use crate::accounts_wallet::{AccountRole, LedgerEntryType, WalletService};
use crate::app::AppState;
use crate::audit::{self, ActorType, AuditEntry};
use crate::shared::error::{AppError, AppResult};
use crate::shared::events::PaymentEvent;
use crate::shared::money::Money;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, utoipa::ToSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RefundStatus {
    Pending,
    Approved,
    Rejected,
}

/// One `refund_requests` row.
#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct RefundRequest {
    pub id: Uuid,
    pub payment_id: Uuid,
    pub requested_by_account_id: Uuid,
    pub reviewed_by_account_id: Option<Uuid>,
    pub reason: String,
    #[schema(value_type = Option<String>)]
    pub approved_amount: Option<Money>,
    pub decision_reason: Option<String>,
    pub status: RefundStatus,
    pub requested_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct NewRefundRequest {
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct RefundDecision {
    pub approve: bool,
    pub reason: String,
}

const COLUMNS: &str = "id, payment_id, requested_by_account_id, reviewed_by_account_id, reason, \
                       approved_amount, decision_reason, status, requested_at, decided_at";

fn require_reason(reason: &str) -> AppResult<()> {
    if reason.trim().is_empty() {
        return Err(AppError::BadRequest("a reason is required".into()));
    }
    Ok(())
}

/// The customer's own payment, by reference: someone else's is 404 (we
/// don't reveal that it exists). Only COMPLETED payments can be refunded,
/// once each (409 otherwise).
pub async fn request_refund(
    db: &PgPool,
    customer: Uuid,
    reference: &str,
    reason: &str,
) -> AppResult<RefundRequest> {
    require_reason(reason)?;
    let mut tx = db.begin().await?;
    let payment: Option<(Uuid, Uuid, PaymentStatus)> = sqlx::query_as(
        "SELECT id, customer_account_id, status FROM payments WHERE reference = $1 FOR UPDATE",
    )
    .bind(reference)
    .fetch_optional(&mut *tx)
    .await?;
    let (payment_id, status) = match payment {
        Some((id, owner, status)) if owner == customer => (id, status),
        _ => return Err(AppError::NotFound(format!("payment {reference}"))),
    };
    if status != PaymentStatus::Completed {
        return Err(AppError::Conflict(format!(
            "only completed payments can be refunded; this one is {status:?}"
        )));
    }
    let existing: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM refund_requests WHERE payment_id = $1")
            .bind(payment_id)
            .fetch_optional(&mut *tx)
            .await?;
    if existing.is_some() {
        return Err(AppError::Conflict(
            "this payment already has a refund request".into(),
        ));
    }
    let request: RefundRequest = sqlx::query_as(&format!(
        "INSERT INTO refund_requests (payment_id, requested_by_account_id, reason, status)
         VALUES ($1, $2, $3, $4) RETURNING {COLUMNS}"
    ))
    .bind(payment_id)
    .bind(customer)
    .bind(reason)
    .bind(RefundStatus::Pending)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        AuditEntry {
            actor_account_id: Some(customer),
            actor_type: ActorType::User,
            action: "REFUND_REQUESTED".into(),
            entity_type: "REFUND_REQUEST".into(),
            entity_id: request.id,
            reason: reason.to_string(),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(request)
}

#[derive(sqlx::FromRow)]
struct PendingRefund {
    status: RefundStatus,
    payment_id: Uuid,
    reference: String,
    customer_account_id: Uuid,
    bill_amount: Money,
    service_fee: Money,
    total_amount: Money,
}

/// Support decides. Approve: REFUND ledger credit of the payment's total,
/// request APPROVED and an audit row, all in one transaction; the returned
/// event is for the caller to publish AFTER this commits. Reject: no money
/// moves, request REJECTED, audit row, no event (see the note in the
/// handler). A request already decided is 409.
pub async fn decide_refund(
    db: &PgPool,
    wallet: &dyn WalletService,
    reviewer: Uuid,
    request_id: Uuid,
    decision: &RefundDecision,
) -> AppResult<(RefundRequest, Option<PaymentEvent>)> {
    require_reason(&decision.reason)?;
    let mut tx = db.begin().await?;
    let pending: Option<PendingRefund> = sqlx::query_as(
        "SELECT r.status, p.id AS payment_id, p.reference, p.customer_account_id,
                p.bill_amount, p.service_fee, p.total_amount
         FROM refund_requests r JOIN payments p ON p.id = r.payment_id
         WHERE r.id = $1
         FOR UPDATE OF r",
    )
    .bind(request_id)
    .fetch_optional(&mut *tx)
    .await?;
    let pending =
        pending.ok_or_else(|| AppError::NotFound(format!("refund request {request_id}")))?;
    if pending.status != RefundStatus::Pending {
        return Err(AppError::Conflict(format!(
            "refund request already {:?}",
            pending.status
        )));
    }

    let (status, approved_amount, action) = if decision.approve {
        wallet
            .credit(
                &mut tx,
                pending.customer_account_id,
                pending.total_amount,
                LedgerEntryType::Refund,
                &pending.reference,
                Some(pending.payment_id),
                Some(request_id),
            )
            .await?;
        (
            RefundStatus::Approved,
            Some(pending.total_amount),
            "REFUND_APPROVED",
        )
    } else {
        (RefundStatus::Rejected, None, "REFUND_REJECTED")
    };

    let request: RefundRequest = sqlx::query_as(&format!(
        "UPDATE refund_requests
         SET status = $2, approved_amount = $3, reviewed_by_account_id = $4,
             decision_reason = $5, decided_at = now()
         WHERE id = $1 RETURNING {COLUMNS}"
    ))
    .bind(request_id)
    .bind(status)
    .bind(approved_amount)
    .bind(reviewer)
    .bind(&decision.reason)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        AuditEntry {
            actor_account_id: Some(reviewer),
            actor_type: ActorType::User,
            action: action.into(),
            entity_type: "REFUND_REQUEST".into(),
            entity_id: request_id,
            reason: decision.reason.clone(),
        },
    )
    .await?;
    tx.commit().await?;

    let event = approved_amount.map(|amount| PaymentEvent {
        payment_id: pending.payment_id,
        reference: pending.reference,
        customer_account_id: pending.customer_account_id,
        // Notification only: the payment row stays COMPLETED. REFUNDED is the
        // status whose SMS says "<total> EGP is back in your wallet".
        status: PaymentStatus::Refunded,
        reason: Some(decision.reason.clone()),
        bill_amount: pending.bill_amount,
        service_fee: pending.service_fee,
        total_amount: amount,
        occurred_at: request.decided_at.unwrap_or_else(Utc::now),
    });
    Ok((request, event))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/payments/{reference}/refund-requests",
            post(post_refund_request),
        )
        .route("/support/refund-requests/{id}", patch(patch_refund_request))
}

/// FR-27: a customer asks for a refund of their own completed payment.
#[utoipa::path(
    post,
    path = "/payments/{reference}/refund-requests",
    tag = "refunds",
    params(("reference" = String, Path, description = "Payment reference")),
    request_body = NewRefundRequest,
    responses(
        (status = 201, description = "Refund request created (PENDING)", body = RefundRequest),
        (status = 400, description = "Reason missing"),
        (status = 401, description = "Not logged in"),
        (status = 404, description = "No such payment for this customer"),
        (status = 409, description = "Payment not completed, or already has a request"),
    )
)]
pub async fn post_refund_request(
    State(state): State<AppState>,
    user: AuthUser,
    Path(reference): Path<String>,
    Json(input): Json<NewRefundRequest>,
) -> AppResult<(StatusCode, Json<RefundRequest>)> {
    let request = request_refund(&state.db, user.account_id, &reference, &input.reason).await?;
    Ok((StatusCode::CREATED, Json(request)))
}

/// FR-27: support approves (wallet credit, payment stays COMPLETED) or rejects.
#[utoipa::path(
    patch,
    path = "/support/refund-requests/{id}",
    tag = "support",
    params(("id" = Uuid, Path, description = "Refund request id")),
    request_body = RefundDecision,
    responses(
        (status = 200, description = "Decision saved", body = RefundRequest),
        (status = 400, description = "Reason missing"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Support or admin only"),
        (status = 404, description = "No such refund request"),
        (status = 409, description = "Already decided"),
    )
)]
pub async fn patch_refund_request(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(decision): Json<RefundDecision>,
) -> AppResult<Json<RefundRequest>> {
    user.require_role(&[AccountRole::Support, AccountRole::Admin])?;
    let (request, event) =
        decide_refund(&state.db, &DbWallet, user.account_id, id, &decision).await?;
    // After commit (AGENTS rule 9). shortcut: a rejection has no event —
    // PaymentEvent only carries a payment status, and the payment stays
    // COMPLETED, so the rejection reason can't reach the SMS yet (Track 4).
    if let Some(event) = event {
        state.events.publish(event).await;
    }
    Ok(Json(request))
}
