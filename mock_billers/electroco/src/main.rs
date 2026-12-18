//! ElectroCo mock biller (REST/JSON). Serves v1 and v2 (change request) on one port.
//! Contract: docs/contracts/mock-billers.md

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CUSTOMER: &str = "Ahmed Ali";
const AMOUNT_DUE: &str = "350.00";
const AMOUNT_DUE_PIASTERS: i64 = 35000;
const REFUSAL_CODE: &str = "E101";
const REFUSAL_MESSAGE: &str = "Meter is blocked";

type Reply = (StatusCode, Json<Value>);

/// What the mock remembers about a pay call, for the status query.
#[derive(Clone)]
struct Payment {
    biller_ref: String,
    refused: bool,
}

#[derive(Clone)]
pub struct AppState {
    secret: String,
    payments: Arc<Mutex<HashMap<String, Payment>>>,
    counter: Arc<AtomicU64>,
}

impl AppState {
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            payments: Arc::default(),
            counter: Arc::default(),
        }
    }

    fn pay(&self, reference: &str, prefix: &str, refused: bool) -> Payment {
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        let payment = Payment {
            biller_ref: format!("{prefix}-{n:08x}"),
            refused,
        };
        self.payments
            .lock()
            .unwrap()
            .insert(reference.to_owned(), payment.clone());
        payment
    }

    fn find(&self, reference: &str) -> Option<Payment> {
        self.payments.lock().unwrap().get(reference).cloned()
    }

    fn signed(&self, headers: &HeaderMap, body: &[u8]) -> bool {
        let Some(sig) = headers
            .get("x-electroco-signature")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| hex::decode(v).ok())
        else {
            return false;
        };
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.as_bytes()).expect("any key");
        mac.update(body);
        mac.verify_slice(&sig).is_ok()
    }
}

/// `?delay_ms=` and `?force_fail=true`, on every endpoint.
#[derive(Deserialize)]
struct Faults {
    delay_ms: Option<u64>,
    #[serde(default)]
    force_fail: bool,
}

impl Faults {
    async fn wait(&self) {
        if let Some(ms) = self.delay_ms {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
    }
}

fn reply(status: StatusCode, body: Value) -> Reply {
    (status, Json(body))
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok"})) }))
        .route("/v1/inquiry", post(v1_inquiry))
        .route("/v1/pay", post(v1_pay))
        .route("/v1/payments/{reference}", get(v1_status))
        .route("/v2/inquiry", post(v2_inquiry))
        .route("/v2/pay", post(v2_pay))
        .route("/v2/payments/{reference}", get(v2_status))
        .with_state(state)
}

// ---------------------------------------------------------------- v1

async fn v1_inquiry(Query(f): Query<Faults>, Json(body): Json<Value>) -> Reply {
    f.wait().await;
    if f.force_fail {
        return reply(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"error_code": "E100", "message": "Meter not found"}),
        );
    }
    reply(
        StatusCode::OK,
        json!({"meter_number": body["meter_number"], "customer_name": CUSTOMER, "amount_due": AMOUNT_DUE}),
    )
}

async fn v1_pay(
    State(state): State<AppState>,
    Query(f): Query<Faults>,
    Json(body): Json<Value>,
) -> Reply {
    f.wait().await;
    let reference = body["reference"].as_str().unwrap_or_default();
    let payment = state.pay(reference, "EC", f.force_fail);
    if payment.refused {
        return reply(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"status": "REFUSED", "reference": reference, "error_code": REFUSAL_CODE, "message": REFUSAL_MESSAGE}),
        );
    }
    reply(
        StatusCode::OK,
        json!({"status": "PAID", "reference": reference, "electroco_ref": payment.biller_ref}),
    )
}

async fn v1_status(
    State(state): State<AppState>,
    Query(f): Query<Faults>,
    Path(reference): Path<String>,
) -> Reply {
    f.wait().await;
    match state.find(&reference) {
        None => reply(
            StatusCode::NOT_FOUND,
            json!({"reference": reference, "status": "NOT_FOUND"}),
        ),
        Some(p) if p.refused => reply(
            StatusCode::OK,
            json!({"reference": reference, "status": "REFUSED", "electroco_ref": p.biller_ref, "error_code": REFUSAL_CODE}),
        ),
        Some(p) => reply(
            StatusCode::OK,
            json!({"reference": reference, "status": "PAID", "electroco_ref": p.biller_ref}),
        ),
    }
}

// ---------------------------------------------------------------- v2

fn bad_signature() -> Reply {
    reply(
        StatusCode::UNAUTHORIZED,
        json!({"errorCode": "E401", "errorMessage": "Bad signature"}),
    )
}

async fn v2_inquiry(
    State(state): State<AppState>,
    Query(f): Query<Faults>,
    headers: HeaderMap,
    raw: Bytes,
) -> Reply {
    f.wait().await;
    if !state.signed(&headers, &raw) {
        return bad_signature();
    }
    if f.force_fail {
        return reply(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"errorCode": "E100", "errorMessage": "Meter not found"}),
        );
    }
    let body: Value = serde_json::from_slice(&raw).unwrap_or_default();
    reply(
        StatusCode::OK,
        json!({"meterId": body["meterId"], "customerName": CUSTOMER, "amountDuePiasters": AMOUNT_DUE_PIASTERS}),
    )
}

async fn v2_pay(
    State(state): State<AppState>,
    Query(f): Query<Faults>,
    headers: HeaderMap,
    raw: Bytes,
) -> Reply {
    f.wait().await;
    if !state.signed(&headers, &raw) {
        return bad_signature();
    }
    let body: Value = serde_json::from_slice(&raw).unwrap_or_default();
    let reference = body["paymentRef"].as_str().unwrap_or_default();
    let payment = state.pay(reference, "EC2", f.force_fail);
    if payment.refused {
        return reply(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"result": "REFUSED", "paymentRef": reference, "errorCode": REFUSAL_CODE, "errorMessage": REFUSAL_MESSAGE}),
        );
    }
    reply(
        StatusCode::OK,
        json!({"result": "PAID", "paymentRef": reference, "transactionId": payment.biller_ref}),
    )
}

async fn v2_status(
    State(state): State<AppState>,
    Query(f): Query<Faults>,
    Path(reference): Path<String>,
    headers: HeaderMap,
) -> Reply {
    f.wait().await;
    if !state.signed(&headers, b"") {
        return bad_signature();
    }
    match state.find(&reference) {
        None => reply(
            StatusCode::NOT_FOUND,
            json!({"paymentRef": reference, "result": "NOT_FOUND"}),
        ),
        Some(p) if p.refused => reply(
            StatusCode::OK,
            json!({"paymentRef": reference, "result": "REFUSED", "transactionId": p.biller_ref, "errorCode": REFUSAL_CODE}),
        ),
        Some(p) => reply(
            StatusCode::OK,
            json!({"paymentRef": reference, "result": "PAID", "transactionId": p.biller_ref}),
        ),
    }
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
