//! AquaCo mock biller (SOAP 1.1 / XML over HTTP).
//! Contract: docs/contracts/mock-billers.md

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use rust_decimal::Decimal;
use serde::Deserialize;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CUSTOMER: &str = "Mona Hassan";
const AMOUNT_DUE: &str = "120.00";

/// Pay outcome remembered for the Status action: `Ok(confirmation)` or `Err(error code)`.
type Outcome = Result<String, &'static str>;

#[derive(Clone, Default)]
pub struct AppState {
    payments: Arc<Mutex<HashMap<String, Outcome>>>,
    counter: Arc<AtomicU64>,
}

#[derive(Deserialize)]
struct Faults {
    delay_ms: Option<u64>,
    #[serde(default)]
    force_fail: bool,
}

pub fn app(state: AppState) -> Router {
    Router::new()
        .route(
            "/health",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/json")],
                    r#"{"status":"ok"}"#,
                )
            }),
        )
        .route("/soap", post(soap))
        .with_state(state)
}

async fn soap(
    State(state): State<AppState>,
    Query(f): Query<Faults>,
    headers: HeaderMap,
    body: String,
) -> Response {
    if let Some(ms) = f.delay_ms {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
    let action = headers
        .get("soapaction")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .trim_matches('"');
    let field = |name| tag(&body, name).unwrap_or_default();

    match action {
        "Inquiry" if f.force_fail => fault("AQ-101", "Account suspended"),
        "Inquiry" => ok(&format!(
            "<aq:InquiryResponse><aq:AccountNumber>{}</aq:AccountNumber><aq:CustomerName>{CUSTOMER}</aq:CustomerName><aq:AmountDue>{AMOUNT_DUE}</aq:AmountDue></aq:InquiryResponse>",
            escape(&field("AccountNumber"))
        )),
        "Pay" => {
            let reference = field("Reference");
            let outcome = match Decimal::from_str(&field("Amount")) {
                _ if f.force_fail => Err("AQ-101"),
                Ok(amount) if amount <= Decimal::from_str(AMOUNT_DUE).unwrap() => {
                    let n = state.counter.fetch_add(1, Ordering::Relaxed);
                    Ok(format!("AQ-{n:04}"))
                }
                Ok(_) => Err("AQ-102"),
                Err(_) => Err("AQ-100"),
            };
            state
                .payments
                .lock()
                .unwrap()
                .insert(reference.clone(), outcome.clone());
            match outcome {
                Ok(confirmation) => ok(&format!(
                    "<aq:PayResponse><aq:Reference>{}</aq:Reference><aq:Status>PAID</aq:Status><aq:ConfirmationNumber>{confirmation}</aq:ConfirmationNumber></aq:PayResponse>",
                    escape(&reference)
                )),
                Err(code) => fault(code, fault_text(code)),
            }
        }
        "Status" => {
            let reference = field("Reference");
            let status = match state.payments.lock().unwrap().get(&reference) {
                None => "<aq:Status>NOT_FOUND</aq:Status>".to_owned(),
                Some(Ok(_)) => "<aq:Status>PAID</aq:Status>".to_owned(),
                Some(Err(code)) => {
                    format!("<aq:Status>FAILED</aq:Status><aq:ErrorCode>{code}</aq:ErrorCode>")
                }
            };
            ok(&format!(
                "<aq:StatusResponse><aq:Reference>{}</aq:Reference>{status}</aq:StatusResponse>",
                escape(&reference)
            ))
        }
        _ => fault("AQ-100", "Unknown SOAPAction"),
    }
}

fn fault_text(code: &str) -> &'static str {
    match code {
        "AQ-101" => "Account suspended",
        "AQ-102" => "Amount exceeds bill balance",
        _ => "Invalid request",
    }
}

fn envelope(status: StatusCode, inner: &str) -> Response {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing"><soap:Body>{inner}</soap:Body></soap:Envelope>"#
    );
    (
        status,
        [(header::CONTENT_TYPE, "text/xml; charset=utf-8")],
        xml,
    )
        .into_response()
}

fn ok(inner: &str) -> Response {
    envelope(StatusCode::OK, inner)
}

/// SOAP 1.1 faults travel with HTTP 500.
fn fault(code: &str, text: &str) -> Response {
    envelope(
        StatusCode::INTERNAL_SERVER_ERROR,
        &format!(
            "<soap:Fault><faultcode>soap:Client</faultcode><faultstring>{text}</faultstring><detail><aq:ErrorCode>{code}</aq:ErrorCode></detail></soap:Fault>"
        ),
    )
}

