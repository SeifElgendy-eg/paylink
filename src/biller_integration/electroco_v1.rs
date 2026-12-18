//! ElectroCo API v1 adapter (REST/JSON) — OWNER: Track 3.
//! Contract: docs/contracts/mock-billers.md § "ElectroCo v1".

use async_trait::async_trait;
use reqwest::header::CONTENT_TYPE;
use serde_json::{Value, json};
use std::str::FromStr;
use std::time::Duration;

use super::{BillQuote, BillerAdapter, BillerError, BillerOutcome, BillerResult, PaymentRequest};
use crate::shared::money::Money;

/// No answer within 10 s -> `BillerError::Timeout` -> payment becomes Unknown.
const BILLER_TIMEOUT: Duration = Duration::from_secs(10);

pub struct ElectroCoV1 {
    base_url: String,
    http: reqwest::Client,
}

impl ElectroCoV1 {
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
            std::env::var("ELECTROCO_URL").unwrap_or_else(|_| "http://localhost:9001".into());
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
        BillerError::Unreachable(format!("ElectroCo answered HTTP {http_status}"))
    } else {
        BillerError::BadResponse(format!("ElectroCo HTTP {http_status}: {body}"))
    }
}

fn text(body: &Value, key: &str) -> Option<String> {
    body[key].as_str().map(str::to_owned)
}

fn meter_number(fields: &Value) -> Result<&str, BillerError> {
    fields["meter_number"]
        .as_str()
        .ok_or_else(|| BillerError::BadResponse("meter_number is missing or not text".into()))
}

pub fn inquiry_body(fields: &Value) -> Result<Value, BillerError> {
    Ok(json!({ "meter_number": meter_number(fields)? }))
}

pub fn pay_body(request: &PaymentRequest) -> Result<Value, BillerError> {
    Ok(json!({
        "reference": request.reference,
        "meter_number": meter_number(&request.fields)?,
        "amount": request.bill_amount.to_string(),
    }))
}

pub fn parse_quote(http_status: u16, body: &Value) -> Result<BillQuote, BillerError> {
    match (http_status, body["amount_due"].as_str()) {
        (200, Some(amount_str)) => {
            let bill_amount = Money::from_str(amount_str).map_err(|_| {
                BillerError::BadResponse(format!("invalid amount_due: {amount_str}"))
            })?;
            Ok(BillQuote {
                bill_amount,
                customer_name: text(body, "customer_name"),
            })
        }
        (422, _) => Err(BillerError::BadResponse(format!(
            "{} {}",
            text(body, "error_code").unwrap_or_default(),
            text(body, "message").unwrap_or_default()
        ))),
        _ => Err(unexpected(http_status, body)),
    }
}

pub fn parse_result(
    payment_reference: &str,
    http_status: u16,
    body: &Value,
) -> Result<BillerResult, BillerError> {
    let result = |outcome, response_code, message| BillerResult {
        payment_reference: payment_reference.to_owned(),
        biller_reference: text(body, "electroco_ref"),
        outcome,
        response_code,
        message,
    };
    match (http_status, body["status"].as_str()) {
        (200, Some("PAID")) => Ok(result(BillerOutcome::Success, None, None)),
        (200 | 422, Some("REFUSED")) => Ok(result(
            BillerOutcome::Refused,
            text(body, "error_code"),
            text(body, "message"),
        )),
        (404, Some("NOT_FOUND")) => Ok(result(
            BillerOutcome::Refused,
            Some("NOT_FOUND".into()),
            Some("ElectroCo has no such payment".into()),
        )),
        _ => Err(unexpected(http_status, body)),
    }
}

#[async_trait]
impl BillerAdapter for ElectroCoV1 {
    async fn inquire(&self, fields: &Value) -> Result<BillQuote, BillerError> {
        let (status, body) = self.post("/v1/inquiry", &inquiry_body(fields)?).await?;
        parse_quote(status, &body)
    }

    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError> {
        let (status, body) = self.post("/v1/pay", &pay_body(request)?).await?;
        parse_result(&request.reference, status, &body)
    }

    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError> {
        let (status, body) = self
            .get(&format!("/v1/payments/{payment_reference}"))
            .await?;
        parse_result(payment_reference, status, &body)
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
