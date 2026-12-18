//! FR-14: POST /callbacks/topupnet settles an async TopUpNet payment (a
//! duplicate callback is ignored, hard case #6).
//! FR-13: the background re-query pass resolves Unknown payments, each with
//! its own biller's adapter.

mod common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use axum::extract::Path;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Duration;
use common::*;
use paylink::biller_catalog::seed_demo;
use paylink::payment_processing::jobs::run_requery_pass;
use paylink::shared::clock::FixedClock;
use paylink::shared::events::InMemoryPublisher;
use paylink::shared::money::dec;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Phone number the fake TopUpNet answers `503` for (payment goes Unknown).
const TOPUP_DOWN_PHONE: &str = "01000000009";
/// Meter number the fake ElectroCo answers `503` for (payment goes Unknown).
const ELECTRO_DOWN_METER: &str = "99999999";

/// References each fake biller has received. A status query for a reference
/// the biller never got answers NOT_FOUND, so asking the wrong biller shows up.
fn seen() -> &'static Mutex<(HashSet<String>, HashSet<String>)> {
    static SEEN: OnceLock<Mutex<(HashSet<String>, HashSet<String>)>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// A stand-in TopUpNet + ElectroCo for this test binary, started once on its
/// own thread and runtime. Only this file sets TOPUPNET_URL / ELECTROCO_URL.
fn fake_billers() {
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
                        "/topups",
                        post(|Json(body): Json<Value>| async move {
                            let reference = body["reference"].as_str().unwrap().to_owned();
                            seen().lock().unwrap().0.insert(reference);
                            if body["phone_number"] == TOPUP_DOWN_PHONE {
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                            }
                            (
                                StatusCode::ACCEPTED,
                                Json(json!({"transaction_id": "TN-TEST-1", "status": "ACCEPTED"})),
                            )
                        }),
                    )
                    .route(
                        "/topups/{reference}",
                        get(|Path(reference): Path<String>| async move {
                            if seen().lock().unwrap().0.contains(&reference) {
                                (
                                    StatusCode::OK,
                                    Json(json!({"reference": reference, "transaction_id": "TN-TEST-1",
                                                "status": "success", "error_code": null})),
                                )
                            } else {
                                (StatusCode::NOT_FOUND, Json(json!({"status": "NOT_FOUND"})))
                            }
                        }),
                    )
                    .route(
                        "/v1/pay",
                        post(|Json(body): Json<Value>| async move {
                            let reference = body["reference"].as_str().unwrap().to_owned();
                            seen().lock().unwrap().1.insert(reference.clone());
                            if body["meter_number"] == ELECTRO_DOWN_METER {
                                return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                            }
                            (
                                StatusCode::OK,
                                Json(json!({"status": "PAID", "reference": reference,
                                            "electroco_ref": "EC-TEST-1"})),
                            )
                        }),
                    )
                    .route(
                        "/v1/payments/{reference}",
                        get(|Path(reference): Path<String>| async move {
                            if seen().lock().unwrap().1.contains(&reference) {
                                (
                                    StatusCode::OK,
                                    Json(json!({"reference": reference, "status": "PAID",
                                                "electroco_ref": "EC-TEST-1"})),
                                )
                            } else {
                                (
                                    StatusCode::NOT_FOUND,
                                    Json(json!({"reference": reference, "status": "NOT_FOUND"})),
                                )
                            }
                        }),
                    );
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        // SAFETY: set once, before any test in this binary builds an adapter.
        unsafe {
            std::env::set_var("TOPUPNET_URL", &url);
            std::env::set_var("ELECTROCO_URL", &url);
        }
    });
}

async fn service_of(pool: &PgPool, biller_code: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT s.id FROM biller_services s JOIN billers b ON b.id = s.biller_id
         WHERE b.code = $1",
    )
    .bind(biller_code)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn pay(app: &Router, token: &str, key: &str, body: Value) -> Value {
    let mut request = json_request("POST", "/payments", Some(token), Some(body));
    request
        .headers_mut()
        .insert("idempotency-key", key.parse().unwrap());
    let (status, body) = send(app, request).await;
    assert_eq!(status, 201, "{body}");
    body
}

