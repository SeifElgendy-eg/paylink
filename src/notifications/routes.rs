//! HTTP endpoints for this module. Only this track edits this file.
//! Add routes with `.route("/path", get(handler))` on the Router below.

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use uuid::Uuid;

use super::{Notification, list_for_account};
use crate::app::AppState;
use crate::shared::error::{AppError, AppResult};

pub fn router() -> Router<AppState> {
    Router::new().route("/notifications", get(list))
}

/// shortcut: identifies the customer by the `X-Account-Id` header because login
/// (Track 1) isn't merged yet. ANYONE can read anyone's notifications this way:
/// swap for Track 1's logged-in-customer extractor before the final release.
fn current_customer(headers: &HeaderMap) -> AppResult<Uuid> {
    headers
        .get("x-account-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .ok_or(AppError::Unauthorized)
}

/// The logged-in customer's SMS / push notifications (FR-22, FR-23).
#[utoipa::path(
    get,
    path = "/notifications",
    params(("X-Account-Id" = Uuid, Header, description = "Temporary: customer id until login lands")),
    responses(
        (status = 200, description = "Newest first", body = [Notification]),
        (status = 401, description = "No logged-in customer"),
    ),
    tag = "notifications"
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<Vec<Notification>>> {
    let customer = current_customer(&headers)?;
    Ok(Json(list_for_account(&state.db, customer).await?))
}
