//! NetCo adapter (internet, batch CSV over HTTP) — OWNER: Track 1.
//! Contract: docs/contracts/mock-billers.md § "NetCo".
//!
//! NetCo takes payments as a CSV batch. PayLink sends a batch of one line per
//! payment, so the answer is immediate:
//! - `GET  /accounts/{account_number}` → `account_number,amount_due,customer_name`
//! - `POST /batches` (text/csv) `reference,account_number,amount`
//!   → `reference,status,netco_ref,error_code` (`status` = ACCEPTED | REJECTED)
//! - `GET  /batches/{reference}` → same result line, or HTTP 404.

use async_trait::async_trait;
use reqwest::header::CONTENT_TYPE;
use serde_json::Value;
use std::str::FromStr;
use std::time::Duration;

use super::{BillQuote, BillerAdapter, BillerError, BillerOutcome, BillerResult, PaymentRequest};
use crate::shared::money::Money;

const BILLER_TIMEOUT: Duration = Duration::from_secs(10);

pub struct NetCo {
    base_url: String,
    http: reqwest::Client,
}

impl NetCo {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            http: reqwest::Client::builder()
                .timeout(BILLER_TIMEOUT)
                .build()
                .expect("HTTP client"),
        }
    }

    pub fn from_env() -> Self {
        Self::new(std::env::var("NETCO_URL").unwrap_or_else(|_| "http://localhost:9005".into()))
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<(u16, String), BillerError> {
        let response = request.send().await.map_err(transport_error)?;
        let status = response.status().as_u16();
        let text = response.text().await.map_err(transport_error)?;
        Ok((status, text))
    }
}

fn transport_error(e: reqwest::Error) -> BillerError {
    if e.is_timeout() {
        BillerError::Timeout
    } else {
        BillerError::Unreachable(e.to_string())
    }
}

fn account_number(fields: &Value) -> Result<&str, BillerError> {
    fields["account_number"]
        .as_str()
        .filter(|a| !a.is_empty() && !a.contains([',', '\n', '\r']))
        .ok_or_else(|| BillerError::BadResponse("account_number is missing or invalid".into()))
}

/// The one-line CSV batch for a payment (header + line).
pub fn batch_csv(request: &PaymentRequest) -> Result<String, BillerError> {
    Ok(format!(
        "reference,account_number,amount\n{},{},{:.2}\n",
        request.reference,
        account_number(&request.fields)?,
        request.bill_amount
    ))
}

/// The first data line (after the header) split into columns.
fn first_line(body: &str) -> Result<Vec<&str>, BillerError> {
    body.lines()
        .nth(1)
        .map(|line| line.split(',').map(str::trim).collect())
        .ok_or_else(|| BillerError::BadResponse("NetCo sent no data line".into()))
}

fn unexpected(http_status: u16, body: &str) -> BillerError {
    if http_status >= 500 {
        BillerError::Unreachable(format!("NetCo answered HTTP {http_status}"))
    } else {
        BillerError::BadResponse(format!("NetCo HTTP {http_status}: {body}"))
    }
}

fn non_empty(s: Option<&&str>) -> Option<String> {
    s.filter(|v| !v.is_empty()).map(|v| v.to_string())
}

/// `account_number,amount_due,customer_name` (header first) → quote.
pub fn parse_account(http_status: u16, body: &str) -> Result<BillQuote, BillerError> {
    if http_status != 200 {
        return Err(unexpected(http_status, body));
    }
    let cols = first_line(body)?;
    Ok(BillQuote {
        bill_amount: money(cols.get(1).copied().unwrap_or_default())?,
        customer_name: non_empty(cols.get(2)),
    })
}

/// `reference,status,netco_ref,error_code` (header first) → common result.
pub fn parse_batch_result(
    payment_reference: &str,
    http_status: u16,
    body: &str,
) -> Result<BillerResult, BillerError> {
    let result = |outcome, biller_reference, response_code, message| BillerResult {
        payment_reference: payment_reference.to_owned(),
        biller_reference,
        outcome,
        response_code,
        message,
    };
    match http_status {
        200 => {}
        404 => {
            return Ok(result(
                BillerOutcome::Refused,
                None,
                Some("NOT_FOUND".into()),
                Some("NetCo has no such payment".into()),
            ));
        }
        _ => return Err(unexpected(http_status, body)),
    }
    let cols = first_line(body)?;
    if cols.first() != Some(&payment_reference) {
        return Err(BillerError::BadResponse(format!(
            "NetCo answered for another payment: {body}"
        )));
    }
    match cols.get(1).copied() {
        Some("ACCEPTED") => Ok(result(
            BillerOutcome::Success,
            non_empty(cols.get(2)),
            None,
            None,
        )),
        Some("REJECTED") => {
            let code = non_empty(cols.get(3));
            Ok(result(
                BillerOutcome::Refused,
                None,
                code.clone(),
                Some(format!(
                    "NetCo rejected the payment ({})",
                    code.unwrap_or_default()
                )),
            ))
        }
        _ => Err(BillerError::BadResponse(format!(
            "unknown NetCo status: {body}"
        ))),
    }
}

