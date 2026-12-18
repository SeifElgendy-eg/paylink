//! Example of an endpoint test without a real server or database.
//! Copy this pattern: build the router, send a request with `oneshot`.
//! For tests that need the DB, use `#[sqlx::test]` and `AppState::from_pool`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use paylink::app::{AppState, build_router};
use paylink::shared::config::Config;
use paylink::shared::events::InMemoryPublisher;
use std::sync::Arc;
use tower::ServiceExt;

fn test_state(events: InMemoryPublisher) -> AppState {
    // /health never touches the database, so a placeholder URL is enough
    // (the pool connects lazily) and the test runs without DATABASE_URL.
    let config = Config {
        port: 0,
        database_url: "postgres://unused@localhost/unused".into(),
        db_max_connections: 1,
    };
    AppState::new(&config, Arc::new(events)).expect("lazy pool")
}

fn test_app() -> axum::Router {
    build_router(test_state(InMemoryPublisher::default()))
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

// Handlers (Track 3's payment code) publish through the state's publisher.
#[tokio::test]
async fn state_hands_out_its_event_publisher() {
    use paylink::payment_processing::PaymentStatus;
    use paylink::shared::events::{EventPublisher, PaymentEvent};

    let events = InMemoryPublisher::default();
    let state = test_state(events.clone());
    let event = PaymentEvent {
        payment_id: uuid::Uuid::new_v4(),
        reference: "PAY-STATE-1".into(),
        customer_account_id: uuid::Uuid::new_v4(),
        status: PaymentStatus::Completed,
        reason: None,
        bill_amount: paylink::shared::money::dec!(100.00),
        service_fee: paylink::shared::money::dec!(1.00),
        total_amount: paylink::shared::money::dec!(101.00),
        occurred_at: chrono::Utc::now(),
    };
    state.events.publish(event.clone()).await;
    assert_eq!(*events.published.lock().unwrap(), vec![event]);
}

// The OpenAPI document lists every annotated endpoint (AGENTS §8).
#[tokio::test]
async fn openapi_json_lists_the_endpoints() {
    let response = test_app()
        .oneshot(
            Request::get("/api-docs/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let doc: serde_json::Value = serde_json::from_slice(&body).unwrap();
    for path in [
        "/health",
        "/notifications",
        "/reconciliation/run",
        "/reconciliation/reports",
        "/reconciliation/discrepancies/{id}/resolve",
    ] {
        assert!(doc["paths"][path].is_object(), "{path} missing from {doc}");
    }
}
