//! Wires every module's router into one Axum app.
//!
//! Each track only edits its OWN `routes.rs`. This file already merges all of
//! them, so nobody needs to touch it to add an endpoint (fewer merge conflicts).

use axum::{Json, Router, routing::get};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::shared::config::Config;

/// Shared state handed to every handler.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
}

impl AppState {
    /// The pool connects lazily, so the app (and `/health`) starts even
    /// before Postgres is reachable.
    pub fn new(config: &Config) -> Result<Self, sqlx::Error> {
        let db = PgPoolOptions::new()
            .max_connections(config.db_max_connections)
            .connect_lazy(&config.database_url)?;
        Ok(Self { db })
    }

    /// State for tests that use a pool from `#[sqlx::test]`.
    pub fn from_pool(db: PgPool) -> Self {
        Self { db }
    }
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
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

async fn health() -> Json<Value> {
    Json(json!({ "status": "Healthy" }))
}
