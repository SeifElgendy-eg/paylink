//! ElectroCo mock biller (REST/JSON). Serves v1 and v2 (change request) on one port.
//! Contract: docs/contracts/mock-billers.md

use axum::Router;

#[derive(Clone)]
pub struct AppState {}

impl AppState {
    pub fn new(_secret: impl Into<String>) -> Self {
        Self {}
    }
}

pub fn app(_state: AppState) -> Router {
    Router::new()
}

#[tokio::main]
async fn main() {
    let secret = std::env::var("ELECTROCO_V2_SECRET").unwrap_or_else(|_| "dev-secret".into());
    let port = std::env::var("PORT").unwrap_or_else(|_| "9001".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .expect("bind port");
    axum::serve(listener, app(AppState::new(secret)))
        .await
        .expect("server");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use hmac::{Hmac, Mac};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use sha2::Sha256;
    use tower::ServiceExt;

    const SECRET: &str = "dev-secret";

    fn mock() -> Router {
        app(AppState::new(SECRET))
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

    fn post(uri: &str, body: &Value) -> Request<Body> {
        Request::post(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn signature(body: &[u8]) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
        mac.update(body);
        hex::encode(mac.finalize().into_bytes())
    }

    fn signed_post(uri: &str, body: &Value) -> Request<Body> {
        let raw = body.to_string();
        Request::post(uri)
            .header("content-type", "application/json")
            .header("x-electroco-signature", signature(raw.as_bytes()))
            .body(Body::from(raw))
            .unwrap()
    }

    // ---------------------------------------------------------------- v1

    #[tokio::test]
    async fn v1_inquiry_returns_amount_due() {
        let (status, body) = send(
            &mock(),
            post("/v1/inquiry", &json!({"meter_number": "12345678"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["meter_number"], "12345678");
        assert_eq!(body["amount_due"], "350.00");
        assert!(body["customer_name"].is_string());
    }

    #[tokio::test]
    async fn v1_inquiry_force_fail_is_refused() {
        let (status, body) = send(
            &mock(),
            post(
                "/v1/inquiry?force_fail=true",
                &json!({"meter_number": "12345678"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error_code"], "E100");
    }

    #[tokio::test]
    async fn v1_pay_succeeds_and_status_says_paid() {
        let app = mock();
        let pay = json!({"reference": "PAY-1", "meter_number": "12345678", "amount": "350.00"});
        let (status, body) = send(&app, post("/v1/pay", &pay)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "PAID");
        assert_eq!(body["reference"], "PAY-1");
        let biller_ref = body["electroco_ref"].as_str().unwrap().to_owned();
        assert!(biller_ref.starts_with("EC-"));

        let req = Request::get("/v1/payments/PAY-1")
            .body(Body::empty())
            .unwrap();
        let (status, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "PAID");
        assert_eq!(body["electroco_ref"], biller_ref);
    }

    #[tokio::test]
    async fn v1_pay_force_fail_is_refused_and_remembered() {
        let app = mock();
        let pay = json!({"reference": "PAY-2", "meter_number": "12345678", "amount": "350.00"});
        let (status, body) = send(&app, post("/v1/pay?force_fail=true", &pay)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["status"], "REFUSED");
        assert_eq!(body["reference"], "PAY-2");
        assert_eq!(body["error_code"], "E101");
        assert!(body["message"].is_string());

        let req = Request::get("/v1/payments/PAY-2")
            .body(Body::empty())
            .unwrap();
        let (status, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "REFUSED");
        assert_eq!(body["error_code"], "E101");
    }

    #[tokio::test]
    async fn v1_status_of_unknown_payment_is_not_found() {
        let req = Request::get("/v1/payments/NOPE")
            .body(Body::empty())
            .unwrap();
        let (status, body) = send(&mock(), req).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["status"], "NOT_FOUND");
        assert_eq!(body["reference"], "NOPE");
    }

    // Paused tokio clock: the 12 s delay passes instantly, no real sleeping.
    #[tokio::test(start_paused = true)]
    async fn delay_ms_waits_before_answering() {
        let start = tokio::time::Instant::now();
        let pay = json!({"reference": "PAY-3", "meter_number": "1", "amount": "350.00"});
        let (status, _) = send(&mock(), post("/v1/pay?delay_ms=12000", &pay)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(start.elapsed() >= std::time::Duration::from_millis(12000));
    }

    // ---------------------------------------------------------------- v2

    #[tokio::test]
    async fn v2_inquiry_uses_renamed_fields_and_piasters() {
        let (status, body) = send(
            &mock(),
            signed_post("/v2/inquiry", &json!({"meterId": "12345678"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["meterId"], "12345678");
        assert_eq!(body["amountDuePiasters"], 35000);
        assert!(body["customerName"].is_string());
    }

    #[tokio::test]
    async fn v2_pay_succeeds_with_valid_signature() {
        let app = mock();
        let pay = json!({"paymentRef": "PAY-4", "meterId": "12345678", "amountPiasters": 35000});
        let (status, body) = send(&app, signed_post("/v2/pay", &pay)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["result"], "PAID");
        assert_eq!(body["paymentRef"], "PAY-4");
        assert!(body["transactionId"].as_str().unwrap().starts_with("EC2-"));
    }

    #[tokio::test]
    async fn v2_pay_force_fail_is_refused() {
        let pay = json!({"paymentRef": "PAY-5", "meterId": "12345678", "amountPiasters": 35000});
        let (status, body) = send(&mock(), signed_post("/v2/pay?force_fail=true", &pay)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["result"], "REFUSED");
        assert_eq!(body["errorCode"], "E101");
        assert!(body["errorMessage"].is_string());
    }

    #[tokio::test]
    async fn v2_rejects_missing_or_wrong_signature() {
        let app = mock();
        let pay = json!({"paymentRef": "PAY-6", "meterId": "1", "amountPiasters": 100});
        let (status, body) = send(&app, post("/v2/pay", &pay)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["errorCode"], "E401");

        let req = Request::post("/v2/pay")
            .header("content-type", "application/json")
            .header("x-electroco-signature", "00ff")
            .body(Body::from(pay.to_string()))
            .unwrap();
        assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED);
    }

    // Known vector (openssl dgst -sha256 -hmac dev-secret on an empty body):
    // GET requests sign the empty string.
    #[tokio::test]
    async fn v2_status_signs_the_empty_body() {
        let app = mock();
        let pay = json!({"paymentRef": "PAY-7", "meterId": "1", "amountPiasters": 35000});
        send(&app, signed_post("/v2/pay", &pay)).await;

        let req = Request::get("/v2/payments/PAY-7")
            .header(
                "x-electroco-signature",
                "81e9bc06b6af1b4362fe7888de7e192c9c0d955d298135162aaf281b8172f861",
            )
            .body(Body::empty())
            .unwrap();
        let (status, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["result"], "PAID");
        assert_eq!(body["paymentRef"], "PAY-7");

        let req = Request::get("/v2/payments/NOPE")
            .header(
                "x-electroco-signature",
                "81e9bc06b6af1b4362fe7888de7e192c9c0d955d298135162aaf281b8172f861",
            )
            .body(Body::empty())
            .unwrap();
        let (status, body) = send(&app, req).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["result"], "NOT_FOUND");
    }

    #[tokio::test]
    async fn health_is_ok() {
        let req = Request::get("/health").body(Body::empty()).unwrap();
        assert_eq!(send(&mock(), req).await.0, StatusCode::OK);
    }
}
