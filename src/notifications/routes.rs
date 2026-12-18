//! HTTP endpoints for this module. Only this track edits this file.
//! Add routes with `.route("/path", get(handler))` on the Router below.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

use super::{Notification, list_for_account};
use crate::accounts_wallet::auth::AuthUser;
use crate::app::AppState;
use crate::shared::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/notifications", get(list))
}

/// The logged-in customer's SMS / push notifications (FR-22, FR-23).
#[utoipa::path(
    get,
    path = "/notifications",
    responses(
        (status = 200, description = "Newest first", body = [Notification]),
        (status = 401, description = "No logged-in customer"),
    ),
    tag = "notifications"
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Notification>>> {
    Ok(Json(list_for_account(&state.db, user.account_id).await?))
}
