//! ElectroCo API v2 adapter (Phase 2 change request) — OWNER: Track 4.
//! Contract: docs/contracts/mock-billers.md § "ElectroCo v2".
//!
//! What changed from v1, all absorbed here (NFR-4):
//! - field names: meter_number -> meterId, reference -> paymentRef, ...
//! - amounts are integer piasters (350.00 EGP -> 35000), never floats
//! - every request is signed: X-ElectroCo-Signature = hex HMAC-SHA256(secret, raw body)

use async_trait::async_trait;
use reqwest::header::CONTENT_TYPE;
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Value, json};
use std::time::Duration;

use super::{BillQuote, BillerAdapter, BillerError, BillerOutcome, BillerResult, PaymentRequest};
use crate::shared::money::{Decimal, Money};

/// No answer within 10 s -> `BillerError::Timeout` -> payment becomes Unknown.
const BILLER_TIMEOUT: Duration = Duration::from_secs(10);
const SIGNATURE_HEADER: &str = "x-electroco-signature";

pub struct ElectroCoV2 {
    base_url: String,
    secret: String,
    http: reqwest::Client,
}

impl ElectroCoV2 {
    pub fn new(base_url: impl Into<String>, secret: impl Into<String>) -> Self {
        Self::with_timeout(base_url, secret, BILLER_TIMEOUT)
    }

    /// Like `new` with another timeout (tests use a short one).
    pub fn with_timeout(
        base_url: impl Into<String>,
        secret: impl Into<String>,
        timeout: Duration,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            secret: secret.into(),
            http: reqwest::Client::builder()
                .timeout(timeout)
                .build()
                .expect("HTTP client"),
        }
    }

    /// From config: `ELECTROCO_URL`, `ELECTROCO_V2_SECRET`. None without a
    /// secret, so a missing secret never silently signs with a default.
    pub fn from_env() -> Option<Self> {
        let secret = std::env::var("ELECTROCO_V2_SECRET").ok()?;
        let base_url =
            std::env::var("ELECTROCO_URL").unwrap_or_else(|_| "http://localhost:9001".into());
        Some(Self::new(base_url, secret))
    }

    async fn post(&self, path: &str, body: &Value) -> Result<(u16, Value), BillerError> {
        let raw = body.to_string().into_bytes();
        let request = self
            .http
            .post(format!("{}{path}", self.base_url))
            .header(CONTENT_TYPE, "application/json")
            .header(SIGNATURE_HEADER, sign(&self.secret, &raw))
            .body(raw);
        send(request).await
    }

    async fn get(&self, path: &str) -> Result<(u16, Value), BillerError> {
        let request = self
            .http
            .get(format!("{}{path}", self.base_url))
            .header(SIGNATURE_HEADER, sign(&self.secret, b""));
        send(request).await
    }
}

async fn send(request: reqwest::RequestBuilder) -> Result<(u16, Value), BillerError> {
    let response = request.send().await.map_err(transport_error)?;
    let status = response.status().as_u16();
    let bytes = response.bytes().await.map_err(transport_error)?;
    Ok((
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    ))
}

fn transport_error(e: reqwest::Error) -> BillerError {
    if e.is_timeout() {
        BillerError::Timeout
    } else {
        BillerError::Unreachable(e.to_string())
    }
}

fn unexpected(http_status: u16, body: &Value) -> BillerError {
    if http_status >= 500 {
        BillerError::Unreachable(format!("ElectroCo answered HTTP {http_status}"))
    } else {
        BillerError::BadResponse(format!("ElectroCo HTTP {http_status}: {body}"))
    }
}

/// EGP -> whole piasters. Refuses an amount with a fraction of a piaster.
pub fn to_piasters(amount: Money) -> Result<i64, BillerError> {
    if amount <= Decimal::ZERO {
        return Err(BillerError::BadResponse(format!(
            "{amount} EGP: amount must be greater than zero"
        )));
    }
    let piasters = amount
        .checked_mul(Decimal::ONE_HUNDRED)
        .ok_or_else(|| BillerError::BadResponse(format!("{amount} EGP is out of range")))?;
    if !piasters.fract().is_zero() {
        // BadResponse is the closest variant: the request can't be expressed in v2.
        return Err(BillerError::BadResponse(format!(
            "{amount} EGP is not a whole number of piasters"
        )));
    }
    piasters
        .to_i64()
        .ok_or_else(|| BillerError::BadResponse(format!("{amount} EGP is out of range")))
}

