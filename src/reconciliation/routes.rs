//! HTTP endpoints for this module. Only this track edits this file.
//! Add routes with `.route("/path", get(handler))` on the Router below.

use axum::extract::{Path, State};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use uuid::Uuid;

use super::{Discrepancy, Report, RunRequest};
use crate::accounts_wallet::AccountRole;
use crate::accounts_wallet::auth::AuthUser;
use crate::app::AppState;
use crate::shared::clock::SystemClock;
use crate::shared::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/reconciliation/run", post(run))
        .route("/reconciliation/reports", get(reports))
        .route("/reconciliation/discrepancies/{id}/resolve", patch(resolve))
}

/// Only support staff and admins reconcile (FR-26).
fn support_actor(user: &AuthUser) -> AppResult<Uuid> {
    user.require_role(&[AccountRole::Support, AccountRole::Admin])?;
    Ok(user.account_id)
}

/// Reconcile one biller's settlement file for one day (FR-26).
#[utoipa::path(
    post,
    path = "/reconciliation/run",
    request_body = RunRequest,
    responses(
        (status = 200, description = "Report with every discrepancy", body = Report),
        (status = 400, description = "Bad settlement file"),
        (status = 404, description = "Unknown biller code"),
    ),
    tag = "reconciliation"
)]
pub(crate) async fn run(
    State(state): State<AppState>,
    user: AuthUser,
    Json(request): Json<RunRequest>,
) -> AppResult<Json<Report>> {
    let actor = support_actor(&user)?;
    Ok(Json(
        super::run_by(&state.db, &SystemClock, actor, request).await?,
    ))
}

/// Latest reconciliation reports, newest first.
#[utoipa::path(
    get,
    path = "/reconciliation/reports",
    responses((status = 200, body = [Report])),
    tag = "reconciliation"
)]
pub(crate) async fn reports(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Report>>> {
    support_actor(&user)?;
    Ok(Json(super::list_reports(&state.db).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub(crate) struct ResolveRequest {
    reason: String,
}

/// Support marks a discrepancy as handled (audited).
#[utoipa::path(
    patch,
    path = "/reconciliation/discrepancies/{id}/resolve",
    params(("id" = Uuid, Path, description = "Discrepancy id")),
    request_body = ResolveRequest,
    responses(
        (status = 200, body = Discrepancy),
        (status = 404, description = "No such discrepancy"),
        (status = 409, description = "Already resolved"),
    ),
    tag = "reconciliation"
)]
pub(crate) async fn resolve(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    user: AuthUser,
    Json(body): Json<ResolveRequest>,
) -> AppResult<Json<Discrepancy>> {
    let actor = support_actor(&user)?;
    Ok(Json(
        super::resolve(&state.db, &SystemClock, id, actor, &body.reason).await?,
    ))
}
