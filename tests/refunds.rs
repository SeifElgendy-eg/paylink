//! FR-27: a customer asks for a refund of a Completed payment; support
//! approves (REFUND ledger credit, payment stays COMPLETED) or rejects.

mod common;

use std::sync::Arc;

use axum::Router;
use axum::http::StatusCode;
use common::{
    insert_biller_service, insert_payment, json_request, register_customer, register_support, send,
};
use paylink::app::{AppState, build_router};
use paylink::payment_processing::PaymentStatus;
use paylink::shared::events::InMemoryPublisher;
use paylink::shared::money::dec;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct Setup {
    app: Router,
    events: InMemoryPublisher,
    customer: Uuid,
    customer_token: String,
    payment: Uuid,
}

fn app_with(pool: &PgPool, events: &InMemoryPublisher) -> Router {
    build_router(AppState {
        events: Arc::new(events.clone()),
        ..AppState::from_pool(pool.clone())
    })
}

async fn setup(pool: &PgPool, status: PaymentStatus) -> Setup {
    let events = InMemoryPublisher::default();
    let app = app_with(pool, &events);
    let (customer, customer_token) = register_customer(&app, "01000000301").await;
    let (_, service) = insert_biller_service(pool, "REFUNDCO").await;
    let payment = insert_payment(pool, customer, service, "PAY-REFUND-1", status).await;
    Setup {
        app,
        events,
        customer,
        customer_token,
        payment,
    }
}

async fn request_refund(app: &Router, token: &str, reference: &str) -> (StatusCode, Value) {
    send(
        app,
        json_request(
            "POST",
            &format!("/payments/{reference}/refund-requests"),
            Some(token),
            Some(json!({ "reason": "Charged but the power was cut" })),
        ),
    )
    .await
}

async fn decide(app: &Router, token: &str, id: &str, approve: bool) -> (StatusCode, Value) {
    send(
        app,
        json_request(
            "PATCH",
            &format!("/support/refund-requests/{id}"),
            Some(token),
            Some(json!({ "approve": approve, "reason": "Checked with the biller" })),
        ),
    )
    .await
}

async fn available(app: &Router, token: &str) -> Value {
    let (status, body) = send(app, json_request("GET", "/wallets/me", Some(token), None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["available_balance"].clone()
}

async fn ledger_rows(pool: &PgPool, payment: Uuid, kind: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM ledger_entries WHERE payment_id = $1 AND type = $2")
        .bind(payment)
        .bind(kind)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn audit_rows(pool: &PgPool, action: &str, id: &str, actor: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs
         WHERE action = $1 AND entity_id = $2::uuid AND actor_account_id = $3",
    )
    .bind(action)
    .bind(id)
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn approving_credits_the_total_and_the_payment_stays_completed(pool: PgPool) {
    let s = setup(&pool, PaymentStatus::Completed).await;
    let (support, support_token) = register_support(&s.app, &pool, "01000000302").await;
    assert_eq!(available(&s.app, &s.customer_token).await, json!("0.00"));

    let (status, request) = request_refund(&s.app, &s.customer_token, "PAY-REFUND-1").await;
    assert_eq!(status, StatusCode::CREATED, "{request}");
    assert_eq!(request["status"], "PENDING");
    let id = request["id"].as_str().unwrap().to_string();

    let (status, decided) = decide(&s.app, &support_token, &id, true).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["status"], "APPROVED");
    assert_eq!(decided["approved_amount"], json!("352.50"));

    assert_eq!(available(&s.app, &s.customer_token).await, json!("352.50"));
    let payment_status: PaymentStatus =
        sqlx::query_scalar("SELECT status FROM payments WHERE id = $1")
            .bind(s.payment)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(payment_status, PaymentStatus::Completed);
    assert_eq!(ledger_rows(&pool, s.payment, "REFUND").await, 1);
    assert_eq!(audit_rows(&pool, "REFUND_APPROVED", &id, support).await, 1);

    let published = s.events.published.lock().unwrap().clone();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0].payment_id, s.payment);
    assert_eq!(published[0].customer_account_id, s.customer);
    assert_eq!(published[0].total_amount, dec!(352.50));

    // A second approval can't pay twice.
    let (status, _) = decide(&s.app, &support_token, &id, true).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(ledger_rows(&pool, s.payment, "REFUND").await, 1);
    assert_eq!(available(&s.app, &s.customer_token).await, json!("352.50"));
}

#[sqlx::test]
async fn rejecting_moves_no_money_and_is_audited(pool: PgPool) {
    let s = setup(&pool, PaymentStatus::Completed).await;
    let (support, support_token) = register_support(&s.app, &pool, "01000000303").await;
    let (_, request) = request_refund(&s.app, &s.customer_token, "PAY-REFUND-1").await;
    let id = request["id"].as_str().unwrap().to_string();

    let (status, decided) = decide(&s.app, &support_token, &id, false).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["status"], "REJECTED");
    assert_eq!(decided["approved_amount"], Value::Null);

    assert_eq!(available(&s.app, &s.customer_token).await, json!("0.00"));
    let ledger: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ledger_entries")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ledger, 0);
    assert_eq!(audit_rows(&pool, "REFUND_REJECTED", &id, support).await, 1);

    let (status, _) = decide(&s.app, &support_token, &id, true).await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "a decided request stays decided"
    );
}

#[sqlx::test]
async fn one_request_per_payment(pool: PgPool) {
    let s = setup(&pool, PaymentStatus::Completed).await;
    let (status, _) = request_refund(&s.app, &s.customer_token, "PAY-REFUND-1").await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = request_refund(&s.app, &s.customer_token, "PAY-REFUND-1").await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn only_completed_payments_can_be_refunded(pool: PgPool) {
    let app = app_with(&pool, &InMemoryPublisher::default());
    let (customer, token) = register_customer(&app, "01000000305").await;
    let (_, service) = insert_biller_service(&pool, "NOTDONE").await;
    for (i, status) in [
        PaymentStatus::FundsHeld,
        PaymentStatus::Unknown,
        PaymentStatus::Rejected,
        PaymentStatus::Refunded,
    ]
    .into_iter()
    .enumerate()
    {
        let reference = format!("PAY-NOTDONE-{i}");
        insert_payment(&pool, customer, service, &reference, status).await;
        let (code, body) = request_refund(&app, &token, &reference).await;
        assert_eq!(code, StatusCode::CONFLICT, "{status:?}: {body}");
    }
    let requests: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM refund_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(requests, 0);
}

#[sqlx::test]
async fn someone_elses_payment_is_not_found(pool: PgPool) {
    let s = setup(&pool, PaymentStatus::Completed).await;
    let (_, stranger) = register_customer(&s.app, "01000000304").await;
    let (status, _) = request_refund(&s.app, &stranger, "PAY-REFUND-1").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = request_refund(&s.app, &s.customer_token, "PAY-NO-SUCH").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn a_customer_cannot_approve_a_refund(pool: PgPool) {
    let s = setup(&pool, PaymentStatus::Completed).await;
    let (_, request) = request_refund(&s.app, &s.customer_token, "PAY-REFUND-1").await;
    let id = request["id"].as_str().unwrap().to_string();
    let (status, _) = decide(&s.app, &s.customer_token, &id, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(ledger_rows(&pool, s.payment, "REFUND").await, 0);
}
