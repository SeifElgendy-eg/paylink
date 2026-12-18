//! Fake SMS / push provider. Down on `?down=true` or env `SMS_DOWN=true` (hard case #5).
//! Contract: docs/contracts/mock-billers.md

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Clone, Default)]
pub struct AppState {
    always_down: bool,
    counter: Arc<AtomicU64>,
}

impl AppState {
    pub fn new(always_down: bool) -> Self {
        Self {
            always_down,
            counter: Arc::default(),
        }
    }
}

#[derive(Deserialize)]
struct Switches {
    delay_ms: Option<u64>,
    #[serde(default)]
    down: bool,
}

#[derive(Deserialize)]
struct Message {
    channel: String,
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok"})) }))
        .route("/send", post(send))
        .with_state(state)
}

async fn send(
    State(state): State<AppState>,
    Query(s): Query<Switches>,
    Json(message): Json<Message>,
) -> (StatusCode, Json<Value>) {
    if let Some(ms) = s.delay_ms {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
    if state.always_down || s.down {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": "provider unavailable"})),
        );
    }
    if !matches!(message.channel.as_str(), "SMS" | "PUSH") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "channel must be SMS or PUSH"})),
        );
    }
    let n = state.counter.fetch_add(1, Ordering::Relaxed);
    (
        StatusCode::OK,
        Json(json!({"message_id": format!("MSG-{n:04x}"), "status": "SENT"})),
    )
}

#[tokio::main]
async fn main() {
    let down = std::env::var("SMS_DOWN").is_ok_and(|v| v == "true");
    let port = std::env::var("PORT").unwrap_or_else(|_| "9004".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .expect("bind port");
    axum::serve(listener, app(AppState::new(down)))
        .await
        .expect("server");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    async fn send(app: &Router, uri: &str, channel: &str) -> (StatusCode, Value) {
        let body = json!({"to": "01012345678", "channel": channel, "message": "Payment PAY-1 completed: 352.50 EGP"});
        let req = Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn sms_is_sent() {
        let (status, body) = send(&app(AppState::new(false)), "/send", "SMS").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "SENT");
        assert!(body["message_id"].as_str().unwrap().starts_with("MSG-"));
    }

    #[tokio::test]
    async fn push_is_sent() {
        let (status, _) = send(&app(AppState::new(false)), "/send", "PUSH").await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn unknown_channel_is_rejected() {
        let (status, _) = send(&app(AppState::new(false)), "/send", "FAX").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn down_query_answers_503() {
        let (status, body) = send(&app(AppState::new(false)), "/send?down=true", "SMS").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"], "provider unavailable");
    }

    #[tokio::test]
    async fn down_from_env_answers_503_for_every_message() {
        let app = app(AppState::new(true));
        assert_eq!(
            send(&app, "/send", "SMS").await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            send(&app, "/send", "PUSH").await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test(start_paused = true)]
    async fn delay_ms_waits_before_answering() {
        let start = tokio::time::Instant::now();
        let (status, _) = send(&app(AppState::new(false)), "/send?delay_ms=12000", "SMS").await;
        assert_eq!(status, StatusCode::OK);
        assert!(start.elapsed() >= std::time::Duration::from_millis(12000));
    }

    #[tokio::test]
    async fn health_is_ok() {
        let req = Request::get("/health").body(Body::empty()).unwrap();
        let res = app(AppState::new(true)).oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }
}
