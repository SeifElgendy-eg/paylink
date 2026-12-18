//! TopUpNet mock biller: accepts a top-up (202), then calls PayLink back.
//! Contract: docs/contracts/mock-billers.md

use axum::Router;

#[derive(Clone)]
pub struct AppState {}

impl AppState {
    pub fn new(_paylink_url: impl Into<String>) -> Self {
        Self {}
    }
}

pub fn app(_state: AppState) -> Router {
    Router::new()
}

#[tokio::main]
async fn main() {
    let paylink_url = std::env::var("PAYLINK_URL").unwrap_or_else(|_| "http://app:8080".into());
    let port = std::env::var("PORT").unwrap_or_else(|_| "9003".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .expect("bind port");
    axum::serve(listener, app(AppState::new(paylink_url)))
        .await
        .expect("server");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::post;
    use axum::{Json, extract::State};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tower::ServiceExt;

    /// A fake PayLink that records every callback it receives.
    async fn fake_paylink() -> (String, mpsc::UnboundedReceiver<Value>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let receiver =
            Router::new()
                .route(
                    "/callbacks/topupnet",
                    post(
                        |State(tx): State<mpsc::UnboundedSender<Value>>,
                         Json(body): Json<Value>| async move {
                            tx.send(body).unwrap();
                            StatusCode::OK
                        },
                    ),
                )
                .with_state(tx);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, receiver).await.unwrap() });
        (url, rx)
    }

    async fn send(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    fn topup(uri: &str, reference: &str) -> Request<Body> {
        let body =
            json!({"reference": reference, "phone_number": "01012345678", "amount": "50.00"});
        Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    // Waiting on the network (with a cap), not on a clock.
    async fn next(rx: &mut mpsc::UnboundedReceiver<Value>) -> Value {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("callback within 5 s")
            .unwrap()
    }

    #[tokio::test]
    async fn topup_is_accepted_then_success_callback_arrives() {
        let (url, mut rx) = fake_paylink().await;
        let app = app(AppState::new(url));
        let (status, body) = send(&app, topup("/topups", "PAY-1")).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(body["status"], "ACCEPTED");
        let tx_id = body["transaction_id"].as_str().unwrap().to_owned();
        assert!(tx_id.starts_with("TN-"));

        let callback = next(&mut rx).await;
        assert_eq!(callback["reference"], "PAY-1");
        assert_eq!(callback["transaction_id"], tx_id);
        assert_eq!(callback["status"], "success");
        assert_eq!(callback["error_code"], Value::Null);

        let req = Request::get("/topups/PAY-1").body(Body::empty()).unwrap();
        let (status, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "success");
        assert_eq!(body["transaction_id"], tx_id);
    }

    #[tokio::test]
    async fn force_fail_sends_a_failed_callback() {
        let (url, mut rx) = fake_paylink().await;
        let app = app(AppState::new(url));
        let (status, _) = send(&app, topup("/topups?force_fail=true", "PAY-2")).await;
        assert_eq!(status, StatusCode::ACCEPTED);

        let callback = next(&mut rx).await;
        assert_eq!(callback["status"], "failed");
        assert_eq!(callback["error_code"], "TN-301");

        let req = Request::get("/topups/PAY-2").body(Body::empty()).unwrap();
        assert_eq!(send(&app, req).await.1["status"], "failed");
    }

    // Hard case #6 needs the same callback twice.
    #[tokio::test]
    async fn duplicate_callback_sends_the_same_callback_twice() {
        let (url, mut rx) = fake_paylink().await;
        let app = app(AppState::new(url));
        send(&app, topup("/topups?duplicate_callback=true", "PAY-3")).await;

        let first = next(&mut rx).await;
        let second = next(&mut rx).await;
        assert_eq!(first, second);
        assert_eq!(first["status"], "success");
        assert!(
            tokio::time::timeout(Duration::from_millis(500), rx.recv())
                .await
                .is_err(),
            "only two callbacks"
        );
    }

    #[tokio::test]
    async fn status_of_unknown_topup_is_not_found() {
        let app = app(AppState::new("http://127.0.0.1:1"));
        let req = Request::get("/topups/NOPE").body(Body::empty()).unwrap();
        let (status, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["status"], "NOT_FOUND");
    }

    // Paused tokio clock: the delay passes instantly, no real sleeping.
    #[tokio::test(start_paused = true)]
    async fn delay_ms_waits_before_accepting() {
        let app = app(AppState::new("http://127.0.0.1:1"));
        let start = tokio::time::Instant::now();
        let (status, _) = send(&app, topup("/topups?delay_ms=12000", "PAY-4")).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(start.elapsed() >= Duration::from_millis(12000));
    }

    #[tokio::test]
    async fn health_is_ok() {
        let app = app(AppState::new("http://127.0.0.1:1"));
        let req = Request::get("/health").body(Body::empty()).unwrap();
        assert_eq!(send(&app, req).await.0, StatusCode::OK);
    }
}
