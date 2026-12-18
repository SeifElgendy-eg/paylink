//! AquaCo SOAP/XML adapter (water) — OWNER: Track 3.
//! Contract: docs/contracts/mock-billers.md § "AquaCo".

use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;

use super::{BillQuote, BillerAdapter, BillerError, BillerResult, PaymentRequest};

const BILLER_TIMEOUT: Duration = Duration::from_secs(10);

pub struct AquaCo {
    _base_url: String,
    _http: reqwest::Client,
}

impl AquaCo {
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
            std::env::var("AQUACO_URL").unwrap_or_else(|_| "http://localhost:9002".into());
        Self::new(base_url)
    }
}

pub fn inquiry_envelope(_fields: &Value) -> Result<String, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn pay_envelope(_request: &PaymentRequest) -> Result<String, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn status_envelope(_payment_reference: &str) -> String {
    todo!("Track 3: TDD this")
}

pub fn parse_inquiry(_http_status: u16, _xml: &str) -> Result<BillQuote, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn parse_pay(
    _payment_reference: &str,
    _http_status: u16,
    _xml: &str,
) -> Result<BillerResult, BillerError> {
    todo!("Track 3: TDD this")
}

pub fn parse_status(
    _payment_reference: &str,
    _http_status: u16,
    _xml: &str,
) -> Result<BillerResult, BillerError> {
    todo!("Track 3: TDD this")
}

#[async_trait]
impl BillerAdapter for AquaCo {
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
            reference: "PAY-20261218-0002".into(),
            fields: json!({"account_number": "W-1001"}),
            bill_amount: dec!(120.00),
        }
    }

    #[test]
    fn envelopes_use_exact_soap_and_aq_prefixes() {
        let inq = inquiry_envelope(&json!({"account_number": "W-1001"})).unwrap();
        assert!(inq.contains("<soap:Envelope"));
        assert!(inq.contains("<aq:InquiryRequest><aq:AccountNumber>W-1001</aq:AccountNumber></aq:InquiryRequest>"));

        let pay = pay_envelope(&sample_request()).unwrap();
        assert!(pay.contains("<aq:PayRequest>"));
        assert!(pay.contains("<aq:Reference>PAY-20261218-0002</aq:Reference>"));
        assert!(pay.contains("<aq:AccountNumber>W-1001</aq:AccountNumber>"));
        assert!(pay.contains("<aq:Amount>120.00</aq:Amount>"));

        let status = status_envelope("PAY-20261218-0002");
        assert!(status.contains("<aq:StatusRequest><aq:Reference>PAY-20261218-0002</aq:Reference></aq:StatusRequest>"));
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