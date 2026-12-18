//! TopUpNet async REST + callback adapter (mobile top-up) — OWNER: Track 3.
//! Contract: docs/contracts/mock-billers.md § "TopUpNet".

use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

use super::{BillQuote, BillerAdapter, BillerError, BillerResult, PaymentRequest};

const BILLER_TIMEOUT: Duration = Duration::from_secs(10);

pub struct TopUpNet {
    _base_url: String,
    _http: reqwest::Client,
}

impl TopUpNet {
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
            std::env::var("TOPUPNET_URL").unwrap_or_else(|_| "http://localhost:9003".into());
        Self::new(base_url)
    }
}

pub fn pay_body(_request: &PaymentRequest) -> Result<Value, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn parse_pay(
    _payment_reference: &str,
    _http_status: u16,
    _body: &Value,
) -> Result<BillerResult, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn parse_status(
    _payment_reference: &str,
    _http_status: u16,
    _body: &Value,
) -> Result<BillerResult, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn parse_callback(_body: &Value) -> Result<BillerResult, BillerError> {
    todo!("Track 3: TDD this")
}

#[async_trait]
impl BillerAdapter for TopUpNet {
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
            reference: "PAY-20261218-0003".into(),
            fields: json!({"phone_number": "01012345678"}),
            bill_amount: dec!(50.00),
        }
    }

    #[test]
    fn pay_body_formats_phone_number_and_decimal_string() {
        assert_eq!(
            pay_body(&sample_request()).unwrap(),
            json!({
                "reference": "PAY-20261218-0003",
                "phone_number": "01012345678",
                "amount": "50.00"
            })
        );
        let mut missing_phone = sample_request();
        missing_phone.fields = json!({});
        assert!(pay_body(&missing_phone).is_err());
    }

    #[test]
    fn parse_pay_maps_202_accepted_to_pending() {
        let body = json!({"transaction_id": "TN-0c41d2", "status": "ACCEPTED"});
        let res = parse_pay("PAY-3", 202, &body).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Pending);
        assert_eq!(res.biller_reference.as_deref(), Some("TN-0c41d2"));
        assert_eq!(res.response_code, None);
    }

    #[test]
    fn parse_callback_maps_success_and_failed() {
        let ok = json!({
            "transaction_id": "TN-0c41d2",
            "reference": "PAY-3",
            "status": "success",
            "error_code": null
        });
        let res = parse_callback(&ok).unwrap();
        assert_eq!(res.payment_reference, "PAY-3");
        assert_eq!(res.biller_reference.as_deref(), Some("TN-0c41d2"));
        assert_eq!(res.outcome, BillerOutcome::Success);
        assert_eq!(res.response_code, None);

        let failed = json!({
            "transaction_id": "TN-0c41d2",
            "reference": "PAY-3",
            "status": "failed",
            "error_code": "TN-301"
        });
        let res = parse_callback(&failed).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Refused);
        assert_eq!(res.response_code.as_deref(), Some("TN-301"));
    }

    #[test]
    fn parse_status_maps_pending_success_failed_and_not_found() {
        let pending = json!({
            "reference": "PAY-3",
            "transaction_id": "TN-0c41d2",
            "status": "pending",
            "error_code": null
        });
        let res = parse_status("PAY-3", 200, &pending).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Pending);
        assert_eq!(res.biller_reference.as_deref(), Some("TN-0c41d2"));

        let not_found = json!({"status": "NOT_FOUND"});
        let res = parse_status("PAY-3", 404, &not_found).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Refused);
        assert_eq!(res.response_code.as_deref(), Some("NOT_FOUND"));
    }
}