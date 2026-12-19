//! FR-28: an admin sees per-biller totals for one Cairo day. Only Completed
//! payments count toward volume, fees and commissions; Failed (incl.
//! Failed -> Refunded) count as failures.

mod common;

use axum::Router;
use axum::http::StatusCode;
use chrono::{DateTime, TimeZone, Utc};
use common::{app, insert_customer, json_request, login, register_customer, send};
use paylink::biller_catalog::seed_demo;
use paylink::payment_processing::PaymentStatus;
use paylink::shared::money::{Money, dec};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn register_admin(app: &Router, pool: &PgPool, phone: &str) -> String {
    let (account_id, _) = register_customer(app, phone).await;
    sqlx::query("UPDATE accounts SET role = 'ADMIN' WHERE id = $1")
        .bind(account_id)
        .execute(pool)
        .await
        .unwrap();
    let (status, body) = login(app, &format!("{phone}@test.local"), "password123").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["token"].as_str().unwrap().to_string()
}

async fn service_of(pool: &PgPool, code: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT s.id FROM biller_services s JOIN billers b ON b.id = s.biller_id
         WHERE b.code = $1 LIMIT 1",
    )
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn utc(d: u32, h: u32, m: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, d, h, m, 0).unwrap()
}

#[allow(clippy::too_many_arguments)]
async fn payment(
    pool: &PgPool,
    customer: Uuid,
    service: Uuid,
    reference: &str,
    status: PaymentStatus,
    bill: Money,
    fee: Money,
    initiated_at: DateTime<Utc>,
) -> Uuid {
    let failed_at =
        matches!(status, PaymentStatus::Failed | PaymentStatus::Refunded).then_some(initiated_at);
    sqlx::query_scalar(
        "INSERT INTO payments (customer_account_id, biller_service_id, reference, idempotency_key,
             request_hash, biller_input_data, bill_amount, service_fee, total_amount, status,
             initiated_at, failed_at)
         VALUES ($1, $2, $3, $3, repeat('a', 64), '{}', $5, $6, $5 + $6, $4, $7, $8)
         RETURNING id",
    )
    .bind(customer)
    .bind(service)
    .bind(reference)
    .bind(status)
    .bind(bill)
    .bind(fee)
    .bind(initiated_at)
    .bind(failed_at)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn row<'a>(report: &'a Value, code: &str) -> &'a Value {
    report["billers"]
        .as_array()
        .expect("billers array")
        .iter()
        .find(|b| b["biller_code"] == code)
        .unwrap_or_else(|| panic!("{code} missing from {report}"))
}

async fn report(app: &Router, token: &str, date: &str) -> (StatusCode, Value) {
    send(
        app,
        json_request(
            "GET",
            &format!("/admin/reports/daily-totals?date={date}"),
            Some(token),
            None,
        ),
    )
    .await
}

#[sqlx::test]
async fn daily_totals_follow_the_cairo_day_and_count_only_completed_money(pool: PgPool) {
    use PaymentStatus::*;
    seed_demo(&pool).await.unwrap();
    let app = app(pool.clone());
    let token = register_admin(&app, &pool, "01000000201").await;
    let customer = insert_customer(&pool, "01000000202").await;
    let agent = insert_customer(&pool, "01000000203").await;
    let electro = service_of(&pool, "ELECTROCO").await;
    let aqua = service_of(&pool, "AQUACO").await;

    // Cairo is UTC+2 in November: 25 Nov (Cairo) = 24 Nov 22:00Z .. 25 Nov 22:00Z.
    let e1 = payment(
        &pool,
        customer,
        electro,
        "E1",
        Completed,
        dec!(350.00),
        dec!(2.50),
        utc(24, 22, 30),
    )
    .await;
    payment(
        &pool,
        customer,
        electro,
        "E2",
        Completed,
        dec!(350.00),
        dec!(2.50),
        utc(25, 12, 0),
    )
    .await;
    payment(
        &pool,
        customer,
        electro,
        "E3",
        Refunded,
        dec!(100.00),
        dec!(2.50),
        utc(25, 10, 0),
    )
    .await;
    payment(
        &pool,
        customer,
        electro,
        "E6",
        Unknown,
        dec!(90.00),
        dec!(2.50),
        utc(25, 12, 0),
    )
    .await;
    for reference in ["A1", "A2", "A3"] {
        payment(
            &pool,
            customer,
            aqua,
            reference,
            Failed,
            dec!(80.00),
            dec!(2.50),
            utc(25, 11, 0),
        )
        .await;
    }
    // Outside the Cairo day, though one of them is on 25 Nov in UTC.
    payment(
        &pool,
        customer,
        electro,
        "E4",
        Completed,
        dec!(500.00),
        dec!(2.50),
        utc(25, 22, 30),
    )
    .await;
    payment(
        &pool,
        customer,
        electro,
        "E5",
        Completed,
        dec!(500.00),
        dec!(2.50),
        utc(24, 21, 30),
    )
    .await;
    sqlx::query("UPDATE payments SET agent_account_id = $2 WHERE id = $1;")
        .bind(e1)
        .bind(agent)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO commissions (payment_id, agent_account_id, rate, amount)
         VALUES ($1, $2, 0.4000, 1.00)",
    )
    .bind(e1)
    .bind(agent)
    .execute(&pool)
    .await
    .unwrap();

    let (status, body) = report(&app, &token, "2026-11-25").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["date"], "2026-11-25");

    let electroco = row(&body, "ELECTROCO");
    assert_eq!(electroco["payment_count"], 4);
    assert_eq!(electroco["completed_count"], 2);
    assert_eq!(electroco["failed_count"], 1);
    assert_eq!(electroco["total_bill_amount"], json!("700.00"));
    assert_eq!(electroco["total_fees"], json!("5.00"));
    assert_eq!(electroco["total_commissions"], json!("1.00"));

    let aquaco = row(&body, "AQUACO");
    assert_eq!(aquaco["payment_count"], 3);
    assert_eq!(aquaco["completed_count"], 0);
    assert_eq!(aquaco["failed_count"], 3);
    assert_eq!(aquaco["total_bill_amount"], json!("0.00"));
    assert_eq!(aquaco["total_fees"], json!("0.00"));

    let topupnet = row(&body, "TOPUPNET");
    assert_eq!(topupnet["payment_count"], 0);
    assert_eq!(topupnet["total_commissions"], json!("0.00"));
}

#[sqlx::test]
async fn a_day_without_payments_is_a_valid_all_zero_report(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let app = app(pool.clone());
    let token = register_admin(&app, &pool, "01000000204").await;

    let (status, body) = report(&app, &token, "2026-11-20").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let billers = body["billers"].as_array().unwrap();
    assert!(billers.len() >= 4, "{body}");
    for biller in billers {
        assert_eq!(biller["payment_count"], 0);
        assert_eq!(biller["failed_count"], 0);
        assert_eq!(biller["total_bill_amount"], json!("0.00"));
        assert_eq!(biller["total_fees"], json!("0.00"));
        assert_eq!(biller["total_commissions"], json!("0.00"));
    }
}

#[sqlx::test]
async fn daily_totals_are_admin_only_and_need_a_valid_date(pool: PgPool) {
    let app = app(pool.clone());
    let (_, customer) = register_customer(&app, "01000000205").await;
    let (status, _) = report(&app, &customer, "2026-11-25").await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let token = register_admin(&app, &pool, "01000000206").await;
    let (status, _) = report(&app, &token, "25-11-2026").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