/// Text of the first `<aq:name>` element, unescaped.
// shortcut: string search, not a real XML parser; fine for the fixed envelopes in the contract.
fn tag(xml: &str, name: &str) -> Option<String> {
    let open = format!("<aq:{name}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&format!("</aq:{name}>"))?;
    Some(
        xml[start..end]
            .trim()
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[tokio::main]
async fn main() {
    let port = std::env::var("PORT").unwrap_or_else(|_| "9002".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .expect("bind port");
    axum::serve(listener, app(AppState::default()))
        .await
        .expect("server");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn envelope(inner: &str) -> String {
        format!(
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" xmlns:aq="http://aquaco.example/billing"><soap:Body>{inner}</soap:Body></soap:Envelope>"#
        )
    }

    async fn soap(app: &Router, uri: &str, action: &str, inner: &str) -> (StatusCode, String) {
        let req = Request::post(uri)
            .header("content-type", "text/xml")
            .header("soapaction", action)
            .body(Body::from(envelope(inner)))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    fn pay(reference: &str, amount: &str) -> String {
        format!(
            "<aq:PayRequest><aq:Reference>{reference}</aq:Reference><aq:AccountNumber>W-1001</aq:AccountNumber><aq:Amount>{amount}</aq:Amount></aq:PayRequest>"
        )
    }

    fn status_of(reference: &str) -> String {
        format!("<aq:StatusRequest><aq:Reference>{reference}</aq:Reference></aq:StatusRequest>")
    }

    fn mock() -> Router {
        app(AppState::default())
    }

    #[tokio::test]
    async fn inquiry_returns_amount_due_in_soap_envelope() {
        let (status, xml) = soap(
            &mock(),
            "/soap",
            "Inquiry",
            "<aq:InquiryRequest><aq:AccountNumber>W-1001</aq:AccountNumber></aq:InquiryRequest>",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(xml.contains("<soap:Envelope"));
        assert!(xml.contains("<aq:InquiryResponse>"));
        assert!(xml.contains("<aq:AccountNumber>W-1001</aq:AccountNumber>"));
        assert!(xml.contains("<aq:AmountDue>120.00</aq:AmountDue>"));
        assert!(xml.contains("<aq:CustomerName>"));
    }

    #[tokio::test]
    async fn pay_succeeds_and_status_says_paid() {
        let app = mock();
        let (status, xml) = soap(&app, "/soap", "Pay", &pay("PAY-1", "120.00")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(xml.contains("<aq:PayResponse>"));
        assert!(xml.contains("<aq:Reference>PAY-1</aq:Reference>"));
        assert!(xml.contains("<aq:Status>PAID</aq:Status>"));
        assert!(xml.contains("<aq:ConfirmationNumber>AQ-"));

        let (status, xml) = soap(&app, "/soap", "Status", &status_of("PAY-1")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(xml.contains("<aq:Status>PAID</aq:Status>"));
    }

    // User story FR-15: AquaCo refuses a payment above the bill with an error code.
    #[tokio::test]
    async fn pay_above_bill_is_a_soap_fault_with_error_code() {
        let app = mock();
        let (status, xml) = soap(&app, "/soap", "Pay", &pay("PAY-2", "150.00")).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(xml.contains("<soap:Fault>"));
        assert!(xml.contains("<faultcode>soap:Client</faultcode>"));
        assert!(xml.contains("<faultstring>Amount exceeds bill balance</faultstring>"));
        assert!(xml.contains("<aq:ErrorCode>AQ-102</aq:ErrorCode>"));

        let (_, xml) = soap(&app, "/soap", "Status", &status_of("PAY-2")).await;
        assert!(xml.contains("<aq:Status>FAILED</aq:Status>"));
        assert!(xml.contains("<aq:ErrorCode>AQ-102</aq:ErrorCode>"));
    }

    #[tokio::test]
    async fn force_fail_is_a_soap_fault() {
        let (status, xml) = soap(
            &mock(),
            "/soap?force_fail=true",
            "Pay",
            &pay("PAY-3", "120.00"),
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(xml.contains("<aq:ErrorCode>AQ-101</aq:ErrorCode>"));
        assert!(xml.contains("<faultstring>Account suspended</faultstring>"));
    }

    #[tokio::test]
    async fn status_of_unknown_payment_is_not_found() {
        let (status, xml) = soap(&mock(), "/soap", "Status", &status_of("NOPE")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(xml.contains("<aq:Status>NOT_FOUND</aq:Status>"));
        assert!(!xml.contains("ErrorCode"));
    }

    // SOAP 1.1 clients usually send the action quoted.
    #[tokio::test]
    async fn quoted_soap_action_is_accepted() {
        let (status, _) = soap(&mock(), "/soap", "\"Pay\"", &pay("PAY-4", "100.00")).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn unknown_action_is_a_fault() {
        let (status, xml) = soap(&mock(), "/soap", "Explode", "<aq:X/>").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(xml.contains("<soap:Fault>"));
    }

    #[tokio::test]
    async fn echoed_values_are_xml_escaped() {
        let (_, xml) = soap(&mock(), "/soap", "Pay", &pay("A&amp;B", "1.00")).await;
        assert!(xml.contains("<aq:Reference>A&amp;B</aq:Reference>"));
    }

    #[tokio::test(start_paused = true)]
    async fn delay_ms_waits_before_answering() {
        let start = tokio::time::Instant::now();
        let (status, _) = soap(
            &mock(),
            "/soap?delay_ms=3000",
            "Pay",
            &pay("PAY-5", "120.00"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(start.elapsed() >= std::time::Duration::from_millis(3000));
    }

    #[tokio::test]
    async fn health_is_ok() {
        let req = Request::get("/health").body(Body::empty()).unwrap();
        let res = mock().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }
}
