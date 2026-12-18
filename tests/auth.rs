//! JWT extractor + role guard.
mod common;

use axum::Json;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use chrono::{Duration, Utc};
use paylink::accounts_wallet::AccountRole;
use paylink::accounts_wallet::auth::{AuthUser, TEST_JWT_SECRET, issue_token};
use paylink::shared::error::AppError;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn whoami(auth: AuthUser) -> Json<Value> {
    Json(json!({"account_id": auth.account_id, "role": auth.role}))
}

async fn support_only(auth: AuthUser) -> Result<Json<Value>, AppError> {
    auth.require_role(&[AccountRole::Support])?;
    Ok(Json(json!({"ok": true})))
}

fn router(pool: PgPool) -> Router {
    Router::new()
        .route("/whoami", get(whoami))
        .route("/support-only", get(support_only))
        .with_state(paylink::app::AppState::from_pool(pool))
}

#[sqlx::test]
async fn valid_token_reaches_handler(pool: PgPool) {
    let app = router(pool);
    let account = Uuid::new_v4();
    let token = issue_token(TEST_JWT_SECRET, account, AccountRole::Customer, Utc::now());
    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/whoami", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["account_id"], json!(account));
    assert_eq!(body["role"], json!("CUSTOMER"));
}

#[sqlx::test]
async fn missing_header_is_unauthorized(pool: PgPool) {
    let app = router(pool);
    let (status, _) = common::send(&app, common::json_request("GET", "/whoami", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn malformed_token_is_unauthorized(pool: PgPool) {
    let app = router(pool);
    let (status, _) = common::send(
        &app,
        common::json_request("GET", "/whoami", Some("not-a-jwt"), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn token_signed_with_other_secret_is_unauthorized(pool: PgPool) {
    let app = router(pool);
    let token = issue_token(
        "some-other-secret",
        Uuid::new_v4(),
        AccountRole::Customer,
        Utc::now(),
    );
    let (status, _) = common::send(
        &app,
        common::json_request("GET", "/whoami", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn expired_token_is_unauthorized(pool: PgPool) {
    let app = router(pool);
    let token = issue_token(
        TEST_JWT_SECRET,
        Uuid::new_v4(),
        AccountRole::Customer,
        Utc::now() - Duration::days(2),
    );
    let (status, _) = common::send(
        &app,
        common::json_request("GET", "/whoami", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn role_guard_rejects_wrong_role(pool: PgPool) {
    let app = router(pool);
    let token = issue_token(
        TEST_JWT_SECRET,
        Uuid::new_v4(),
        AccountRole::Customer,
        Utc::now(),
    );
    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/support-only", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

#[sqlx::test]
async fn role_guard_allows_support(pool: PgPool) {
    let app = router(pool);
    let token = issue_token(
        TEST_JWT_SECRET,
        Uuid::new_v4(),
        AccountRole::Support,
        Utc::now(),
    );
    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/support-only", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
