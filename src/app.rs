//! Wires every module's router into one Axum app.
//!
//! Each track only edits its OWN `routes.rs`. This file already merges all of
//! them, so nobody needs to touch it to add an endpoint (fewer merge conflicts).

use axum::{Json, Router, routing::get};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;

use crate::shared::config::Config;
use crate::shared::events::{EventPublisher, InMemoryPublisher};

/// Shared state handed to every handler.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    /// Where payment events go (RabbitMQ in production; hard case #5).
    pub events: Arc<dyn EventPublisher>,
}

impl AppState {
    /// The pool connects lazily, so the app (and `/health`) starts even
    /// before Postgres is reachable.
    pub fn new(config: &Config, events: Arc<dyn EventPublisher>) -> Result<Self, sqlx::Error> {
        let db = PgPoolOptions::new()
            .max_connections(config.db_max_connections)
            .connect_lazy(&config.database_url)?;
        Ok(Self { db, events })
    }

    /// State for tests that use a pool from `#[sqlx::test]`. Events go to an
    /// `InMemoryPublisher`; to assert on them, build
    /// `AppState { db, events: Arc::new(publisher.clone()) }` instead.
    pub fn from_pool(db: PgPool) -> Self {
        Self {
            db,
            events: Arc::new(InMemoryPublisher::default()),
        }
    }
}

/// The OpenAPI document. Add each new `#[utoipa::path]` handler here.
#[derive(utoipa::OpenApi)]
#[openapi(paths(
    health,
    crate::biller_catalog::routes::get_billers,
    crate::notifications::routes::list,
    crate::reconciliation::routes::run,
    crate::reconciliation::routes::reports,
    crate::reconciliation::routes::resolve,
))]
pub struct ApiDoc;

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api-docs/openapi.json", get(openapi))
        .merge(crate::accounts_wallet::routes::router())
        .merge(crate::biller_catalog::routes::router())
        .merge(crate::fees_commissions::routes::router())
        .merge(crate::fraud_checks::routes::router())
        .merge(crate::payment_processing::routes::router())
        .merge(crate::biller_integration::routes::router())
        .merge(crate::notifications::routes::router())
        .merge(crate::reconciliation::routes::router())
        .with_state(state)
}

#[utoipa::path(get, path = "/health", responses((status = 200, description = "The app is up")))]
async fn health() -> Json<Value> {
    Json(json!({ "status": "Healthy" }))
}

async fn openapi() -> Json<utoipa::openapi::OpenApi> {
    Json(<ApiDoc as utoipa::OpenApi>::openapi())
}
