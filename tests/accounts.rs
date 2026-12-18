//! FR-1 (register), FR-2 (verify), login and JWT behaviour.
mod common;

use axum::http::StatusCode;
use paylink::shared::money::dec;
use rust_decimal::Decimal;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

// ---------------------------------------------------------------- register

#[sqlx::test]
async fn register_creates_customer_basic_and_empty_wallet(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, body) =
        common::register(&app, "01000000001", "a@example.com", "password123").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let account_id: Uuid = body["account_id"].as_str().unwrap().parse().unwrap();
    let (role, level): (String, String) =
        sqlx::query_as("SELECT role, verification_level FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(role, "CUSTOMER");
    assert_eq!(level, "BASIC");

    let wallet_id = common::wallet_id(&pool, account_id).await;
    let (available, held): (Decimal, Decimal) = sqlx::query_as(
        "SELECT COALESCE(SUM(CASE type WHEN 'HOLD' THEN -amount WHEN 'FINAL_CHARGE' THEN 0 ELSE amount END), 0),
                COALESCE(SUM(CASE type WHEN 'HOLD' THEN amount WHEN 'RELEASE_HOLD' THEN -amount WHEN 'FINAL_CHARGE' THEN -amount ELSE 0 END), 0)
         FROM ledger_entries WHERE wallet_id = $1",
    )
    .bind(wallet_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(available, dec!(0));
    assert_eq!(held, dec!(0));

    let currency: String = sqlx::query_scalar("SELECT currency FROM wallets WHERE id = $1")
        .bind(wallet_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(currency, "EGP");
}

#[sqlx::test]
async fn register_hashes_the_password_and_does_not_leak_it(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, body) =
        common::register(&app, "01000000002", "b@example.com", "password123").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(body.get("password_hash").is_none());
    assert!(!body.to_string().contains("password123"));

    let account_id: Uuid = body["account_id"].as_str().unwrap().parse().unwrap();
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM accounts WHERE id = $1")
        .bind(account_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        hash.starts_with("$argon2"),
        "password must be stored as an argon2 hash, got {hash}"
    );
}

#[sqlx::test]
async fn register_duplicate_phone_is_conflict(pool: PgPool) {
    let app = common::app(pool.clone());
    let (first, _) = common::register(&app, "01000000003", "c@example.com", "password123").await;
    assert_eq!(first, StatusCode::CREATED);
    let (status, body) =
        common::register(&app, "01000000003", "d@example.com", "password123").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[sqlx::test]
async fn register_duplicate_email_is_conflict(pool: PgPool) {
    let app = common::app(pool.clone());
    let (first, _) = common::register(&app, "01000000004", "e@example.com", "password123").await;
    assert_eq!(first, StatusCode::CREATED);
    let (status, body) =
        common::register(&app, "01000000005", "e@example.com", "password123").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[sqlx::test]
async fn register_rejects_blank_fields(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, body) = common::register(&app, "01000000006", "f@example.com", "").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, body) =
        common::register(&app, "01000000007", "g@example.com", "password123").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": "   ",
                "phone_number": "01000000008",
                "email": "h@example.com",
                "password": "password123",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

// ------------------------------------------------------------------- login

#[sqlx::test]
async fn login_with_email_and_phone_returns_tokens(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, body) =
        common::register(&app, "01000000009", "i@example.com", "password123").await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let account_id: Uuid = body["account_id"].as_str().unwrap().parse().unwrap();

    for identifier in ["i@example.com", "01000000009"] {
        let (status, body) = common::login(&app, identifier, "password123").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["account_id"], json!(account_id));
        assert_eq!(body["role"], json!("CUSTOMER"));
        assert!(
            body["token"].as_str().is_some_and(|t| !t.is_empty()),
            "missing token: {body}"
        );
    }
}

#[sqlx::test]
async fn login_wrong_password_is_unauthorized(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, _) = common::register(&app, "01000000010", "j@example.com", "password123").await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = common::login(&app, "j@example.com", "wrong-password").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn login_unknown_account_is_unauthorized(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, _) = common::login(&app, "nobody@example.com", "password123").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn login_blocked_account_is_forbidden(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account_id, _) = common::register_customer(&app, "01000000011").await;
    sqlx::query("UPDATE accounts SET is_blocked = true WHERE id = $1")
        .bind(account_id)
        .execute(&pool)
        .await
        .unwrap();
    let (status, _) = common::login(&app, "01000000011@test.local", "password123").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test]
async fn blocked_account_token_is_forbidden_on_protected_route(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account_id, token) = common::register_customer(&app, "01000000013").await;

    sqlx::query("UPDATE accounts SET is_blocked = true WHERE id = $1")
        .bind(account_id)
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/wallets/me", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    sqlx::query("UPDATE accounts SET is_blocked = false WHERE id = $1")
        .bind(account_id)
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/wallets/me", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[sqlx::test]
async fn login_token_works_on_a_protected_route(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_customer(&app, "01000000012").await;
    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/wallets/me", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available_balance"], json!("0.00"));
}

// ------------------------------------------------------------ verify (FR-2)

