//! HTTP endpoints for Payment Processing — OWNER: Track 3.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::accounts_wallet::auth::AuthUser;
use crate::accounts_wallet::idempotency::IdempotencyKey;
use crate::accounts_wallet::service::DbWallet;
use crate::accounts_wallet::{AccountRole, VerificationLevel};
use crate::app::AppState;
use crate::biller_catalog::find_service;
use crate::biller_integration::{BillerAdapter, BillerFactory};
use crate::fees_commissions::DbFeeService;
use crate::fraud_checks::FraudRuleChain;
use crate::payment_processing::PaymentStatus;
use crate::payment_processing::service::{
    self, CallbackOutcome, ExecutePaymentInput, InquiryResponse, PaymentDeps, PaymentDetails,
    PaymentRecord,
};
use crate::shared::clock::SystemClock;
use crate::shared::error::{AppError, AppResult};
use crate::shared::money::Money;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/payments/inquiry", post(inquiry))
        .route("/payments", post(pay))
        .route("/payments/{reference}", get(get_payment))
        .route("/callbacks/topupnet", post(topupnet_callback))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct InquiryRequest {
    pub biller_service_id: Uuid,
    #[schema(value_type = Object)]
    pub fields: Value,
    /// Only for services where the customer chooses the amount (mobile top-up).
    #[schema(value_type = Option<String>)]
    pub amount: Option<Money>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct PayRequest {
    pub biller_service_id: Uuid,
    #[schema(value_type = String)]
    pub bill_amount: Money,
    #[schema(value_type = Object)]
    pub fields: Value,
    /// An agent paying at the counter names the customer; customers leave it out.
    pub customer_account_id: Option<Uuid>,
}

/// Active service + the adapter its biller uses (NFR-4: chosen by `adapter_key`).
async fn service_and_adapter(
    state: &AppState,
    service_id: Uuid,
) -> AppResult<Arc<dyn BillerAdapter>> {
    let service = find_service(&state.db, service_id)
        .await?
        .filter(|s| s.is_active)
        .ok_or_else(|| AppError::NotFound("biller service".into()))?;
    BillerFactory::for_key(&service.adapter_key)
        .ok_or_else(|| AppError::Internal(format!("no adapter for {}", service.adapter_key)))
}

fn require_payer(user: &AuthUser) -> AppResult<()> {
    user.require_role(&[AccountRole::Customer, AccountRole::Agent])
}

/// FR-8: amount due (from the biller), service fee and total.
#[utoipa::path(
    post,
    path = "/payments/inquiry",
    tag = "payments",
    request_body = InquiryRequest,
    responses(
        (status = 200, description = "Amount due, service fee and total", body = InquiryResponse),
        (status = 400, description = "Bad fields or amount outside the service limits"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Customers and agents only"),
        (status = 404, description = "Service not found or disabled"),
    )
)]
pub async fn inquiry(
    State(state): State<AppState>,
    user: AuthUser,
    Json(request): Json<InquiryRequest>,
) -> AppResult<Json<InquiryResponse>> {
    require_payer(&user)?;
    let biller = service_and_adapter(&state, request.biller_service_id).await?;
    let fees = DbFeeService::new(Arc::new(SystemClock));
    let quote = service::inquire_payment(
        &state.db,
        request.biller_service_id,
        &request.fields,
        request.amount,
        biller.as_ref(),
        &fees,
    )
    .await?;
    Ok(Json(quote))
}

