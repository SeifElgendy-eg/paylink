//! Idempotency-Key extractor + request body hash (used by Track 3's payments).
mod common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::routing::get;
use paylink::accounts_wallet::idempotency::{IdempotencyKey, request_hash};
use paylink::app::AppState;
use serde_json::json;
use sqlx::PgPool;
use tower::ServiceExt;

async fn keyed(_key: IdempotencyKey) -> &'static str {
    "ok"
}

fn router(pool: PgPool) -> Router {
    Router::new()
        .route("/keyed", get(keyed))
        .with_state(AppState::from_pool(pool))
}

#[sqlx::test]
async fn missing_key_is_bad_request(pool: PgPool) {
    let app = router(pool);
    let response = app
        .oneshot(Request::get("/keyed").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[sqlx::test]
async fn empty_key_is_bad_request(pool: PgPool) {
    let app = router(pool);
    let request = Request::get("/keyed")
        .header(header::HeaderName::from_static("idempotency-key"), "   ")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[sqlx::test]
async fn present_key_is_accepted(pool: PgPool) {
    let app = router(pool);
    let request = Request::get("/keyed")
        .header(
            header::HeaderName::from_static("idempotency-key"),
            "abc-123",
        )
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[sqlx::test]
async fn over_long_key_is_bad_request(pool: PgPool) {
    let app = router(pool);
    let request = Request::get("/keyed")
        .header(
            header::HeaderName::from_static("idempotency-key"),
            "k".repeat(101),
        )
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn request_hash_is_64_hex_and_stable() {
    let first = request_hash(&json!({"amount": "10.00", "service_id": "x"})).unwrap();
    let second = request_hash(&json!({"amount": "10.00", "service_id": "x"})).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.len(), 64, "must match CHAR(64) request_hash");
    assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn request_hash_changes_with_body() {
    let first = request_hash(&json!({"amount": "10.00", "service_id": "x"})).unwrap();
    let second = request_hash(&json!({"amount": "11.00", "service_id": "x"})).unwrap();
    assert_ne!(first, second);
}
