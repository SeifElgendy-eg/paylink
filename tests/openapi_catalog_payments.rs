//! Track 2 admin endpoints and Track 3 payment endpoints are in the OpenAPI document.
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use paylink::app::{AppState, build_router};
use paylink::shared::config::Config;
use paylink::shared::events::InMemoryPublisher;
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

fn app() -> axum::Router {
    let config = Config {
        port: 0,
        database_url: "postgres://unused@localhost/unused".into(),
        db_max_connections: 1,
    };
    let state = AppState::new(&config, Arc::new(InMemoryPublisher::default())).expect("lazy pool");
    build_router(state)
}

#[tokio::test]
async fn openapi_lists_payment_and_admin_paths() {
    let response = app()
        .oneshot(
            Request::get("/api-docs/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let document: Value = serde_json::from_slice(&body).unwrap();
    let paths = document["paths"].as_object().expect("paths object");

    for path in [
        "/payments",
        "/payments/inquiry",
        "/payments/{reference}",
        "/admin/billers",
        "/admin/billers/{id}",
        "/admin/services",
        "/admin/services/{id}",
        "/admin/fee-rules/{service_id}",
        "/admin/fraud-rules/{rule_type}",
    ] {
        assert!(paths.contains_key(path), "OpenAPI is missing {path}");
    }
}
