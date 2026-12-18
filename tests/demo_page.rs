//! The demo web page is served at `/` and needs no database.
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use paylink::app::{AppState, build_router};
use paylink::shared::config::Config;
use paylink::shared::events::InMemoryPublisher;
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
async fn demo_page_is_served_at_root() {
    let response = app()
        .oneshot(Request::get("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .expect("content-type")
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        content_type.starts_with("text/html"),
        "expected text/html, got {content_type}"
    );

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8(body.to_vec()).unwrap().to_lowercase();
    for marker in ["login", "top-up", "pay"] {
        assert!(html.contains(marker), "demo page is missing `{marker}`");
    }
}
