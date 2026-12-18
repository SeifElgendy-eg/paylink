//! FR-26: POST /reconciliation/run, GET /reconciliation/reports,
//! PATCH /reconciliation/discrepancies/{id}/resolve.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::*;
use http_body_util::BodyExt;
use paylink::accounts_wallet::AccountRole;
use paylink::accounts_wallet::auth::{TEST_JWT_SECRET, issue_token};
use paylink::app::{AppState, build_router};
use paylink::payment_processing::PaymentStatus;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn call(
    pool: &PgPool,
    method: Method,
    uri: &str,
    actor: Option<Uuid>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(id) = actor {
        // A login token for this account with its stored role.
        let role: AccountRole = sqlx::query_scalar("SELECT role FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
        let token = issue_token(TEST_JWT_SECRET, id, role, chrono::Utc::now());
        req = req.header("authorization", format!("Bearer {token}"));
    }
    let req = match body {
        Some(b) => req
            .header("content-type", "application/json")
            .body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    let res = build_router(AppState::from_pool(pool.clone()))
        .oneshot(req)
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn run_body(content: &str) -> Value {
    json!({
        "biller_code": "ELECTROCO",
        "settlement_date": "2026-12-18",
        "source_file": "ELECTROCO-2026-12-18.csv",
        "content": content,
    })
}

const FILE: &str = "reference,amount,status,settled_at
PAY-R-1,350.00,SETTLED,2026-12-18T21:00:00Z
PAY-R-2,300.00,SETTLED,2026-12-18T21:00:00Z
";

#[sqlx::test]
async fn run_stores_a_report_and_get_lists_it(pool: PgPool) {
    let support = insert_support(&pool, "01000000001").await;
    let customer = insert_customer(&pool, "01000000002").await;
    let (biller, service) = insert_biller_service(&pool, "ELECTROCO").await;
    insert_payment(
        &pool,
        customer,
        service,
        "PAY-R-1",
        PaymentStatus::Completed,
    )
    .await;
    let short = insert_payment(
        &pool,
        customer,
        service,
        "PAY-R-2",
        PaymentStatus::Completed,
    )
    .await;

    let (status, report) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(run_body(FILE)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["biller_id"], biller.to_string());
    assert_eq!(report["settlement_date"], "2026-12-18");
    assert_eq!(report["source_file"], "ELECTROCO-2026-12-18.csv");
    assert_eq!(report["total_matched"], 1);
    assert_eq!(report["total_discrepancies"], 1);
    let d = &report["discrepancies"][0];
    assert_eq!(d["payment_id"], short.to_string());
    assert_eq!(d["payment_reference"], "PAY-R-2");
    assert_eq!(d["amount_difference"], "-50.00");
    assert_eq!(d["resolved"], false);

    let (status, reports) = call(
        &pool,
        Method::GET,
        "/reconciliation/reports",
        Some(support),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reports.as_array().unwrap().len(), 1);
    assert_eq!(reports[0]["id"], report["id"]);
    assert_eq!(reports[0]["discrepancies"].as_array().unwrap().len(), 1);
}

// AGENTS rule 4: every support action writes an audit row, and FR-26 asks for
// discrepancies to be logged in the audit log.
#[sqlx::test]
async fn running_reconciliation_is_audited_with_the_support_user(pool: PgPool) {
    let support = insert_support(&pool, "01000000011").await;
    let customer = insert_customer(&pool, "01000000012").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    insert_payment(
        &pool,
        customer,
        service,
        "PAY-R-1",
        PaymentStatus::Completed,
    )
    .await;
    insert_payment(
        &pool,
        customer,
        service,
        "PAY-R-2",
        PaymentStatus::Completed,
    )
    .await;

    let (status, report) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(run_body(FILE)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");

    let rows: Vec<(Option<Uuid>, String, String, Uuid, String)> = sqlx::query_as(
        "SELECT actor_account_id, actor_type, action, entity_id, reason FROM audit_logs
         WHERE entity_type = 'reconciliation_report'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 1);
    let (actor, actor_type, action, entity, reason) = &rows[0];
    assert_eq!(*actor, Some(support));
    assert_eq!(actor_type, "USER");
    assert_eq!(action, "RECONCILIATION_RUN");
    assert_eq!(entity.to_string(), report["id"].as_str().unwrap());
    assert!(reason.contains("1 discrepanc"), "{reason}");
}

#[sqlx::test]
async fn bad_file_is_400_and_unknown_biller_is_404(pool: PgPool) {
    let support = insert_support(&pool, "01000000003").await;
    insert_biller_service(&pool, "ELECTROCO").await;
    let (status, _) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(run_body("not,a,settlement\nfile")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let mut body = run_body(FILE);
    body["biller_code"] = json!("NOBODY");
    let (status, _) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn only_support_or_admin_may_use_reconciliation(pool: PgPool) {
    let customer = insert_customer(&pool, "01000000004").await;
    let (status, _) = call(&pool, Method::GET, "/reconciliation/reports", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(
        &pool,
        Method::GET,
        "/reconciliation/reports",
        Some(customer),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(customer),
        Some(run_body(FILE)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// The old X-Account-Id stand-in could be forged to act as support.
#[sqlx::test]
async fn a_bare_account_id_header_is_not_a_login(pool: PgPool) {
    let support = insert_support(&pool, "01000000009").await;
    let res = build_router(AppState::from_pool(pool))
        .oneshot(
            Request::get("/reconciliation/reports")
                .header("x-account-id", support.to_string())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn resolving_a_missing_discrepancy_is_404(pool: PgPool) {
    let support = insert_support(&pool, "01000000005").await;
    let uri = format!("/reconciliation/discrepancies/{}/resolve", Uuid::new_v4());
    let (status, _) = call(
        &pool,
        Method::PATCH,
        &uri,
        Some(support),
        Some(json!({"reason": "checked"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// Needs Track 1's `audit::record` (still `todo!()`): resolving is a support
// action, so it writes an audit row in the same transaction (AGENTS rule 4).
#[sqlx::test]
async fn support_resolves_a_discrepancy_once_and_it_is_audited(pool: PgPool) {
    let support = insert_support(&pool, "01000000006").await;
    let customer = insert_customer(&pool, "01000000007").await;
    let (_, service) = insert_biller_service(&pool, "ELECTROCO").await;
    insert_payment(
        &pool,
        customer,
        service,
        "PAY-R-1",
        PaymentStatus::Completed,
    )
    .await;
    insert_payment(
        &pool,
        customer,
        service,
        "PAY-R-2",
        PaymentStatus::Completed,
    )
    .await;
    let (_, report) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(run_body(FILE)),
    )
    .await;
    let id = report["discrepancies"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let uri = format!("/reconciliation/discrepancies/{id}/resolve");

    let (status, body) = call(
        &pool,
        Method::PATCH,
        &uri,
        Some(support),
        Some(json!({"reason": "biller short-paid, ticket #12"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["resolved"], true);
    assert_eq!(body["resolved_by_account_id"], support.to_string());
    assert!(body["resolved_at"].is_string());

    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_logs WHERE entity_id = $1::uuid AND actor_account_id = $2",
    )
    .bind(&id)
    .bind(support)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audited, 1);

    let (status, _) = call(
        &pool,
        Method::PATCH,
        &uri,
        Some(support),
        Some(json!({"reason": "again"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test]
async fn resolve_needs_a_reason(pool: PgPool) {
    let support = insert_support(&pool, "01000000008").await;
    let uri = format!("/reconciliation/discrepancies/{}/resolve", Uuid::new_v4());
    let (status, _) = call(
        &pool,
        Method::PATCH,
        &uri,
        Some(support),
        Some(json!({"reason": "  "})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// A file only reconciles its own biller's payments.
#[sqlx::test]
async fn payments_of_another_biller_are_not_matched(pool: PgPool) {
    let support = insert_support(&pool, "01000000009").await;
    let customer = insert_customer(&pool, "01000000010").await;
    insert_biller_service(&pool, "ELECTROCO").await;
    let (_, aqua_service) = insert_biller_service(&pool, "AQUACO").await;
    insert_payment(
        &pool,
        customer,
        aqua_service,
        "PAY-R-1",
        PaymentStatus::Completed,
    )
    .await;

    let file = "reference,amount,status,settled_at\nPAY-R-1,350.00,SETTLED,2026-12-18T21:00:00Z\n";
    let (status, report) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(run_body(file)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["total_matched"], 0);
    let d = &report["discrepancies"][0];
    assert_eq!(d["paylink_status"], "MISSING");
    assert_eq!(d["payment_id"], Value::Null);
}

#[sqlx::test]
async fn running_the_same_file_twice_is_409(pool: PgPool) {
    let support = insert_support(&pool, "01000000011").await;
    insert_biller_service(&pool, "ELECTROCO").await;
    let (first, _) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(run_body(FILE)),
    )
    .await;
    assert_eq!(first, StatusCode::OK);
    let (second, _) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(run_body(FILE)),
    )
    .await;
    assert_eq!(second, StatusCode::CONFLICT);
    let reports: i64 = sqlx::query_scalar("SELECT count(*) FROM reconciliation_reports")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(reports, 1);
}

#[sqlx::test]
async fn too_long_source_file_or_reference_is_400(pool: PgPool) {
    let support = insert_support(&pool, "01000000012").await;
    insert_biller_service(&pool, "ELECTROCO").await;
    let mut body = run_body(FILE);
    body["source_file"] = json!("f".repeat(256));
    let (status, err) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        err["error"].as_str().unwrap().contains("source_file"),
        "{err}"
    );

    let file = format!(
        "reference,amount,status,settled_at\n{},1.00,SETTLED,2026-12-18T21:00:00Z\n",
        "R".repeat(101)
    );
    let (status, err) = call(
        &pool,
        Method::POST,
        "/reconciliation/run",
        Some(support),
        Some(run_body(&file)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(err["error"].as_str().unwrap().contains("line 2"), "{err}");
}
