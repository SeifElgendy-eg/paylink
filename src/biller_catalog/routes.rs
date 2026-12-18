//! HTTP endpoints for this module. Only this track edits this file.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

use super::{BillerListing, list_billers};
use crate::app::AppState;
use crate::shared::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/billers", get(get_billers))
}

/// FR-7: active billers and the services a customer can pay.
#[utoipa::path(
    get,
    path = "/billers",
    tag = "biller_catalog",
    responses((status = 200, description = "Active billers and services", body = [BillerListing]))
)]
pub async fn get_billers(State(state): State<AppState>) -> AppResult<Json<Vec<BillerListing>>> {
    Ok(Json(list_billers(&state.db).await?))
}