/// Whole piasters -> EGP with 2 decimal places.
pub fn from_piasters(piasters: i64) -> Money {
    Decimal::new(piasters, 2)
}

/// Lowercase hex HMAC-SHA256 of the raw body.
pub fn sign(secret: &str, body: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    let mut mac =
        Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key size");
    mac.update(body);
    hex::encode(mac.finalize().into_bytes())
}

/// The catalog's `meter_number` (v1 name); an error instead of sending null.
fn meter_number(fields: &Value) -> Result<&str, BillerError> {
    fields["meter_number"]
        .as_str()
        .ok_or_else(|| BillerError::BadResponse("meter_number is missing or not text".into()))
}

/// v2 pay body from PayLink's request (catalog fields keep their v1 names).
pub fn pay_body(request: &PaymentRequest) -> Result<Value, BillerError> {
    Ok(json!({
        "paymentRef": request.reference,
        "meterId": meter_number(&request.fields)?,
        "amountPiasters": to_piasters(request.bill_amount)?,
    }))
}

/// v2 inquiry body from the customer's catalog fields.
pub fn inquiry_body(fields: &Value) -> Result<Value, BillerError> {
    Ok(json!({ "meterId": meter_number(fields)? }))
}

fn text(body: &Value, key: &str) -> Option<String> {
    body[key].as_str().map(str::to_owned)
}

/// Maps a v2 pay or status reply onto the one `BillerResult` shape.
pub fn parse_result(
    payment_reference: &str,
    http_status: u16,
    body: &Value,
) -> Result<BillerResult, BillerError> {
    let result = |outcome, response_code, message| BillerResult {
        payment_reference: payment_reference.to_owned(),
        biller_reference: text(body, "transactionId"),
        outcome,
        response_code,
        message,
    };
    match (http_status, body["result"].as_str()) {
        (200, Some("PAID")) => Ok(result(BillerOutcome::Success, None, None)),
        (200 | 422, Some("REFUSED")) => Ok(result(
            BillerOutcome::Refused,
            text(body, "errorCode"),
            text(body, "errorMessage"),
        )),
        (404, Some("NOT_FOUND")) => Ok(result(
            BillerOutcome::Refused,
            Some("NOT_FOUND".into()),
            Some("ElectroCo has no such payment".into()),
        )),
        _ => Err(unexpected(http_status, body)),
    }
}

/// Maps a v2 inquiry reply onto `BillQuote`.
pub fn parse_quote(http_status: u16, body: &Value) -> Result<BillQuote, BillerError> {
    match (http_status, body["amountDuePiasters"].as_i64()) {
        (200, Some(piasters)) => Ok(BillQuote {
            bill_amount: from_piasters(piasters),
            customer_name: text(body, "customerName"),
        }),
        (422, _) => Err(BillerError::BadResponse(format!(
            "{} {}",
            text(body, "errorCode").unwrap_or_default(),
            text(body, "errorMessage").unwrap_or_default()
        ))),
        _ => Err(unexpected(http_status, body)),
    }
}

