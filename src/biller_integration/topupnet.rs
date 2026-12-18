//! TopUpNet async REST + callback adapter (mobile top-up) — OWNER: Track 3.
//! Contract: docs/contracts/mock-billers.md § "TopUpNet".

use async_trait::async_trait;
use reqwest::header::CONTENT_TYPE;
use serde_json::{Value, json};
use std::time::Duration;

use super::{BillQuote, BillerAdapter, BillerError, BillerOutcome, BillerResult, PaymentRequest};

const BILLER_TIMEOUT: Duration = Duration::from_secs(10);

pub struct TopUpNet {
    base_url: String,
    http: reqwest::Client,
}

impl TopUpNet {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self::with_timeout(base_url, BILLER_TIMEOUT)
    }

    pub fn with_timeout(base_url: impl Into<String>, timeout: Duration) -> Self {
        Self {
            base_url: base_url.into(),
            http: reqwest::Client::builder()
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

    async fn post(&self, path: &str, body: &Value) -> Result<(u16, Value), BillerError> {
        let request = self
            .http
            .post(format!("{}{path}", self.base_url))
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string().into_bytes());
        send(request).await
    }

    async fn get(&self, path: &str) -> Result<(u16, Value), BillerError> {
        let request = self.http.get(format!("{}{path}", self.base_url));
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
        BillerError::Unreachable(format!("TopUpNet answered HTTP {http_status}"))
    } else {
        BillerError::BadResponse(format!("TopUpNet HTTP {http_status}: {body}"))
    }
}

fn text(body: &Value, key: &str) -> Option<String> {
    body[key].as_str().map(str::to_owned)
}

fn phone_number(fields: &Value) -> Result<&str, BillerError> {
    fields["phone_number"]
        .as_str()
        .ok_or_else(|| BillerError::BadResponse("phone_number is missing or not text".into()))
}

pub fn pay_body(request: &PaymentRequest) -> Result<Value, BillerError> {
    Ok(json!({
        "reference": request.reference,
        "phone_number": phone_number(&request.fields)?,
        "amount": request.bill_amount.to_string(),
    }))
}

pub fn parse_pay(
    payment_reference: &str,
    http_status: u16,
    body: &Value,
) -> Result<BillerResult, BillerError> {
    match (http_status, body["status"].as_str()) {
        (202, Some("ACCEPTED")) => Ok(BillerResult {
            payment_reference: payment_reference.to_owned(),
            biller_reference: text(body, "transaction_id"),
            outcome: BillerOutcome::Pending,
            response_code: None,
            message: None,
        }),
        _ => Err(unexpected(http_status, body)),
    }
}

pub fn parse_status(
    payment_reference: &str,
    http_status: u16,
    body: &Value,
) -> Result<BillerResult, BillerError> {
    let result = |outcome, response_code, message| BillerResult {
        payment_reference: payment_reference.to_owned(),
        biller_reference: text(body, "transaction_id"),
        outcome,
        response_code,
        message,
    };
    match (http_status, body["status"].as_str()) {
        (200, Some("pending")) => Ok(result(BillerOutcome::Pending, None, None)),
        (200, Some("success")) => Ok(result(BillerOutcome::Success, None, None)),
        (200, Some("failed")) => Ok(result(
            BillerOutcome::Refused,
            text(body, "error_code"),
            None,
        )),
        (404, Some("NOT_FOUND")) => Ok(result(
            BillerOutcome::Refused,
            Some("NOT_FOUND".into()),
            Some("TopUpNet has no such payment".into()),
        )),
        _ => Err(unexpected(http_status, body)),
    }
}

pub fn parse_callback(body: &Value) -> Result<BillerResult, BillerError> {
    let reference = text(body, "reference")
        .ok_or_else(|| BillerError::BadResponse("callback missing reference".into()))?;
    let outcome = match body["status"].as_str() {
        Some("success") => BillerOutcome::Success,
        Some("failed") => BillerOutcome::Refused,
        other => {
            return Err(BillerError::BadResponse(format!(
                "unexpected TopUpNet callback status: {other:?}"
            )));
        }
    };
    Ok(BillerResult {
        payment_reference: reference,
        biller_reference: text(body, "transaction_id"),
        outcome,
        response_code: text(body, "error_code"),
        message: None,
    })
}

#[async_trait]
impl BillerAdapter for TopUpNet {
    async fn inquire(&self, _fields: &Value) -> Result<BillQuote, BillerError> {
        Err(BillerError::BadResponse(
            "TopUpNet does not support bill inquiry".into(),
        ))
    }

    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError> {
        let (status, body) = self.post("/topups", &pay_body(request)?).await?;
        parse_pay(&request.reference, status, &body)
    }

    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError> {
        let (status, body) = self.get(&format!("/topups/{payment_reference}")).await?;
        parse_status(payment_reference, status, &body)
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
