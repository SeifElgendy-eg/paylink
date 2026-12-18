//! HTTP endpoints for this module. Only this track edits this file.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use uuid::Uuid;

use super::{
    Biller, BillerListing, BillerService, BillerUpdate, NewBiller, NewService, ServiceUpdate,
    create_biller, create_service, list_billers, update_biller, update_service,
};
use crate::accounts_wallet::AccountRole;
use crate::accounts_wallet::auth::AuthUser;
use crate::app::AppState;
use crate::shared::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/billers", get(get_billers))
        .route("/admin/billers", post(add_biller))
        .route("/admin/billers/{id}", patch(edit_biller))
        .route("/admin/services", post(add_service))
        .route("/admin/services/{id}", patch(edit_service))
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

/// FR-6: an admin adds a biller.
#[utoipa::path(
    post,
    path = "/admin/billers",
    tag = "admin",
    request_body = NewBiller,
    responses(
        (status = 201, description = "Biller added", body = Biller),
        (status = 400, description = "A field is empty"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Admins only"),
        (status = 409, description = "Code already used"),
    )
)]
pub async fn add_biller(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<NewBiller>,
) -> AppResult<(StatusCode, Json<Biller>)> {
    user.require_role(&[AccountRole::Admin])?;
    let biller = create_biller(&state.db, user.account_id, input).await?;
    Ok((StatusCode::CREATED, Json(biller)))
}

/// FR-6: an admin edits or disables a biller.
#[utoipa::path(
    patch,
    path = "/admin/billers/{id}",
    tag = "admin",
    params(("id" = Uuid, Path, description = "Biller to edit")),
    request_body = BillerUpdate,
    responses(
        (status = 200, description = "Biller updated", body = Biller),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Admins only"),
        (status = 404, description = "Biller not found"),
    )
)]
pub async fn edit_biller(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(changes): Json<BillerUpdate>,
) -> AppResult<Json<Biller>> {
    user.require_role(&[AccountRole::Admin])?;
    Ok(Json(
        update_biller(&state.db, user.account_id, id, changes).await?,
    ))
}

/// FR-6: an admin adds a service to a biller.
#[utoipa::path(
    post,
    path = "/admin/services",
    tag = "admin",
    request_body = NewService,
    responses(
        (status = 201, description = "Service added", body = BillerService),
        (status = 400, description = "Bad amounts or required_fields"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Admins only"),
        (status = 404, description = "Biller not found"),
    )
)]
pub async fn add_service(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<NewService>,
) -> AppResult<(StatusCode, Json<BillerService>)> {
    user.require_role(&[AccountRole::Admin])?;
    let service = create_service(&state.db, user.account_id, input).await?;
    Ok((StatusCode::CREATED, Json(service)))
}

/// FR-6: an admin edits or disables a service.
#[utoipa::path(
    patch,
    path = "/admin/services/{id}",
    tag = "admin",
    params(("id" = Uuid, Path, description = "Service to edit")),
    request_body = ServiceUpdate,
    responses(
        (status = 200, description = "Service updated", body = BillerService),
        (status = 400, description = "min_amount above max_amount"),
        (status = 401, description = "Not logged in"),
        (status = 403, description = "Admins only"),
        (status = 404, description = "Service not found"),
    )
)]
pub async fn edit_service(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(changes): Json<ServiceUpdate>,
) -> AppResult<Json<BillerService>> {
    user.require_role(&[AccountRole::Admin])?;
    Ok(Json(
        update_service(&state.db, user.account_id, id, changes).await?,
    ))
}