#[sqlx::test]
async fn support_upgrades_basic_to_verified_and_audits(pool: PgPool) {
    let app = common::app(pool.clone());
    let (customer, _) = common::register_customer(&app, "01000000020").await;
    let (support, token) = common::register_support(&app, &pool, "01000000021").await;

    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/accounts/{customer}/verify"),
            Some(&token),
            Some(json!({"reason": "documents checked"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let level: String = sqlx::query_scalar("SELECT verification_level FROM accounts WHERE id = $1")
        .bind(customer)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(level, "VERIFIED");

    let (actor, action, reason): (Option<Uuid>, String, String) = sqlx::query_as(
        "SELECT actor_account_id, action, reason FROM audit_logs WHERE entity_id = $1",
    )
    .bind(customer)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actor, Some(support));
    assert_eq!(action, "ACCOUNT_VERIFIED");
    assert_eq!(reason, "documents checked");
}

#[sqlx::test]
async fn verify_is_idempotent(pool: PgPool) {
    let app = common::app(pool.clone());
    let (customer, _) = common::register_customer(&app, "01000000022").await;
    let (_, token) = common::register_support(&app, &pool, "01000000023").await;
    let path = format!("/accounts/{customer}/verify");

    for _ in 0..2 {
        let (status, body) = common::send(
            &app,
            common::json_request(
                "PATCH",
                &path,
                Some(&token),
                Some(json!({"reason": "documents checked"})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_logs WHERE entity_id = $1 AND action = 'ACCOUNT_VERIFIED'",
    )
    .bind(customer)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        audits, 1,
        "verifying twice must not duplicate the audit row"
    );
}

#[sqlx::test]
async fn verify_requires_support_or_admin(pool: PgPool) {
    let app = common::app(pool.clone());
    let (customer, token) = common::register_customer(&app, "01000000024").await;
    let (target, _) = common::register_customer(&app, "01000000025").await;
    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/accounts/{target}/verify"),
            Some(&token),
            Some(json!({"reason": "self-approved"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let level: String = sqlx::query_scalar("SELECT verification_level FROM accounts WHERE id = $1")
        .bind(target)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(level, "BASIC");
    let _ = customer;
}

#[sqlx::test]
async fn verify_unknown_account_is_not_found(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_support(&app, &pool, "01000000026").await;
    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/accounts/{}/verify", Uuid::new_v4()),
            Some(&token),
            Some(json!({"reason": "documents checked"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[sqlx::test]
async fn verify_without_token_is_unauthorized(pool: PgPool) {
    let app = common::app(pool.clone());
    let (target, _) = common::register_customer(&app, "01000000027").await;
    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/accounts/{target}/verify"),
            None,
            Some(json!({"reason": "documents checked"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
}

// ------------------------------------------------------------- field limits

#[sqlx::test]
async fn register_accepts_fields_at_max_length(pool: PgPool) {
    let app = common::app(pool.clone());
    let full_name = "a".repeat(150);
    let phone = "01".repeat(10);
    let email = format!("{}@x.com", "b".repeat(144));
    let password = "p".repeat(128);
    assert_eq!(
        (
            full_name.chars().count(),
            phone.len(),
            email.len(),
            password.len()
        ),
        (150, 20, 150, 128)
    );

    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": full_name,
                "phone_number": phone,
                "email": email,
                "password": password,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let account_id: Uuid = body["account_id"].as_str().unwrap().parse().unwrap();
    let lengths: (i32, i32, i32) = sqlx::query_as(
        "SELECT char_length(full_name), char_length(phone_number), char_length(email)
         FROM accounts WHERE id = $1",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(lengths, (150, 20, 150));

    let (status, body) = common::login(&app, &email, &password).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "login with max-length fields failed: {body}"
    );
}

#[sqlx::test]
async fn register_rejects_full_name_over_150(pool: PgPool) {
    let app = common::app(pool.clone());
    let email = "limit-name@example.com";
    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": "a".repeat(151),
                "phone_number": "01000000201",
                "email": email,
                "password": "password123",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts WHERE email = $1")
        .bind(email)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(accounts, 0);
}

#[sqlx::test]
async fn register_rejects_phone_over_20(pool: PgPool) {
    let app = common::app(pool.clone());
    let email = "limit-phone@example.com";
    let phone = "0".repeat(21);
    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": "Test User",
                "phone_number": phone,
                "email": email,
                "password": "password123",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts WHERE email = $1")
        .bind(email)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(accounts, 0);
}

#[sqlx::test]
async fn register_rejects_email_over_150(pool: PgPool) {
    let app = common::app(pool.clone());
    let email = format!("{}@x.com", "c".repeat(145));
    assert_eq!(email.len(), 151);
    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": "Test User",
                "phone_number": "01000000203",
                "email": email,
                "password": "password123",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts WHERE email = $1")
        .bind(&email)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(accounts, 0);
}

#[sqlx::test]
async fn register_rejects_password_over_128(pool: PgPool) {
    let app = common::app(pool.clone());
    let email = "limit-password@example.com";
    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": "Test User",
                "phone_number": "01000000204",
                "email": email,
                "password": "p".repeat(129),
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts WHERE email = $1")
        .bind(email)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(accounts, 0);
}

#[sqlx::test]
async fn register_limits_count_unicode_characters_not_bytes(pool: PgPool) {
    let app = common::app(pool.clone());
    let name = "ا".repeat(150);
    assert_eq!(name.chars().count(), 150);
    assert_eq!(
        name.len(),
        300,
        "multi-byte characters must not count as bytes"
    );
    let email = "unicode-name@example.com";

    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": name,
                "phone_number": "01000000205",
                "email": email,
                "password": "password123",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let stored: (i32, i32) = sqlx::query_as(
        "SELECT char_length(full_name), octet_length(full_name)
         FROM accounts WHERE email = $1",
    )
    .bind(email)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, (150, 300));

    let over_email = "unicode-name-over@example.com";
    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/auth/register",
            None,
            Some(json!({
                "full_name": "ا".repeat(151),
                "phone_number": "01000000206",
                "email": over_email,
                "password": "password123",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts WHERE email = $1")
        .bind(over_email)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(accounts, 0);
}

#[sqlx::test]
async fn login_rejects_identifier_over_150(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, body) = common::login(&app, &"a".repeat(151), "password123").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[sqlx::test]
async fn login_rejects_password_over_128(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, body) = common::login(&app, "nobody@example.com", &"p".repeat(129)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}
