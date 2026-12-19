//! Wires every module's router into one Axum app.
//!
//! Each track only edits its OWN `routes.rs`. This file already merges all of
//! them, so nobody needs to touch it to add an endpoint (fewer merge conflicts).

use axum::response::Html;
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
    /// HS256 secret for login tokens (`JWT_SECRET`).
    pub jwt_secret: Arc<str>,
}

impl AppState {
    /// The pool connects lazily, so the app (and `/health`) starts even
    /// before Postgres is reachable.
    pub fn new(config: &Config, events: Arc<dyn EventPublisher>) -> Result<Self, sqlx::Error> {
        let db = PgPoolOptions::new()
            .max_connections(config.db_max_connections)
            .connect_lazy(&config.database_url)?;
        let jwt_secret = match std::env::var("JWT_SECRET") {
            Ok(secret) => secret,
            Err(_) => {
                tracing::warn!("JWT_SECRET not set; using the development secret");
                crate::accounts_wallet::auth::TEST_JWT_SECRET.to_string()
            }
        };
        Ok(Self {
            db,
            events,
            jwt_secret: jwt_secret.into(),
        })
    }

    /// State for tests that use a pool from `#[sqlx::test]`. Events go to an
    /// `InMemoryPublisher`; to assert on them, build
    /// `AppState { db, events: Arc::new(publisher.clone()), jwt_secret }` instead.
    pub fn from_pool(db: PgPool) -> Self {
        Self {
            db,
            events: Arc::new(InMemoryPublisher::default()),
            jwt_secret: crate::accounts_wallet::auth::TEST_JWT_SECRET.into(),
        }
    }
}

/// The OpenAPI document. Add each new `#[utoipa::path]` handler here.
#[derive(utoipa::OpenApi)]
#[openapi(paths(
    health,
    crate::accounts_wallet::routes::register,
    crate::accounts_wallet::routes::login,
    crate::accounts_wallet::routes::verify,
    crate::accounts_wallet::routes::block,
    crate::accounts_wallet::routes::wallet_me,
    crate::accounts_wallet::routes::top_up,
    crate::biller_catalog::routes::get_billers,
    crate::biller_catalog::routes::add_biller,
    crate::biller_catalog::routes::edit_biller,
    crate::biller_catalog::routes::add_service,
    crate::biller_catalog::routes::edit_service,
    crate::fees_commissions::routes::put_fee_rule,
    crate::fees_commissions::routes::add_promotion,
    crate::fees_commissions::routes::get_daily_totals,
    crate::payment_processing::refunds::post_refund_request,
    crate::payment_processing::refunds::patch_refund_request,
    crate::fraud_checks::routes::put_fraud_rule,
    crate::payment_processing::routes::inquiry,
    crate::payment_processing::routes::pay,
    crate::payment_processing::routes::get_payment,
    crate::payment_processing::routes::topupnet_callback,
    crate::notifications::routes::list,
    crate::reconciliation::routes::run,
    crate::reconciliation::routes::reports,
    crate::reconciliation::routes::resolve,
))]
pub struct ApiDoc;

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(demo_page))
        .route("/health", get(health))
        .route("/api-docs/openapi.json", get(openapi))
        .merge(crate::accounts_wallet::routes::router())
        .merge(crate::biller_catalog::routes::router())
        .merge(crate::fees_commissions::routes::router())
        .merge(crate::fraud_checks::routes::router())
        .merge(crate::payment_processing::routes::router())
        .merge(crate::payment_processing::refunds::router())
        .merge(crate::biller_integration::routes::router())
        .merge(crate::notifications::routes::router())
        .merge(crate::reconciliation::routes::router())
        .with_state(state)
}

#[utoipa::path(get, path = "/health", responses((status = 200, description = "The app is up")))]
async fn health() -> Json<Value> {
    Json(json!({ "status": "Healthy" }))
}

/// Track 1's demo page: plain HTML that calls the API from the browser.
async fn demo_page() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn openapi() -> Json<utoipa::openapi::OpenApi> {
    Json(<ApiDoc as utoipa::OpenApi>::openapi())
}
