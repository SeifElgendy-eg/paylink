//! FR-6 / FR-24: admins manage billers, services, fee rules and fraud limits
//! over HTTP. Every write is audited in the same transaction, and fee/limit
//! changes apply to the very next payment (no restart).

mod common;

use std::sync::Arc;

use axum::Router;
use axum::http::StatusCode;
use chrono::{TimeZone, Utc};
use common::{app, json_request, login, register_customer, send};
use paylink::accounts_wallet::VerificationLevel;
use paylink::biller_catalog::seed_demo;
use paylink::fees_commissions::{DbFeeService, FeeService};
use paylink::fraud_checks::{FraudContext, FraudRuleChain};
use paylink::shared::clock::FixedClock;
use paylink::shared::money::dec;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Register a customer, promote it to ADMIN in the database, then log in again
/// (the role lives in the token).
async fn register_admin(app: &Router, pool: &PgPool, phone: &str) -> (Uuid, String) {
    let (account_id, _) = register_customer(app, phone).await;
    sqlx::query(
        "UPDATE accounts SET role = 'ADMIN', verification_level = 'VERIFIED' WHERE id = $1",
    )
    .bind(account_id)
    .execute(pool)
    .await
    .expect("promote to admin");
    let (status, body) = login(app, &format!("{phone}@test.local"), "password123").await;
    assert_eq!(status, StatusCode::OK, "admin login failed: {body}");
    (account_id, body["token"].as_str().unwrap().to_string())
}

async fn audit_rows(pool: &PgPool, action: &str, entity_id: Uuid, actor: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_logs
         WHERE action = $1 AND entity_id = $2 AND actor_account_id = $3 AND actor_type = 'USER'",
    )
    .bind(action)
    .bind(entity_id)
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn total_audit_rows(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM audit_logs")
        .fetch_one(pool)
        .await
        .unwrap()
}

fn id_of(body: &Value) -> Uuid {
    body["id"].as_str().expect("id in body").parse().unwrap()
}