#[async_trait]
impl BillerAdapter for ElectroCoV2 {
    async fn inquire(&self, fields: &Value) -> Result<BillQuote, BillerError> {
        let (status, body) = self.post("/v2/inquiry", &inquiry_body(fields)?).await?;
        parse_quote(status, &body)
    }

    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError> {
        let (status, body) = self.post("/v2/pay", &pay_body(request)?).await?;
        parse_result(&request.reference, status, &body)
    }

    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError> {
        let (status, body) = self
            .get(&format!("/v2/payments/{payment_reference}"))
            .await?;
        parse_result(payment_reference, status, &body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biller_integration::BillerOutcome;
    use crate::shared::money::{Decimal, dec};
    use axum::body::Bytes;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::json;

    const SECRET: &str = "dev-secret";

    fn request() -> PaymentRequest {
        PaymentRequest {
            reference: "PAY-20261218-0001".into(),
            fields: json!({"meter_number": "12345678"}),
            bill_amount: dec!(350.00),
        }
    }

    // ------------------------------------------------ piasters (Decimal only)

    #[test]
    fn pounds_become_whole_piasters() {
        assert_eq!(to_piasters(dec!(350.00)).unwrap(), 35000);
        assert_eq!(to_piasters(dec!(350)).unwrap(), 35000);
        assert_eq!(to_piasters(dec!(0.50)).unwrap(), 50);
        assert_eq!(to_piasters(dec!(1234.56)).unwrap(), 123456);
    }

    #[test]
    fn a_fraction_of_a_piaster_is_refused_not_rounded() {
        assert!(to_piasters(dec!(12.345)).is_err());
    }

    #[test]
    fn piasters_become_pounds_with_two_places() {
        assert_eq!(from_piasters(35000), dec!(350.00));
        assert_eq!(from_piasters(35000).to_string(), "350.00");
        assert_eq!(from_piasters(5).to_string(), "0.05");
    }

    #[test]
    fn zero_or_negative_amounts_are_refused() {
        assert!(to_piasters(dec!(0)).is_err());
        assert!(to_piasters(dec!(-1.00)).is_err());
    }

    #[test]
    fn an_amount_too_big_for_piasters_is_an_error_not_a_panic() {
        assert!(to_piasters(Decimal::MAX).is_err());
    }

    #[test]
    fn missing_meter_number_is_an_error_not_null() {
        let mut no_meter = request();
        no_meter.fields = json!({});
        assert!(pay_body(&no_meter).is_err());
        assert!(inquiry_body(&json!({})).is_err());
        assert!(inquiry_body(&json!({"meter_number": 12345678})).is_err());
    }

    // ------------------------------------------------ signature

    // Vectors from: printf '<body>' | openssl dgst -sha256 -hmac dev-secret
    #[test]
    fn signature_is_hex_hmac_sha256_of_the_raw_body() {
        assert_eq!(
            sign(SECRET, br#"{"meterId":"12345678"}"#),
            "c445cebac327c92d7838bae7828ea0cd631772075c809e1185f35799defb68f2"
        );
        assert_eq!(
            sign(SECRET, b""),
            "81e9bc06b6af1b4362fe7888de7e192c9c0d955d298135162aaf281b8172f861"
        );
    }

    // ------------------------------------------------ renamed fields

    #[test]
    fn pay_body_uses_v2_names_and_piasters() {
        assert_eq!(
            pay_body(&request()).unwrap(),
            json!({"paymentRef": "PAY-20261218-0001", "meterId": "12345678", "amountPiasters": 35000})
        );
    }

    #[test]
    fn inquiry_body_renames_meter_number() {
        assert_eq!(
            inquiry_body(&json!({"meter_number": "12345678"})).unwrap(),
            json!({"meterId": "12345678"})
        );
    }

    #[test]
    fn paid_reply_is_success_with_transaction_id() {
        let body = json!({"result": "PAID", "paymentRef": "PAY-1", "transactionId": "EC2-0001"});
        let result = parse_result("PAY-1", 200, &body).unwrap();
        assert_eq!(result.outcome, BillerOutcome::Success);
        assert_eq!(result.payment_reference, "PAY-1");
        assert_eq!(result.biller_reference.as_deref(), Some("EC2-0001"));
        assert_eq!(result.response_code, None);
    }

    #[test]
    fn refused_reply_is_refused_with_code_and_message() {
        let body = json!({"result": "REFUSED", "paymentRef": "PAY-1", "errorCode": "E101", "errorMessage": "Meter is blocked"});
        let result = parse_result("PAY-1", 422, &body).unwrap();
        assert_eq!(result.outcome, BillerOutcome::Refused);
        assert_eq!(result.response_code.as_deref(), Some("E101"));
        assert_eq!(result.message.as_deref(), Some("Meter is blocked"));
    }

    #[test]
    fn status_not_found_means_refused_not_found() {
        let body = json!({"paymentRef": "PAY-1", "result": "NOT_FOUND"});
        let result = parse_result("PAY-1", 404, &body).unwrap();
        assert_eq!(result.outcome, BillerOutcome::Refused);
        assert_eq!(result.response_code.as_deref(), Some("NOT_FOUND"));
        assert_eq!(result.biller_reference, None);
    }

    #[test]
    fn bad_signature_and_server_errors_are_errors_not_results() {
        let unauthorized = json!({"errorCode": "E401", "errorMessage": "Bad signature"});
        assert!(matches!(
            parse_result("PAY-1", 401, &unauthorized),
            Err(BillerError::BadResponse(_))
        ));
        assert!(matches!(
            parse_result("PAY-1", 500, &Value::Null),
            Err(BillerError::Unreachable(_))
        ));
    }

    #[test]
    fn inquiry_reply_becomes_quote_in_pounds() {
        let body =
            json!({"meterId": "12345678", "customerName": "Ahmed Ali", "amountDuePiasters": 35000});
        let quote = parse_quote(200, &body).unwrap();
        assert_eq!(quote.bill_amount, dec!(350.00));
        assert_eq!(quote.customer_name.as_deref(), Some("Ahmed Ali"));
    }

    // Contract: a refused inquiry is BadResponse("<code> <message>").
    #[test]
    fn refused_inquiry_is_bad_response_with_code_and_message() {
        let body = json!({"errorCode": "E100", "errorMessage": "Meter not found"});
        match parse_quote(422, &body) {
            Err(BillerError::BadResponse(text)) => assert_eq!(text, "E100 Meter not found"),
            other => panic!("expected BadResponse, got {other:?}"),
        }
    }

    // ------------------------------------------------ over HTTP

    /// A fake ElectroCo v2 that only answers PAID when the signature matches.
    async fn fake_electroco() -> String {
        let pay = |headers: HeaderMap, raw: Bytes| async move {
            let sig = headers
                .get("x-electroco-signature")
                .and_then(|v| v.to_str().ok());
            if sig != Some(sign(SECRET, &raw).as_str()) {
                return (StatusCode::UNAUTHORIZED, Json(json!({"errorCode": "E401"})));
            }
            let body: Value = serde_json::from_slice(&raw).unwrap();
            (
                StatusCode::OK,
                Json(
                    json!({"result": "PAID", "paymentRef": body["paymentRef"], "transactionId": "EC2-42"}),
                ),
            )
        };
        let app = Router::new().route("/v2/pay", post(pay));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn pay_sends_a_signed_v2_request() {
        let adapter = ElectroCoV2::new(fake_electroco().await, SECRET);
        let result = adapter.pay(&request()).await.unwrap();
        assert_eq!(result.outcome, BillerOutcome::Success);
        assert_eq!(result.biller_reference.as_deref(), Some("EC2-42"));
    }

    #[tokio::test]
    async fn wrong_secret_is_rejected_by_electroco() {
        let adapter = ElectroCoV2::new(fake_electroco().await, "wrong-secret");
        assert!(matches!(
            adapter.pay(&request()).await,
            Err(BillerError::BadResponse(_))
        ));
    }

    // Hard case #2 shape: a biller that never answers -> Timeout (Unknown).
    #[tokio::test]
    async fn a_biller_that_never_answers_times_out() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket); // accept, never reply
            }
        });
        let adapter = ElectroCoV2::with_timeout(url, SECRET, std::time::Duration::from_millis(50));
        assert!(matches!(
            adapter.pay(&request()).await,
            Err(BillerError::Timeout)
        ));
    }

    #[tokio::test]
    async fn electroco_down_is_unreachable() {
        let adapter = ElectroCoV2::new("http://127.0.0.1:1", SECRET);
        assert!(matches!(
            adapter.pay(&request()).await,
            Err(BillerError::Unreachable(_))
        ));
    }
}
