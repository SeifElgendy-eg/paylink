//! AquaCo SOAP/XML adapter (water) — OWNER: Track 3.
//! Contract: docs/contracts/mock-billers.md § "AquaCo".

use async_trait::async_trait;
use quick_xml::Reader;
use quick_xml::events::Event;
use reqwest::header::CONTENT_TYPE;
use serde_json::Value;
use std::str::FromStr;
use std::time::Duration;

use super::{BillQuote, BillerAdapter, BillerError, BillerOutcome, BillerResult, PaymentRequest};
use crate::shared::money::Money;

const BILLER_TIMEOUT: Duration = Duration::from_secs(10);
const SOAP_NS: &str = "http://schemas.xmlsoap.org/soap/envelope/";
const AQ_NS: &str = "http://aquaco.example/billing";

pub struct AquaCo {
    base_url: String,
    http: reqwest::Client,
}

impl AquaCo {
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
            std::env::var("AQUACO_URL").unwrap_or_else(|_| "http://localhost:9002".into());
        Self::new(base_url)
    }

    async fn soap(&self, action: &str, envelope: String) -> Result<(u16, String), BillerError> {
        let response = self
            .http
            .post(format!("{}/soap", self.base_url))
            .header(CONTENT_TYPE, "text/xml")
            .header("SOAPAction", action)
            .body(envelope)
            .send()
            .await
            .map_err(transport_error)?;
        let status = response.status().as_u16();
        let body = response.text().await.map_err(transport_error)?;
        Ok((status, body))
    }
}

fn transport_error(e: reqwest::Error) -> BillerError {
    if e.is_timeout() {
        BillerError::Timeout
    } else {
        BillerError::Unreachable(e.to_string())
    }
}

fn unexpected(http_status: u16, body: &str) -> BillerError {
    if http_status >= 500 {
        BillerError::Unreachable(format!("AquaCo answered HTTP {http_status}"))
    } else {
        BillerError::BadResponse(format!("AquaCo HTTP {http_status}: {body}"))
    }
}

fn account_number(fields: &Value) -> Result<&str, BillerError> {
    fields["account_number"]
        .as_str()
        .ok_or_else(|| BillerError::BadResponse("account_number is missing or not text".into()))
}

fn wrap_envelope(body_xml: &str) -> String {
    format!(
        r#"<soap:Envelope xmlns:soap="{SOAP_NS}" xmlns:aq="{AQ_NS}"><soap:Body>{body_xml}</soap:Body></soap:Envelope>"#
    )
}

pub fn inquiry_envelope(fields: &Value) -> Result<String, BillerError> {
    let account = account_number(fields)?;
    Ok(wrap_envelope(&format!(
        "<aq:InquiryRequest><aq:AccountNumber>{account}</aq:AccountNumber></aq:InquiryRequest>"
    )))
}

pub fn pay_envelope(request: &PaymentRequest) -> Result<String, BillerError> {
    let account = account_number(&request.fields)?;
    Ok(wrap_envelope(&format!(
        "<aq:PayRequest><aq:Reference>{}</aq:Reference><aq:AccountNumber>{account}</aq:AccountNumber><aq:Amount>{}</aq:Amount></aq:PayRequest>",
        request.reference, request.bill_amount
    )))
}

pub fn status_envelope(payment_reference: &str) -> String {
    wrap_envelope(&format!(
        "<aq:StatusRequest><aq:Reference>{payment_reference}</aq:Reference></aq:StatusRequest>"
    ))
}

/// Extracts the text inside the first matching XML tag (e.g. `"aq:Status"`).
fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut inside = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == tag => inside = true,
            Ok(Event::Text(e)) if inside => {
                let text: &str = e.as_ref();
                return Some(text.trim().to_owned());
            }
            Ok(Event::End(e)) if e.name().as_ref() == tag => inside = false,
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