async fn listed_codes(app: &Router) -> Vec<String> {
    let (status, body) = send(app, json_request("GET", "/billers", None, None)).await;
    assert_eq!(status, StatusCode::OK);
    body.as_array()
        .unwrap()
        .iter()
        .map(|b| b["code"].as_str().unwrap().to_string())
        .collect()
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

/// Create GASCO + one service through the API; returns (biller_id, service_id).
async fn create_gasco(app: &Router, token: &str) -> (Uuid, Uuid) {
    let (status, biller) = send(
        app,
        json_request(
            "POST",
            "/admin/billers",
            Some(token),
            Some(json!({
                "name": "GasCo",
                "code": "GASCO",
                "protocol": "REST_JSON",
                "adapter_key": "electroco_v1",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{biller}");
    let biller_id = id_of(&biller);
    assert_eq!(biller["code"], "GASCO");
    assert_eq!(biller["is_active"], true);

    let (status, service) = send(
        app,
        json_request(
            "POST",
            "/admin/services",
            Some(token),
            Some(json!({
                "biller_id": biller_id,
                "name": "Gas bill",
                "required_fields": ["meter_number"],
                "min_amount": "5.00",
                "max_amount": "3000.00",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{service}");
    (biller_id, id_of(&service))
}

#[sqlx::test]
async fn admin_adds_a_biller_and_service_and_it_shows_in_the_catalog(pool: PgPool) {
    let app = app(pool.clone());
    let (admin, token) = register_admin(&app, &pool, "01000000001").await;
    let before = total_audit_rows(&pool).await;

    let (biller_id, service_id) = create_gasco(&app, &token).await;

    assert!(listed_codes(&app).await.contains(&"GASCO".to_string()));
    assert_eq!(
        audit_rows(&pool, "BILLER_CREATED", biller_id, admin).await,
        1
    );
    assert_eq!(
        audit_rows(&pool, "SERVICE_CREATED", service_id, admin).await,
        1
    );
    assert_eq!(total_audit_rows(&pool).await, before + 2);
}

#[sqlx::test]
async fn disabling_a_biller_hides_it_and_is_audited_once(pool: PgPool) {
    let app = app(pool.clone());
    let (admin, token) = register_admin(&app, &pool, "01000000002").await;
    let (biller_id, _) = create_gasco(&app, &token).await;

    let (status, body) = send(
        &app,
        json_request(
            "PATCH",
            &format!("/admin/billers/{biller_id}"),
            Some(&token),
            Some(json!({ "is_active": false })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["is_active"], false);
    assert_eq!(body["name"], "GasCo", "fields left out stay as they were");

    assert!(!listed_codes(&app).await.contains(&"GASCO".to_string()));
    assert_eq!(
        audit_rows(&pool, "BILLER_UPDATED", biller_id, admin).await,
        1
    );
}

#[sqlx::test]
async fn admin_edits_and_disables_a_service(pool: PgPool) {
    let app = app(pool.clone());
    let (admin, token) = register_admin(&app, &pool, "01000000003").await;
    let (_, service_id) = create_gasco(&app, &token).await;
    let uri = format!("/admin/services/{service_id}");

    let (status, body) = send(
        &app,
        json_request(
            "PATCH",
            &uri,
            Some(&token),
            Some(json!({ "name": "Gas bill (home)", "max_amount": "4000.00" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Gas bill (home)");
    assert_eq!(body["max_amount"], "4000.00");

    // min above max is refused by the database CHECK -> 400, nothing changes.
    let (status, _) = send(
        &app,
        json_request(
            "PATCH",
            &uri,
            Some(&token),
            Some(json!({ "min_amount": "9000.00" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        json_request(
            "PATCH",
            &uri,
            Some(&token),
            Some(json!({ "is_active": false })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // GASCO has no active service left, so the catalog hides it.
    assert!(!listed_codes(&app).await.contains(&"GASCO".to_string()));
    assert_eq!(
        audit_rows(&pool, "SERVICE_UPDATED", service_id, admin).await,
        2
    );
}

#[sqlx::test]
async fn unknown_biller_or_service_is_404(pool: PgPool) {
    let app = app(pool.clone());
    let (_, token) = register_admin(&app, &pool, "01000000004").await;
    let missing = Uuid::new_v4();
    let (status, _) = send(
        &app,
        json_request(
            "PATCH",
            &format!("/admin/billers/{missing}"),
            Some(&token),
            Some(json!({ "is_active": false })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        json_request(
            "POST",
            "/admin/services",
            Some(&token),
            Some(json!({
                "biller_id": missing,
                "name": "Ghost",
                "required_fields": [],
                "min_amount": "1.00",
                "max_amount": "2.00",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn edited_fee_rule_applies_to_the_next_quote(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let app = app(pool.clone());
    let (admin, token) = register_admin(&app, &pool, "01000000005").await;
    let service = service_of(&pool, "ELECTROCO").await;
    let fees = DbFeeService::new(Arc::new(FixedClock::at(
        Utc.with_ymd_and_hms(2026, 12, 18, 10, 0, 0).unwrap(),
    )));
    let quote = fees.quote(&pool, service, dec!(350.00)).await.unwrap();
    assert_eq!(quote.service_fee, dec!(2.50));

    let (status, body) = send(
        &app,
        json_request(
            "PUT",
            &format!("/admin/fee-rules/{service}"),
            Some(&token),
            Some(json!({ "fee_type": "PERCENTAGE", "percentage_rate": "0.02", "min_fee": "1.00" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let quote = fees.quote(&pool, service, dec!(350.00)).await.unwrap();
    assert_eq!(quote.service_fee, dec!(7.00));
    assert_eq!(quote.total_amount, dec!(357.00));

    let fee_rule_id: Uuid =
        sqlx::query_scalar("SELECT id FROM fee_rules WHERE biller_service_id = $1")
            .bind(service)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        audit_rows(&pool, "FEE_RULE_UPDATED", fee_rule_id, admin).await,
        1
    );
}

#[sqlx::test]
async fn a_fee_rule_missing_its_values_is_400_and_changes_nothing(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let app = app(pool.clone());
    let (_, token) = register_admin(&app, &pool, "01000000006").await;
    let service = service_of(&pool, "ELECTROCO").await;
    let before = total_audit_rows(&pool).await;

    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            &format!("/admin/fee-rules/{service}"),
            Some(&token),
            Some(json!({ "fee_type": "TIERED", "fixed_amount": "2.00" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let fee_type: String =
        sqlx::query_scalar("SELECT fee_type FROM fee_rules WHERE biller_service_id = $1")
            .bind(service)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(fee_type, "FIXED");
    assert_eq!(total_audit_rows(&pool).await, before);
}

fn payment_of(amount: rust_decimal::Decimal) -> FraudContext {
    FraudContext {
        account_id: Uuid::nil(),
        verification_level: VerificationLevel::Basic,
        is_blocked: false,
        blocked_until: None,
        amount,
        payments_in_window: 0,
        paid_today: dec!(0),
        now: Utc.with_ymd_and_hms(2026, 12, 18, 10, 0, 0).unwrap(),
    }
}

#[sqlx::test]
async fn tightened_fraud_limit_applies_on_the_next_load(pool: PgPool) {
    let app = app(pool.clone());
    let (admin, token) = register_admin(&app, &pool, "01000000007").await;
    let chain = FraudRuleChain::load(&pool).await.unwrap();
    assert!(chain.run(&payment_of(dec!(2000.00))).is_ok());

    let (status, body) = send(
        &app,
        json_request(
            "PUT",
            "/admin/fraud-rules/SINGLE_PAYMENT_LIMIT",
            Some(&token),
            Some(json!({ "min_amount": "5.00", "max_amount": "1000.00" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["max_amount"], "1000.00");

    let rejection = FraudRuleChain::load(&pool)
        .await
        .unwrap()
        .run(&payment_of(dec!(2000.00)))
        .unwrap_err();
    assert_eq!(rejection.rule, "SINGLE_PAYMENT_LIMIT");

    let rule_id: Uuid =
        sqlx::query_scalar("SELECT id FROM fraud_rules WHERE rule_type = 'SINGLE_PAYMENT_LIMIT'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        audit_rows(&pool, "FRAUD_RULE_UPDATED", rule_id, admin).await,
        1
    );
}

#[sqlx::test]
async fn fraud_rule_can_be_disabled_and_bad_limits_are_400(pool: PgPool) {
    let app = app(pool.clone());
    let (_, token) = register_admin(&app, &pool, "01000000008").await;

    let (status, _) = send(
        &app,
        json_request(
            "PUT",
            "/admin/fraud-rules/SINGLE_PAYMENT_LIMIT",
            Some(&token),
            Some(json!({ "min_amount": "500.00", "max_amount": "100.00" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = send(
        &app,
        json_request(
            "PUT",
            "/admin/fraud-rules/SINGLE_PAYMENT_LIMIT",
            Some(&token),
            Some(json!({ "is_enabled": false })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["max_amount"], "10000.00", "limits left out are kept");
    let chain = FraudRuleChain::load(&pool).await.unwrap();
    assert!(
        chain.run(&payment_of(dec!(20000.00))).is_err(),
        "daily limit still applies"
    );
    assert!(chain.run(&payment_of(dec!(4000.00))).is_ok());
    assert!(
        chain.run(&payment_of(dec!(1.00))).is_ok(),
        "no minimum any more"
    );
}

#[sqlx::test]
async fn only_admins_may_use_admin_endpoints(pool: PgPool) {
    seed_demo(&pool).await.unwrap();
    let app = app(pool.clone());
    let (_, customer) = register_customer(&app, "01000000009").await;
    let service = service_of(&pool, "ELECTROCO").await;
    let biller: Uuid = sqlx::query_scalar("SELECT id FROM billers WHERE code = 'ELECTROCO'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let before = total_audit_rows(&pool).await;

    let calls = [
        (
            "POST",
            "/admin/billers".to_string(),
            json!({ "name": "X", "code": "XCO", "protocol": "REST_JSON", "adapter_key": "x" }),
        ),
        (
            "PATCH",
            format!("/admin/billers/{biller}"),
            json!({ "is_active": false }),
        ),
        (
            "POST",
            "/admin/services".to_string(),
            json!({ "biller_id": biller, "name": "X", "required_fields": [],
                    "min_amount": "1.00", "max_amount": "2.00" }),
        ),
        (
            "PATCH",
            format!("/admin/services/{service}"),
            json!({ "is_active": false }),
        ),
        (
            "PUT",
            format!("/admin/fee-rules/{service}"),
            json!({ "fee_type": "FIXED", "fixed_amount": "0.00" }),
        ),
        (
            "PUT",
            "/admin/fraud-rules/DAILY_LIMIT".to_string(),
            json!({ "is_enabled": false }),
        ),
    ];
    for (method, uri, body) in calls {
        let (status, _) = send(
            &app,
            json_request(method, &uri, Some(&customer), Some(body.clone())),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri} as customer");
        let (status, _) = send(&app, json_request(method, &uri, None, Some(body))).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {uri} without token"
        );
    }
    assert_eq!(total_audit_rows(&pool).await, before);
    assert!(listed_codes(&app).await.contains(&"ELECTROCO".to_string()));
}