#[async_trait]
impl BillerAdapter for NetCo {
    async fn inquire(&self, fields: &Value) -> Result<BillQuote, BillerError> {
        let url = format!("{}/accounts/{}", self.base_url, account_number(fields)?);
        let (status, body) = self.send(self.http.get(url)).await?;
        parse_account(status, &body)
    }

    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError> {
        let req = self
            .http
            .post(format!("{}/batches", self.base_url))
            .header(CONTENT_TYPE, "text/csv")
            .body(batch_csv(request)?);
        let (status, body) = self.send(req).await?;
        parse_batch_result(&request.reference, status, &body)
    }

    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError> {
        let url = format!("{}/batches/{payment_reference}", self.base_url);
        let (status, body) = self.send(self.http.get(url)).await?;
        parse_batch_result(payment_reference, status, &body)
    }
}

fn money(s: &str) -> Result<Money, BillerError> {
    Money::from_str(s.trim()).map_err(|_| BillerError::BadResponse(format!("invalid amount: {s}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::money::dec;
    use serde_json::json;

    fn request() -> PaymentRequest {
        PaymentRequest {
            reference: "PAY-1".into(),
            fields: json!({"account_number": "NET-42"}),
            bill_amount: dec!(250.00),
        }
    }

    #[test]
    fn batch_has_a_header_and_one_line_in_pounds() {
        assert_eq!(
            batch_csv(&request()).unwrap(),
            "reference,account_number,amount\nPAY-1,NET-42,250.00\n"
        );
    }

    #[test]
    fn an_account_with_a_comma_cannot_break_the_csv() {
        let bad = PaymentRequest {
            fields: json!({"account_number": "NET,42"}),
            ..request()
        };
        assert!(batch_csv(&bad).is_err());
    }

    #[test]
    fn account_lookup_gives_the_amount_due() {
        let quote = parse_account(
            200,
            "account_number,amount_due,customer_name\nNET-42,250.00,Mona Ali\n",
        )
        .unwrap();
        assert_eq!(quote.bill_amount, dec!(250.00));
        assert_eq!(quote.customer_name.as_deref(), Some("Mona Ali"));
        assert!(parse_account(404, "").is_err());
    }

    #[test]
    fn accepted_line_is_success_and_rejected_line_is_refused() {
        let ok = parse_batch_result(
            "PAY-1",
            200,
            "reference,status,netco_ref,error_code\nPAY-1,ACCEPTED,NC-9,\n",
        )
        .unwrap();
        assert_eq!(ok.outcome, BillerOutcome::Success);
        assert_eq!(ok.biller_reference.as_deref(), Some("NC-9"));

        let no = parse_batch_result(
            "PAY-1",
            200,
            "reference,status,netco_ref,error_code\nPAY-1,REJECTED,,ACCOUNT_CLOSED\n",
        )
        .unwrap();
        assert_eq!(no.outcome, BillerOutcome::Refused);
        assert_eq!(no.response_code.as_deref(), Some("ACCOUNT_CLOSED"));
    }

    #[test]
    fn unknown_batch_is_refused_and_a_server_error_is_unreachable() {
        let missing = parse_batch_result("PAY-1", 404, "").unwrap();
        assert_eq!(missing.outcome, BillerOutcome::Refused);
        assert!(matches!(
            parse_batch_result("PAY-1", 500, ""),
            Err(BillerError::Unreachable(_))
        ));
    }

    #[test]
    fn a_line_for_another_payment_is_rejected() {
        let wrong = "reference,status,netco_ref,error_code\nPAY-2,ACCEPTED,NC-9,\n";
        assert!(parse_batch_result("PAY-1", 200, wrong).is_err());
    }
}
