//! Track 2 database tests: fee rules + promotions (FR-16, FR-24), the fraud
//! chain loaded from `fraud_rules` (FR-18, FR-19, FR-24), and the catalog (FR-7).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{Duration, TimeZone, Utc};
use http_body_util::BodyExt;
use paylink::app::{AppState, build_router};
use paylink::biller_catalog::{find_service, list_billers, seed_demo};
use paylink::fees_commissions::{DbFeeService, FeeService};
use paylink::fraud_checks::FraudRuleChain;
use paylink::shared::clock::FixedClock;
use paylink::shared::money::dec;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

fn clock() -> Arc<FixedClock> {
    Arc::new(FixedClock::at(
        Utc.with_ymd_and_hms(2026, 12, 18, 10, 0, 0).unwrap(),
    ))
}

async fn service_of(pool: &PgPool, code: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT s.id FROM biller_services s JOIN billers b ON b.id = s.biller_id WHERE b.code = $1",
    )
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn demo_seed_is_safe_to_run_twice(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    seed_demo(&pool).await.unwrap();
    let billers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM billers")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(billers, 4);
}

#[sqlx::test]
async fn seeded_fees_match_the_business_rules(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let fees = DbFeeService::new(clock());

    let electricity = fees
        .quote(&pool, service_of(&pool, "ELECTROCO").await, dec!(350.00))
        .await
        .unwrap();
    assert_eq!(
        (electricity.service_fee, electricity.total_amount),
        (dec!(2.50), dec!(352.50))
    );

    let water = fees
        .quote(&pool, service_of(&pool, "AQUACO").await, dec!(120.00))
        .await
        .unwrap();
    assert_eq!(water.service_fee, dec!(2.50));

    let topup = fees
        .quote(&pool, service_of(&pool, "TOPUPNET").await, dec!(50.00))
        .await
        .unwrap();
    assert_eq!(topup.service_fee, dec!(1.00));

    let internet = service_of(&pool, "NETCO").await;
    assert_eq!(
        fees.quote(&pool, internet, dec!(200.00))
            .await
            .unwrap()
            .service_fee,
        dec!(2.00)
    );
    assert_eq!(
        fees.quote(&pool, internet, dec!(250.00))
            .await
            .unwrap()
            .service_fee,
        dec!(4.00)
    );
}

#[sqlx::test]
async fn an_active_promotion_makes_the_fee_zero_only_inside_its_dates(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let clock = clock();
    let fees = DbFeeService::new(clock.clone());
    let service = service_of(&pool, "ELECTROCO").await;
    sqlx::query(
        "INSERT INTO promotions (biller_id, start_date, end_date)
         SELECT id, $1, $2 FROM billers WHERE code = 'ELECTROCO'",
    )
    .bind(Utc.with_ymd_and_hms(2026, 12, 18, 0, 0, 0).unwrap())
    .bind(Utc.with_ymd_and_hms(2026, 12, 19, 0, 0, 0).unwrap())
    .execute(&pool)
    .await
    .unwrap();

    let during = fees.quote(&pool, service, dec!(350.00)).await.unwrap();
    assert_eq!(
        (during.service_fee, during.total_amount),
        (dec!(0.00), dec!(350.00))
    );

    clock.advance(Duration::days(2));
    assert_eq!(
        fees.quote(&pool, service, dec!(350.00))
            .await
            .unwrap()
            .service_fee,
        dec!(2.50)
    );
}

#[sqlx::test]
async fn an_edited_fee_rule_applies_to_the_next_quote_without_restart(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let fees = DbFeeService::new(clock());
    let service = service_of(&pool, "AQUACO").await;
    assert_eq!(
        fees.quote(&pool, service, dec!(100))
            .await
            .unwrap()
            .service_fee,
        dec!(2.50)
    );

    sqlx::query("UPDATE fee_rules SET fixed_amount = 3.00 WHERE biller_service_id = $1")
        .bind(service)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        fees.quote(&pool, service, dec!(100))
            .await
            .unwrap()
            .service_fee,
        dec!(3.00)
    );
}

#[sqlx::test]
async fn a_bill_outside_the_service_limits_is_refused(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let fees = DbFeeService::new(clock());
    let service = service_of(&pool, "ELECTROCO").await;
    assert!(fees.quote(&pool, service, dec!(0.50)).await.is_err());
    assert!(
        fees.quote(&pool, Uuid::new_v4(), dec!(10)).await.is_err(),
        "unknown service"
    );
}

#[sqlx::test]
async fn fraud_chain_loads_the_four_default_rules_in_order(pool: PgPool) {
    let chain = FraudRuleChain::load(&pool).await.unwrap();
    assert_eq!(chain.rules.len(), 4);

    // Tighten the single-payment limit: the next load uses it (FR-24).
    sqlx::query(
        "UPDATE fraud_rules SET max_amount = 100.00 WHERE rule_type = 'SINGLE_PAYMENT_LIMIT'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE fraud_rules SET is_enabled = false WHERE rule_type = 'VELOCITY'")
        .execute(&pool)
        .await
        .unwrap();
    let chain = FraudRuleChain::load(&pool).await.unwrap();
    assert_eq!(chain.rules.len(), 3);
    let ctx = paylink::fraud_checks::FraudContext {
        account_id: Uuid::nil(),
        verification_level: paylink::accounts_wallet::VerificationLevel::Basic,
        is_blocked: false,
        blocked_until: None,
        amount: dec!(150.00),
        payments_in_window: 0,
        paid_today: dec!(0),
        now: Utc::now(),
    };
    assert_eq!(chain.run(&ctx).unwrap_err().rule, "SINGLE_PAYMENT_LIMIT");
}

#[sqlx::test]
async fn catalog_lists_active_billers_and_finds_a_service(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let billers = list_billers(&pool).await.unwrap();
    let codes: Vec<&str> = billers.iter().map(|b| b.code.as_str()).collect();
    assert_eq!(
        codes,
        vec!["AQUACO", "ELECTROCO", "NETCO", "TOPUPNET"],
        "NetCo is active now that it has an adapter"
    );

    let service = service_of(&pool, "TOPUPNET").await;
    let info = find_service(&pool, service).await.unwrap().unwrap();
    assert_eq!(
        (info.biller_code.as_str(), info.adapter_key.as_str()),
        ("TOPUPNET", "topupnet")
    );
    assert!(find_service(&pool, Uuid::new_v4()).await.unwrap().is_none());
}

#[sqlx::test]
async fn get_billers_endpoint_lists_the_catalog(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let response = build_router(AppState::from_pool(pool))
        .oneshot(Request::get("/billers").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body.as_array().unwrap().len(), 4);
    assert_eq!(body[1]["services"][0]["required_fields"][0], "meter_number");
}
