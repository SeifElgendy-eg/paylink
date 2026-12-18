//! HTTP endpoints for this module. Only this track edits this file.

use axum::extract::{Path, State};
use axum::routing::put;
use axum::{Json, Router};

use super::{FraudRuleConfig, FraudRuleType, FraudRuleUpdate, update_fraud_rule};
use crate::accounts_wallet::AccountRole;
use crate::accounts_wallet::auth::AuthUser;
use crate::app::AppState;
use crate::shared::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/admin/fraud-rules/{rule_type}", put(put_fraud_rule))
}

/// FR-24: an admin changes a fraud limit or switches a rule on/off; the next
/// payment uses it (no restart).
#[utoipa::path(
    put,
    path = "/admin/fraud-rules/{rule_type}",
    tag = "admin",
    params(("rule_type" = FraudRuleType, Path, description = "e.g. DAILY_LIMIT")),
    request_body = FraudRuleUpdate,
    responses(
        (status = 200, description = "Rule saved", body = FraudRuleConfig),
        (status = 400, description = "Missing or invalid limit"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Admins only"),
    )
)]
pub async fn put_fraud_rule(
    State(state): State<AppState>,
    user: AuthUser,
    Path(rule_type): Path<FraudRuleType>,
    Json(changes): Json<FraudRuleUpdate>,
) -> AppResult<Json<FraudRuleConfig>> {
    user.require_role(&[AccountRole::Admin])?;
    Ok(Json(
        update_fraud_rule(&state.db, user.account_id, rule_type, changes).await?,
    ))
}
