//! Example of an endpoint test without a real server or database.
//! Copy this pattern: build the router, send a request with `oneshot`.
//! For tests that need the DB, use `#[sqlx::test]` and `AppState::from_pool`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use paylink::app::{AppState, build_router};
use paylink::shared::config::Config;
use tower::ServiceExt;

fn test_app() -> axum::Router {
    // /health never touches the database, so a placeholder URL is enough
    // (the pool connects lazily) and the test runs without DATABASE_URL.
    let config = Config {
        port: 0,
        database_url: "postgres://unused@localhost/unused".into(),
        db_max_connections: 1,
    };
    let state = AppState::new(&config).expect("lazy pool");
    build_router(state)
}

#[tokio::test]
async fn health_returns_ok() {
    let response = test_app()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], br#"{"status":"Healthy"}"#);
}

#[tokio::test]
async fn unknown_path_returns_404() {
    let response = test_app()
        .oneshot(Request::get("/nope").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