/// FR-9..12: hold → biller → capture, once per `Idempotency-Key`.
/// A payment refused by a fraud rule answers 422 with the reason (FR-18).
#[utoipa::path(
    post,
    path = "/payments",
    tag = "payments",
    request_body = PayRequest,
    params(("Idempotency-Key" = String, Header, description = "Same key + same body returns the first result")),
    responses(
        (status = 201, description = "Payment created; the body is the payment record"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Customers and agents only"),
        (status = 409, description = "Idempotency-Key reused with a different body"),
        (status = 422, description = "Refused by a fraud rule or not enough funds"),
    )
)]
pub async fn pay(
    State(state): State<AppState>,
    user: AuthUser,
    IdempotencyKey(idempotency_key): IdempotencyKey,
    Json(request): Json<PayRequest>,
) -> AppResult<(StatusCode, Json<PaymentRecord>)> {
    require_payer(&user)?;
    let (customer, agent) = match (user.role, request.customer_account_id) {
        (AccountRole::Agent, Some(customer)) => (customer, Some(user.account_id)),
        (AccountRole::Agent, None) => {
            return Err(AppError::BadRequest(
                "an agent must name the customer_account_id".into(),
            ));
        }
        _ => (user.account_id, None),
    };
    let (verification_level, is_blocked, blocked_until): (
        VerificationLevel,
        bool,
        Option<DateTime<Utc>>,
    ) = sqlx::query_as(
        "SELECT verification_level, is_blocked, blocked_until FROM accounts
         WHERE id = $1 AND role = 'CUSTOMER'",
    )
    .bind(customer)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("customer".into()))?;

    let biller = service_and_adapter(&state, request.biller_service_id).await?;
    let clock = Arc::new(SystemClock);
    let fees = DbFeeService::new(clock.clone());
    // Read now, so an admin's limit change applies to this payment (FR-24).
    let fraud = FraudRuleChain::load(&state.db).await?;
    let deps = PaymentDeps {
        wallet: &DbWallet,
        fees: &fees,
        fraud: &fraud,
        biller: biller.as_ref(),
        events: state.events.as_ref(),
        clock: clock.as_ref(),
    };
    let record = service::execute_payment(
        &state.db,
        ExecutePaymentInput {
            customer_account_id: customer,
            agent_account_id: agent,
            biller_service_id: request.biller_service_id,
            idempotency_key,
            bill_amount: request.bill_amount,
            biller_input_data: request.fields,
            verification_level,
            is_blocked,
            blocked_until,
        },
        &deps,
    )
    .await?;
    if record.status == PaymentStatus::Rejected {
        return Err(AppError::Rejected(
            record
                .failure_reason
                .unwrap_or_else(|| "payment rejected".into()),
        ));
    }
    Ok((StatusCode::CREATED, Json(record)))
}

/// FR-14: TopUpNet posts its async result here. A second callback for a
/// payment that is already settled is ignored (`"duplicate": true`, hard case #6).
#[utoipa::path(
    post,
    path = "/callbacks/topupnet",
    request_body(
        content = Object,
        description = r#"{"transaction_id", "reference", "status": "success" | "failed", "error_code"}"#
    ),
    responses(
        (status = 200, description = "Payment settled, or duplicate callback ignored"),
        (status = 400, description = "Callback body TopUpNet would never send"),
        (status = 404, description = "No payment with that reference"),
    ),
    tag = "payments"
)]
pub async fn topupnet_callback(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> AppResult<Json<CallbackOutcome>> {
    let biller = BillerFactory::for_key("topupnet")
        .ok_or_else(|| AppError::Internal("no adapter for topupnet".into()))?;
    let clock = Arc::new(SystemClock);
    let fees = DbFeeService::new(clock.clone());
    let fraud = FraudRuleChain::load(&state.db).await?;
    let deps = PaymentDeps {
        wallet: &DbWallet,
        fees: &fees,
        fraud: &fraud,
        biller: biller.as_ref(),
        events: state.events.as_ref(),
        clock: clock.as_ref(),
    };
    let outcome = service::handle_topupnet_callback(&state.db, &payload, &deps).await?;
    Ok(Json(outcome))
}

/// FR-20: GET /payments/{reference}
#[utoipa::path(
    get,
    path = "/payments/{reference}",
    tag = "payments",
    params(("reference" = String, Path, description = "Payment reference, e.g. PAY-...")),
    responses(
        (status = 200, description = "Payment, its timeline and ledger entries"),
        (status = 404, description = "Unknown reference"),
    )
)]
pub async fn get_payment(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> AppResult<Json<PaymentDetails>> {
    let details = service::get_payment_by_reference(&state.db, &reference).await?;
    Ok(Json(details))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use sqlx::PgPool;
    use tower::ServiceExt;

    use crate::app::{AppState, build_router};

    #[sqlx::test]
    async fn get_unknown_payment_reference_returns_404(db: PgPool) {
        let app = build_router(AppState::from_pool(db));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/payments/PAY-UNKNOWN-9999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
