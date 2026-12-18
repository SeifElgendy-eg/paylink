//! ElectroCo API v1 adapter (REST/JSON) — OWNER: Track 3.
//! Contract: docs/contracts/mock-billers.md § "ElectroCo v1".

use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

use super::{BillQuote, BillerAdapter, BillerError, BillerResult, PaymentRequest};

/// No answer within 10 s -> `BillerError::Timeout` -> payment becomes Unknown.
const BILLER_TIMEOUT: Duration = Duration::from_secs(10);

pub struct ElectroCoV1 {
    _base_url: String,
    _http: reqwest::Client,
}

impl ElectroCoV1 {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self::with_timeout(base_url, BILLER_TIMEOUT)
    }

    pub fn with_timeout(base_url: impl Into<String>, timeout: Duration) -> Self {
        Self {
            _base_url: base_url.into(),
            _http: reqwest::Client::builder()
                .timeout(timeout)
                .build()
                .expect("HTTP client"),
        }
    }

    pub fn from_env() -> Self {
        let base_url =
            std::env::var("ELECTROCO_URL").unwrap_or_else(|_| "http://localhost:9001".into());
        Self::new(base_url)
    }
}

pub fn inquiry_body(_fields: &Value) -> Result<Value, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn pay_body(_request: &PaymentRequest) -> Result<Value, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn parse_quote(_http_status: u16, _body: &Value) -> Result<BillQuote, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn parse_result(
    _payment_reference: &str,
    _http_status: u16,
    _body: &Value,
) -> Result<BillerResult, BillerError> {
    todo!("Track 3: TDD this")
}

#[async_trait]
impl BillerAdapter for ElectroCoV1 {
    async fn inquire(&self, _fields: &Value) -> Result<BillQuote, BillerError> {
        todo!("Track 3: TDD this")
    }

    async fn pay(&self, _request: &PaymentRequest) -> Result<BillerResult, BillerError> {
        todo!("Track 3: TDD this")
    }

    async fn query_status(&self, _payment_reference: &str) -> Result<BillerResult, BillerError> {
        todo!("Track 3: TDD this")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biller_integration::BillerOutcome;
    use crate::shared::money::dec;
    use serde_json::json;

    fn sample_request() -> PaymentRequest {
        PaymentRequest {
            reference: "PAY-20261218-0001".into(),
            fields: json!({"meter_number": "12345678"}),
            bill_amount: dec!(350.00),
        }
    }

    #[test]
    fn inquiry_body_extracts_meter_number() {
        assert_eq!(
            inquiry_body(&json!({"meter_number": "12345678"})).unwrap(),
            json!({"meter_number": "12345678"})
        );
        assert!(inquiry_body(&json!({})).is_err());
    }

    #[test]
    fn pay_body_formats_v1_fields_and_decimal_string() {
        assert_eq!(
            pay_body(&sample_request()).unwrap(),
            json!({
                "reference": "PAY-20261218-0001",
                "meter_number": "12345678",
                "amount": "350.00"
            })
        );
    }

    #[test]
    fn parse_quote_reads_amount_due_and_customer_name() {
        let body = json!({
            "meter_number": "12345678",
            "customer_name": "Ahmed Ali",
            "amount_due": "350.00"
        });
        let quote = parse_quote(200, &body).unwrap();
        assert_eq!(quote.bill_amount, dec!(350.00));
        assert_eq!(quote.customer_name.as_deref(), Some("Ahmed Ali"));
    }

    #[test]
    fn parse_quote_maps_refused_inquiry_to_bad_response() {
        let body = json!({"error_code": "E100", "message": "Meter not found"});
        match parse_quote(422, &body) {
            Err(BillerError::BadResponse(msg)) => assert_eq!(msg, "E100 Meter not found"),
            other => panic!("expected BadResponse, got {other:?}"),
        }
    }

    #[test]
    fn parse_result_maps_paid_refused_and_not_found() {
        let paid = json!({"status": "PAID", "reference": "PAY-1", "electroco_ref": "EC-7f3a9c21"});
        let res = parse_result("PAY-1", 200, &paid).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Success);
        assert_eq!(res.biller_reference.as_deref(), Some("EC-7f3a9c21"));
        assert_eq!(res.response_code, None);

        let refused = json!({
            "status": "REFUSED",
            "reference": "PAY-1",
            "error_code": "E101",
            "message": "Meter is blocked"
        });
        let res = parse_result("PAY-1", 422, &refused).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Refused);
        assert_eq!(res.response_code.as_deref(), Some("E101"));
        assert_eq!(res.message.as_deref(), Some("Meter is blocked"));

        let not_found = json!({"reference": "PAY-1", "status": "NOT_FOUND"});
        let res = parse_result("PAY-1", 404, &not_found).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Refused);
        assert_eq!(res.response_code.as_deref(), Some("NOT_FOUND"));
    }

    #[tokio::test]
    async fn timeout_maps_to_biller_error_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        let adapter = ElectroCoV1::with_timeout(url, Duration::from_millis(50));
        assert!(matches!(
            adapter.pay(&sample_request()).await,
            Err(BillerError::Timeout)
        ));
    }
}