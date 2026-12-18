//! FR-8 / FR-9..12: POST /payments/inquiry and POST /payments, wired to the
//! real wallet, fees, fraud rules and biller adapter.

mod common;

use std::sync::OnceLock;

use axum::routing::post;
use axum::{Json, Router};
use common::*;
use paylink::biller_catalog::seed_demo;
use paylink::shared::money::dec;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// A stand-in ElectroCo for this test binary: every meter owes 350.00 and
/// every payment is PAID. Started once on its own thread and runtime, so it
/// outlives each test's runtime. Only this file sets ELECTROCO_URL.
fn fake_electroco() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async move {
                let app = Router::new()
                    .route(
                        "/v1/inquiry",
                        post(|| async {
                            Json(json!({"amount_due": "350.00", "customer_name": "Test Customer"}))
                        }),
                    )
                    .route(
                        "/v1/pay",
                        post(|Json(body): Json<Value>| async move {
                            Json(json!({
                                "status": "PAID",
                                "reference": body["reference"],
                                "electroco_ref": "EC-TEST-1"
                            }))
                        }),
                    );
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        // SAFETY: set once, before any test in this binary builds an adapter.
        unsafe { std::env::set_var("ELECTROCO_URL", url) };
    });
}

async fn electricity_service(pool: &PgPool) -> Uuid {
    seed_demo(pool).await.unwrap();
    sqlx::query_scalar(
        "SELECT s.id FROM biller_services s JOIN billers b ON b.id = s.biller_id
         WHERE b.code = 'ELECTROCO'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

fn pay_request(
    token: Option<&str>,
    key: Option<&str>,
    body: Value,
) -> axum::http::Request<axum::body::Body> {
    let mut request = json_request("POST", "/payments", token, Some(body));
    if let Some(key) = key {
        request
            .headers_mut()
            .insert("idempotency-key", key.parse().unwrap());
    }
    request
}

#[sqlx::test]
async fn inquiry_returns_the_bill_fee_and_total(pool: PgPool) {
    fake_electroco();
    let service = electricity_service(&pool).await;
    let app = app(pool);
    let (_, token) = register_customer(&app, "01011111111").await;

    let (status, body) = send(
        &app,
        json_request(
            "POST",
            "/payments/inquiry",
            Some(&token),
            Some(json!({"biller_service_id": service, "fields": {"meter_number": "12345678"}})),
        ),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["bill_amount"], "350.00");
    assert_eq!(body["service_fee"], "2.50");
    assert_eq!(body["total_amount"], "352.50");
}

#[sqlx::test]
async fn customer_pays_a_bill_and_a_retry_returns_the_same_payment(pool: PgPool) {
    fake_electroco();
    let service = electricity_service(&pool).await;
    let app = app(pool.clone());
    let (customer, token) = register_customer(&app, "01022222222").await;
    seed_top_up(&pool, customer, dec!(1000.00)).await;
    let body = json!({
        "biller_service_id": service,
        "bill_amount": "350.00",
        "fields": {"meter_number": "12345678"}
    });

    let (status, first) = send(&app, pay_request(Some(&token), Some("pay-1"), body.clone())).await;
    assert_eq!(status, 201, "{first}");
    assert_eq!(first["status"], "COMPLETED");
    assert_eq!(first["total_amount"], "352.50");

    let (status, again) = send(&app, pay_request(Some(&token), Some("pay-1"), body)).await;
    assert_eq!(status, 201, "{again}");
    assert_eq!(
        again["reference"], first["reference"],
        "same key, same payment"
    );

    let (_, wallet) = send(&app, json_request("GET", "/wallets/me", Some(&token), None)).await;
    assert_eq!(wallet["available_balance"], "647.50", "charged once");
}

#[sqlx::test]
async fn paying_needs_a_login_and_an_idempotency_key(pool: PgPool) {
    let service = electricity_service(&pool).await;
    let app = app(pool);
    let (_, token) = register_customer(&app, "01033333333").await;
    let body = json!({"biller_service_id": service, "bill_amount": "350.00", "fields": {"meter_number": "1"}});

    let (status, _) = send(&app, pay_request(None, Some("k"), body.clone())).await;
    assert_eq!(status, 401);
    let (status, _) = send(&app, pay_request(Some(&token), None, body)).await;
    assert_eq!(status, 400);
}

#[sqlx::test]
async fn a_payment_over_the_daily_limit_is_rejected_with_a_reason(pool: PgPool) {
    fake_electroco();
    let service = electricity_service(&pool).await;
    let app = app(pool.clone());
    let (customer, token) = register_customer(&app, "01044444444").await;
    seed_top_up(&pool, customer, dec!(9000.00)).await;

    let body = json!({
        "biller_service_id": service,
        "bill_amount": "5500.00",
        "fields": {"meter_number": "12345678"}
    });
    let (status, response) = send(&app, pay_request(Some(&token), Some("big"), body)).await;
    assert_eq!(status, 422, "{response}");
    assert!(response.to_string().contains("daily limit"), "{response}");

    let (_, wallet) = send(&app, json_request("GET", "/wallets/me", Some(&token), None)).await;
    assert_eq!(wallet["available_balance"], "9000.00", "nothing held");
}

#[sqlx::test]
async fn an_unknown_service_is_404(pool: PgPool) {
    let app = app(pool);
    let (_, token) = register_customer(&app, "01055555555").await;
    let body = json!({"biller_service_id": Uuid::new_v4(), "bill_amount": "50.00", "fields": {}});
    let (status, _) = send(&app, pay_request(Some(&token), Some("x"), body)).await;
    assert_eq!(status, 404);
}