async fn ledger_count(pool: &PgPool, reference: &str, entry_type: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM ledger_entries l JOIN payments p ON p.id = l.payment_id
         WHERE p.reference = $1 AND l.type = $2",
    )
    .bind(reference)
    .bind(entry_type)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn topupnet_callback_completes_the_payment_once(pool: PgPool) {
    fake_billers();
    seed_demo(&pool).await.unwrap();
    let topupnet = service_of(&pool, "TOPUPNET").await;
    let app = app(pool.clone());
    let (customer, token) = register_customer(&app, "01044444444").await;
    seed_top_up(&pool, customer, dec!(100.00)).await;

    let payment = pay(
        &app,
        &token,
        "topup-1",
        json!({"biller_service_id": topupnet, "bill_amount": "50.00",
               "fields": {"phone_number": "01000000001"}}),
    )
    .await;
    assert_eq!(payment["status"], "SENT_TO_BILLER", "{payment}");
    let reference = payment["reference"].as_str().unwrap();
    let callback = json!({"transaction_id": "TN-TEST-1", "reference": reference,
                          "status": "success", "error_code": null});

    // TopUpNet sends the same callback twice (hard case #6).
    for _ in 0..2 {
        let (status, body) = send(
            &app,
            json_request("POST", "/callbacks/topupnet", None, Some(callback.clone())),
        )
        .await;
        assert_eq!(status, 200, "{body}");
    }

    let (_, details) = send(
        &app,
        json_request("GET", &format!("/payments/{reference}"), None, None),
    )
    .await;
    assert_eq!(details["payment"]["status"], "COMPLETED", "{details}");
    assert_eq!(details["payment"]["resolved_by"], "CALLBACK");
    assert_eq!(ledger_count(&pool, reference, "FINAL_CHARGE").await, 1);

    let (_, wallet) = send(&app, json_request("GET", "/wallets/me", Some(&token), None)).await;
    // 50.00 + 1.00 fee (1.5%, minimum 1.00), charged once.
    assert_eq!(wallet["available_balance"], "49.00", "{wallet}");
    assert_eq!(wallet["held_balance"], "0.00", "{wallet}");
}

#[sqlx::test]
async fn topupnet_callback_for_an_unknown_reference_is_404(pool: PgPool) {
    let app = app(pool);
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/callbacks/topupnet",
            None,
            Some(
                json!({"transaction_id": "TN-X", "reference": "PAY-NOPE-0001",
                        "status": "success", "error_code": null}),
            ),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn requery_pass_resolves_unknown_payments_with_each_billers_adapter(pool: PgPool) {
    fake_billers();
    seed_demo(&pool).await.unwrap();
    let topupnet = service_of(&pool, "TOPUPNET").await;
    let electroco = service_of(&pool, "ELECTROCO").await;
    let app = app(pool.clone());
    let (customer, token) = register_customer(&app, "01055555555").await;
    seed_top_up(&pool, customer, dec!(1000.00)).await;

    let topup = pay(
        &app,
        &token,
        "requery-topup",
        json!({"biller_service_id": topupnet, "bill_amount": "50.00",
               "fields": {"phone_number": TOPUP_DOWN_PHONE}}),
    )
    .await;
    let bill = pay(
        &app,
        &token,
        "requery-bill",
        json!({"biller_service_id": electroco, "bill_amount": "350.00",
               "fields": {"meter_number": ELECTRO_DOWN_METER}}),
    )
    .await;
    assert_eq!(topup["status"], "UNKNOWN", "{topup}");
    assert_eq!(bill["status"], "UNKNOWN", "{bill}");

    // An hour later both re-queries are due (first one is +1 min). No sleep.
    let clock = Arc::new(FixedClock::at(chrono::Utc::now() + Duration::hours(1)));
    let events = InMemoryPublisher::default();
    let resolved = run_requery_pass(&pool, &events, clock).await.unwrap();
    assert_eq!(resolved.len(), 2);

    for reference in [&topup["reference"], &bill["reference"]] {
        let reference = reference.as_str().unwrap();
        let (_, details) = send(
            &app,
            json_request("GET", &format!("/payments/{reference}"), None, None),
        )
        .await;
        assert_eq!(details["payment"]["status"], "COMPLETED", "{details}");
        assert_eq!(details["payment"]["resolved_by"], "REQUERY");
        assert_eq!(ledger_count(&pool, reference, "FINAL_CHARGE").await, 1);
    }
    assert_eq!(
        events.published.lock().unwrap().len(),
        2,
        "one event per resolved payment"
    );
}
