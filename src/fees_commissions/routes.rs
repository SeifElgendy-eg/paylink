//! HTTP endpoints for this module. Only this track edits this file.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::NaiveDate;
use serde::Deserialize;
use uuid::Uuid;

use super::daily_totals::{DailyTotals, daily_totals};
use super::{FeeRule, NewPromotion, Promotion, create_promotion, set_fee_rule};
use crate::accounts_wallet::AccountRole;
use crate::accounts_wallet::auth::AuthUser;
use crate::app::AppState;
use crate::shared::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/fee-rules/{service_id}", put(put_fee_rule))
        .route("/admin/promotions", post(add_promotion))
        .route("/admin/reports/daily-totals", get(get_daily_totals))
}

/// FR-24: an admin sets a service's fee; the next payment uses it (no restart).
#[utoipa::path(
    put,
    path = "/admin/fee-rules/{service_id}",
    tag = "admin",
    params(("service_id" = Uuid, Path, description = "Biller service the fee applies to")),
    request_body = FeeRule,
    responses(
        (status = 200, description = "Fee rule saved", body = FeeRule),
        (status = 400, description = "A value the fee type needs is missing or invalid"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Admins only"),
        (status = 404, description = "Service not found"),
    )
)]
pub async fn put_fee_rule(
    State(state): State<AppState>,
    user: AuthUser,
    Path(service_id): Path<Uuid>,
    Json(rule): Json<FeeRule>,
) -> AppResult<Json<FeeRule>> {
    user.require_role(&[AccountRole::Admin])?;
    Ok(Json(
        set_fee_rule(&state.db, user.account_id, service_id, rule).await?,
    ))
}

/// FR-16: an admin waives a biller's fee between two dates.
#[utoipa::path(
    post,
    path = "/admin/promotions",
    tag = "admin",
    request_body = NewPromotion,
    responses(
        (status = 201, description = "Promotion added", body = Promotion),
        (status = 400, description = "End date is not after the start date"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Admins only"),
        (status = 404, description = "Biller not found"),
    )
)]
pub async fn add_promotion(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<NewPromotion>,
) -> AppResult<(StatusCode, Json<Promotion>)> {
    user.require_role(&[AccountRole::Admin])?;
    let promotion = create_promotion(&state.db, user.account_id, input).await?;
    Ok((StatusCode::CREATED, Json(promotion)))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct DailyTotalsQuery {
    /// Cairo calendar day, `YYYY-MM-DD`.
    pub date: NaiveDate,
}

/// FR-28: per-biller payments, failures, fees and commissions for one Cairo day.
#[utoipa::path(
    get,
    path = "/admin/reports/daily-totals",
    tag = "admin",
    params(DailyTotalsQuery),
    responses(
        (status = 200, description = "Totals per biller", body = DailyTotals),
        (status = 400, description = "Missing or invalid date"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Admins only"),
    )
)]
pub async fn get_daily_totals(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<DailyTotalsQuery>,
) -> AppResult<Json<DailyTotals>> {
    user.require_role(&[AccountRole::Admin])?;
    Ok(Json(daily_totals(&state.db, query.date).await?))
}
