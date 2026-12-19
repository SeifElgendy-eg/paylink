//! FR-16: an admin creates a promotion; the next quote for that biller is 0.00.

mod common;

use axum::Router;
use axum::http::StatusCode;
use chrono::{TimeZone, Utc};
use common::{app, json_request, login, register_customer, send};
use paylink::biller_catalog::seed_demo;
use paylink::fees_commissions::{DbFeeService, FeeService};
use paylink::shared::clock::FixedClock;
use paylink::shared::money::dec;
use serde_json::json;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

async fn register_admin(app: &Router, pool: &PgPool, phone: &str) -> (Uuid, String) {
    let (account_id, _) = register_customer(app, phone).await;
    sqlx::query("UPDATE accounts SET role = 'ADMIN' WHERE id = $1")
        .bind(account_id)
        .execute(pool)
        .await
        .unwrap();
    let (status, body) = login(app, &format!("{phone}@test.local"), "password123").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (account_id, body["token"].as_str().unwrap().to_string())
}

async fn biller_id(pool: &PgPool, code: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM billers WHERE code = $1")
        .bind(code)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn electroco_service(pool: &PgPool) -> Uuid {
    sqlx::query_scalar(
        "SELECT s.id FROM biller_services s JOIN billers b ON b.id = s.biller_id
         WHERE b.code = 'ELECTROCO'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn an_admin_promotion_makes_the_next_quote_free(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let app = app(pool.clone());
    let (admin, token) = register_admin(&app, &pool, "01000000101").await;
    let electroco = biller_id(&pool, "ELECTROCO").await;
    let fees = DbFeeService::new(Arc::new(FixedClock::at(
        Utc.with_ymd_and_hms(2026, 12, 18, 10, 0, 0).unwrap(),
    )));
    let service = electroco_service(&pool).await;
    let before = fees.quote(&pool, service, dec!(350.00)).await.unwrap();
    assert_eq!(before.service_fee, dec!(2.50));

    let (status, body) = send(
        &app,
        json_request(
            "POST",
            "/admin/promotions",
            Some(&token),
            Some(json!({
                "biller_id": electroco,
                "start_date": "2026-12-18T00:00:00Z",
                "end_date": "2026-12-19T00:00:00Z",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let promotion: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(body["biller_id"], json!(electroco));

    let after = fees.quote(&pool, service, dec!(350.00)).await.unwrap();
    assert_eq!(
        (after.service_fee, after.total_amount),
        (dec!(0.00), dec!(350.00))
    );

    let audited: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE action = 'PROMOTION_CREATED'
         AND entity_id = $1 AND actor_account_id = $2",
    )
    .bind(promotion)
    .bind(admin)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audited, 1);
}

#[sqlx::test]
async fn a_promotion_must_end_after_it_starts_and_needs_a_real_biller(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let app = app(pool.clone());
    let (_, token) = register_admin(&app, &pool, "01000000102").await;
    let electroco = biller_id(&pool, "ELECTROCO").await;

    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/admin/promotions",
            Some(&token),
            Some(json!({
                "biller_id": electroco,
                "start_date": "2026-12-19T00:00:00Z",
                "end_date": "2026-12-18T00:00:00Z",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/admin/promotions",
            Some(&token),
            Some(json!({
                "biller_id": Uuid::new_v4(),
                "start_date": "2026-12-18T00:00:00Z",
                "end_date": "2026-12-19T00:00:00Z",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM promotions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test]
async fn only_admins_create_promotions(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let app = app(pool.clone());
    let (_, customer) = register_customer(&app, "01000000103").await;
    let electroco = biller_id(&pool, "ELECTROCO").await;
    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/admin/promotions",
            Some(&customer),
            Some(json!({
                "biller_id": electroco,
                "start_date": "2026-12-18T00:00:00Z",
                "end_date": "2026-12-19T00:00:00Z",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
