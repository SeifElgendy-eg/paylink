//! ElectroCo API v2 adapter (Phase 2 change request) — OWNER: Track 4.
//! Contract: docs/contracts/mock-billers.md § "ElectroCo v2".
//!
//! What changed from v1, all absorbed here (NFR-4):
//! - field names: meter_number -> meterId, reference -> paymentRef, ...
//! - amounts are integer piasters (350.00 EGP -> 35000), never floats
//! - every request is signed: X-ElectroCo-Signature = hex HMAC-SHA256(secret, raw body)

use async_trait::async_trait;
use serde_json::Value;

use super::{BillQuote, BillerAdapter, BillerError, BillerResult, PaymentRequest};
use crate::shared::money::Money;

pub struct ElectroCoV2 {}

impl ElectroCoV2 {
    pub fn new(_base_url: impl Into<String>, _secret: impl Into<String>) -> Self {
        Self {}
    }
}

/// EGP -> whole piasters. Refuses an amount with a fraction of a piaster.
pub fn to_piasters(_amount: Money) -> Result<i64, BillerError> {
    todo!()
}

/// Whole piasters -> EGP with 2 decimal places.
pub fn from_piasters(_piasters: i64) -> Money {
    todo!()
}

/// Lowercase hex HMAC-SHA256 of the raw body.
pub fn sign(_secret: &str, _body: &[u8]) -> String {
    todo!()
}

/// v2 pay body from PayLink's request (catalog fields keep their v1 names).
pub fn pay_body(_request: &PaymentRequest) -> Result<Value, BillerError> {
    todo!()
}

/// v2 inquiry body from the customer's catalog fields.
pub fn inquiry_body(_fields: &Value) -> Value {
    todo!()
}

/// Maps a v2 pay or status reply onto the one `BillerResult` shape.
pub fn parse_result(
    _payment_reference: &str,
    _http_status: u16,
    _body: &Value,
) -> Result<BillerResult, BillerError> {
    todo!()
}

/// Maps a v2 inquiry reply onto `BillQuote`.
pub fn parse_quote(_http_status: u16, _body: &Value) -> Result<BillQuote, BillerError> {
    todo!()
}

#[async_trait]
impl BillerAdapter for ElectroCoV2 {
    async fn inquire(&self, _fields: &Value) -> Result<BillQuote, BillerError> {
        todo!()
    }

    async fn pay(&self, _request: &PaymentRequest) -> Result<BillerResult, BillerError> {
        todo!()
    }

    async fn query_status(&self, _payment_reference: &str) -> Result<BillerResult, BillerError> {
        todo!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biller_integration::BillerOutcome;
    use crate::shared::money::dec;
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
            inquiry_body(&json!({"meter_number": "12345678"})),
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

    #[tokio::test]
    async fn electroco_down_is_unreachable() {
        let adapter = ElectroCoV2::new("http://127.0.0.1:1", SECRET);
        assert!(matches!(
            adapter.pay(&request()).await,
            Err(BillerError::Unreachable(_))
        ));
    }
}
