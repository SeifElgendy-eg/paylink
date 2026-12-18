//! AquaCo mock biller (SOAP 1.1 / XML over HTTP).
//! Contract: docs/contracts/mock-billers.md

use axum::Router;

#[derive(Clone, Default)]
pub struct AppState {}

pub fn app(_state: AppState) -> Router {
    Router::new()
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
