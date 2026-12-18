//! HTTP endpoints for this module. Only this track edits this file.

use axum::extract::{Path, State};
use axum::routing::put;
use axum::{Json, Router};
use uuid::Uuid;

use super::{FeeRule, set_fee_rule};
use crate::accounts_wallet::AccountRole;
use crate::accounts_wallet::auth::AuthUser;
use crate::app::AppState;
use crate::shared::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/admin/fee-rules/{service_id}", put(put_fee_rule))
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