fn has_tag(xml: &str, tag: &str) -> bool {
    let mut reader = Reader::from_str(xml);

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == tag => return true,
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

pub fn parse_inquiry(http_status: u16, xml: &str) -> Result<BillQuote, BillerError> {
    if has_tag(xml, "soap:Fault") {
        let code = xml_tag(xml, "aq:ErrorCode").unwrap_or_default();
        let msg = xml_tag(xml, "faultstring").unwrap_or_default();
        return Err(BillerError::BadResponse(format!("{code} {msg}")));
    }
    if http_status == 200
        && let Some(amount_str) = xml_tag(xml, "aq:AmountDue")
    {
        let bill_amount = Money::from_str(&amount_str)
            .map_err(|_| BillerError::BadResponse(format!("invalid AmountDue: {amount_str}")))?;
        return Ok(BillQuote {
            bill_amount,
            customer_name: xml_tag(xml, "aq:CustomerName"),
        });
    }
    Err(unexpected(http_status, xml))
}

pub fn parse_pay(
    payment_reference: &str,
    http_status: u16,
    xml: &str,
) -> Result<BillerResult, BillerError> {
    if has_tag(xml, "soap:Fault") {
        return Ok(BillerResult {
            payment_reference: payment_reference.to_owned(),
            biller_reference: None,
            outcome: BillerOutcome::Refused,
            response_code: xml_tag(xml, "aq:ErrorCode"),
            message: xml_tag(xml, "faultstring"),
        });
    }
    if http_status == 200 && xml_tag(xml, "aq:Status").as_deref() == Some("PAID") {
        return Ok(BillerResult {
            payment_reference: payment_reference.to_owned(),
            biller_reference: xml_tag(xml, "aq:ConfirmationNumber"),
            outcome: BillerOutcome::Success,
            response_code: None,
            message: None,
        });
    }
    Err(unexpected(http_status, xml))
}

pub fn parse_status(
    payment_reference: &str,
    http_status: u16,
    xml: &str,
) -> Result<BillerResult, BillerError> {
    if http_status == 200 {
        match xml_tag(xml, "aq:Status").as_deref() {
            Some("PAID") => {
                return Ok(BillerResult {
                    payment_reference: payment_reference.to_owned(),
                    biller_reference: xml_tag(xml, "aq:ConfirmationNumber"),
                    outcome: BillerOutcome::Success,
                    response_code: None,
                    message: None,
                });
            }
            Some("FAILED") => {
                return Ok(BillerResult {
                    payment_reference: payment_reference.to_owned(),
                    biller_reference: None,
                    outcome: BillerOutcome::Refused,
                    response_code: xml_tag(xml, "aq:ErrorCode"),
                    message: None,
                });
            }
            Some("NOT_FOUND") => {
                return Ok(BillerResult {
                    payment_reference: payment_reference.to_owned(),
                    biller_reference: None,
                    outcome: BillerOutcome::Refused,
                    response_code: Some("NOT_FOUND".into()),
                    message: Some("AquaCo has no such payment".into()),
                });
            }
            _ => {}
        }
    }
    Err(unexpected(http_status, xml))
}

#[async_trait]
impl BillerAdapter for AquaCo {
    async fn inquire(&self, fields: &Value) -> Result<BillQuote, BillerError> {
        let (status, xml) = self.soap("Inquiry", inquiry_envelope(fields)?).await?;
        parse_inquiry(status, &xml)
    }

    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError> {
        let (status, xml) = self.soap("Pay", pay_envelope(request)?).await?;
        parse_pay(&request.reference, status, &xml)
    }

    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError> {
        let (status, xml) = self
            .soap("Status", status_envelope(payment_reference))
            .await?;
        parse_status(payment_reference, status, &xml)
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
            reference: "PAY-20261218-0002".into(),
            fields: json!({"account_number": "W-1001"}),
            bill_amount: dec!(120.00),
        }
    }

    #[test]
    fn envelopes_use_exact_soap_and_aq_prefixes() {
        let inq = inquiry_envelope(&json!({"account_number": "W-1001"})).unwrap();
        assert!(inq.contains("<soap:Envelope"));
        assert!(inq.contains(
            "<aq:InquiryRequest><aq:AccountNumber>W-1001</aq:AccountNumber></aq:InquiryRequest>"
        ));

        let pay = pay_envelope(&sample_request()).unwrap();
        assert!(pay.contains("<aq:PayRequest>"));
        assert!(pay.contains("<aq:Reference>PAY-20261218-0002</aq:Reference>"));
        assert!(pay.contains("<aq:AccountNumber>W-1001</aq:AccountNumber>"));
        assert!(pay.contains("<aq:Amount>120.00</aq:Amount>"));

        let status = status_envelope("PAY-20261218-0002");
        assert!(status.contains(
            "<aq:StatusRequest><aq:Reference>PAY-20261218-0002</aq:Reference></aq:StatusRequest>"
        ));
    }

    #[test]
    fn parse_inquiry_reads_amount_and_customer_or_fault() {
        let ok_xml = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing">
            <soap:Body><aq:InquiryResponse>
                <aq:AccountNumber>W-1001</aq:AccountNumber>
                <aq:CustomerName>Mona Hassan</aq:CustomerName>
                <aq:AmountDue>120.00</aq:AmountDue>
            </aq:InquiryResponse></soap:Body></soap:Envelope>"#;
        let quote = parse_inquiry(200, ok_xml).unwrap();
        assert_eq!(quote.bill_amount, dec!(120.00));
        assert_eq!(quote.customer_name.as_deref(), Some("Mona Hassan"));

        let fault_xml = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing">
            <soap:Body><soap:Fault>
                <faultcode>soap:Client</faultcode>
                <faultstring>Account suspended</faultstring>
                <detail><aq:ErrorCode>AQ-101</aq:ErrorCode></detail>
            </soap:Fault></soap:Body></soap:Envelope>"#;
        match parse_inquiry(500, fault_xml) {
            Err(BillerError::BadResponse(msg)) => assert_eq!(msg, "AQ-101 Account suspended"),
            other => panic!("expected BadResponse, got {other:?}"),
        }
    }

    #[test]
    fn parse_pay_maps_paid_and_soap_fault() {
        let paid_xml = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing">
            <soap:Body><aq:PayResponse>
                <aq:Reference>PAY-2</aq:Reference>
                <aq:Status>PAID</aq:Status>
                <aq:ConfirmationNumber>AQ-5521</aq:ConfirmationNumber>
            </aq:PayResponse></soap:Body></soap:Envelope>"#;
        let res = parse_pay("PAY-2", 200, paid_xml).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Success);
        assert_eq!(res.biller_reference.as_deref(), Some("AQ-5521"));
        assert_eq!(res.response_code, None);

        let fault_xml = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing">
            <soap:Body><soap:Fault>
                <faultcode>soap:Client</faultcode>
                <faultstring>Amount exceeds bill balance</faultstring>
                <detail><aq:ErrorCode>AQ-102</aq:ErrorCode></detail>
            </soap:Fault></soap:Body></soap:Envelope>"#;
        let res = parse_pay("PAY-2", 500, fault_xml).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Refused);
        assert_eq!(res.response_code.as_deref(), Some("AQ-102"));
        assert_eq!(res.message.as_deref(), Some("Amount exceeds bill balance"));
    }

    #[test]
    fn parse_status_maps_paid_failed_and_not_found() {
        let failed_xml = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing">
            <soap:Body><aq:StatusResponse>
                <aq:Reference>PAY-2</aq:Reference>
                <aq:Status>FAILED</aq:Status>
                <aq:ErrorCode>AQ-102</aq:ErrorCode>
            </aq:StatusResponse></soap:Body></soap:Envelope>"#;
        let res = parse_status("PAY-2", 200, failed_xml).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Refused);
        assert_eq!(res.response_code.as_deref(), Some("AQ-102"));

        let not_found_xml = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing">
            <soap:Body><aq:StatusResponse>
                <aq:Reference>PAY-2</aq:Reference>
                <aq:Status>NOT_FOUND</aq:Status>
            </aq:StatusResponse></soap:Body></soap:Envelope>"#;
        let res = parse_status("PAY-2", 200, not_found_xml).unwrap();
        assert_eq!(res.outcome, BillerOutcome::Refused);
        assert_eq!(res.response_code.as_deref(), Some("NOT_FOUND"));
    }
}
