//! HTTP endpoints for this module. Only this track edits this file.
//! Add routes with `.route("/path", get(handler))` on the Router below.

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use uuid::Uuid;

use super::{Discrepancy, Report, RunRequest};
use crate::accounts_wallet::AccountRole;
use crate::app::AppState;
use crate::shared::clock::SystemClock;
use crate::shared::error::{AppError, AppResult};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/reconciliation/run", post(run))
        .route("/reconciliation/reports", get(reports))
        .route("/reconciliation/discrepancies/{id}/resolve", patch(resolve))
}

/// shortcut: the caller is named by the `X-Account-Id` header because login
/// (Track 1) isn't merged yet; the role is checked in the database, but the
/// header itself can be forged. Swap for Track 1's extractor before `final`.
async fn support_actor(state: &AppState, headers: &HeaderMap) -> AppResult<Uuid> {
    let id: Uuid = headers
        .get("x-account-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .ok_or(AppError::Unauthorized)?;
    let role: Option<AccountRole> = sqlx::query_scalar("SELECT role FROM accounts WHERE id = $1")
        .bind(id)
        .fetch_optional(&state.db)
        .await?;
    match role {
        Some(AccountRole::Support | AccountRole::Admin) => Ok(id),
        Some(_) => Err(AppError::Forbidden),
        None => Err(AppError::Unauthorized),
    }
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
    headers: HeaderMap,
    Json(request): Json<RunRequest>,
) -> AppResult<Json<Report>> {
    support_actor(&state, &headers).await?;
    Ok(Json(super::run(&state.db, &SystemClock, request).await?))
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
    headers: HeaderMap,
) -> AppResult<Json<Vec<Report>>> {
    support_actor(&state, &headers).await?;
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
    headers: HeaderMap,
    Json(body): Json<ResolveRequest>,
) -> AppResult<Json<Discrepancy>> {
    let actor = support_actor(&state, &headers).await?;
    Ok(Json(
        super::resolve(&state.db, &SystemClock, id, actor, &body.reason).await?,
    ))
}
