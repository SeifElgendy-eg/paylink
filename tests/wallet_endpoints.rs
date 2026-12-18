//! FR-3 (balance + history) and FR-4 (top-up).
mod common;

use axum::http::StatusCode;
use paylink::shared::money::dec;
use rust_decimal::Decimal;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test]
async fn wallet_me_requires_auth(pool: PgPool) {
    let app = common::app(pool);
    let (status, _) =
        common::send(&app, common::json_request("GET", "/wallets/me", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn wallet_me_empty_returns_zeroes_and_empty_history(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_customer(&app, "01000000501").await;
    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/wallets/me", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available_balance"], json!("0.00"));
    assert_eq!(body["held_balance"], json!("0.00"));
    assert_eq!(body["transactions"], json!([]));
}

#[sqlx::test]
async fn top_up_card_credits_ledger_and_audit(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account, token) = common::register_customer(&app, "01000000502").await;

    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/wallets/top-up",
            Some(&token),
            Some(json!({"amount": "500.00", "method": "SIMULATED_CARD"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["available_balance"], json!("500.00"));
    assert_eq!(body["held_balance"], json!("0.00"));

    let wallet = common::wallet_id(&pool, account).await;
    let (entry_type, top_up_id, amount): (String, Option<Uuid>, Decimal) =
        sqlx::query_as("SELECT type, top_up_id, amount FROM ledger_entries WHERE wallet_id = $1")
            .bind(wallet)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(entry_type, "TOP_UP");
    assert!(top_up_id.is_some(), "ledger row must link its top-up");
    assert_eq!(amount, dec!(500));

    let (actor, action): (Option<Uuid>, String) = sqlx::query_as(
        "SELECT actor_account_id, action FROM audit_logs WHERE actor_account_id = $1",
    )
    .bind(account)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actor, Some(account));
    assert_eq!(action, "TOP_UP");

    let (status, me) = common::send(
        &app,
        common::json_request("GET", "/wallets/me", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["available_balance"], json!("500.00"));
}

#[sqlx::test]
async fn top_up_audit_includes_amount_and_reference(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account, token) = common::register_customer(&app, "01000000511").await;

    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/wallets/top-up",
            Some(&token),
            Some(json!({
                "amount": "500.00",
                "method": "SIMULATED_CARD",
                "reference": "CARD-AUD-1",
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let rows: Vec<(Option<Uuid>, String, String, String, String)> = sqlx::query_as(
        "SELECT actor_account_id, actor_type, action, entity_type, reason FROM audit_logs",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "top-up must write exactly one audit row");
    let (actor, actor_type, action, entity_type, reason) = &rows[0];
    assert_eq!(*actor, Some(account));
    assert_eq!(actor_type, "USER");
    assert_eq!(action, "TOP_UP");
    assert_eq!(entity_type, "TOP_UP");
    assert!(reason.contains("500.00"), "reason missing amount: {reason}");
    assert!(
        reason.contains("CARD-AUD-1"),
        "reason missing reference: {reason}"
    );
    assert!(
        reason.contains("SIMULATED_CARD"),
        "reason missing method: {reason}"
    );
}

#[sqlx::test]
async fn top_up_agent_cash_credits(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_customer(&app, "01000000503").await;
    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/wallets/top-up",
            Some(&token),
            Some(json!({"amount": "120.50", "method": "AGENT_CASH"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["available_balance"], json!("120.50"));
}

#[sqlx::test]
async fn top_up_zero_or_negative_is_rejected_with_no_rows(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_customer(&app, "01000000504").await;

    for amount in ["0.00", "-5.00"] {
        let (status, body) = common::send(
            &app,
            common::json_request(
                "POST",
                "/wallets/top-up",
                Some(&token),
                Some(json!({"amount": amount, "method": "SIMULATED_CARD"})),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "expected rejection for {amount}, got {status}: {body}"
        );
    }

    let top_ups: i64 = sqlx::query_scalar("SELECT count(*) FROM top_ups")
        .fetch_one(&pool)
        .await
        .unwrap();
    let ledger: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger_entries")
        .fetch_one(&pool)
        .await
        .unwrap();
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((top_ups, ledger, audits), (0, 0, 0));
}

#[sqlx::test]
async fn top_up_invalid_method_is_bad_request(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_customer(&app, "01000000505").await;
    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/wallets/top-up",
            Some(&token),
            Some(json!({"amount": "10.00", "method": "BITCOIN"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[sqlx::test]
async fn top_up_requires_auth(pool: PgPool) {
    let app = common::app(pool.clone());
    let (status, _) = common::send(
        &app,
        common::json_request(
            "POST",
            "/wallets/top-up",
            None,
            Some(json!({"amount": "10.00", "method": "SIMULATED_CARD"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn top_up_duplicate_reference_is_conflict(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_customer(&app, "01000000506").await;
    let request_body = json!({"amount": "10.00", "method": "SIMULATED_CARD", "reference": "DUP-1"});

    let (first, first_body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/wallets/top-up",
            Some(&token),
            Some(request_body.clone()),
        ),
    )
    .await;
    assert_eq!(first, StatusCode::CREATED, "{first_body}");

    let (second, second_body) = common::send(
        &app,
        common::json_request("POST", "/wallets/top-up", Some(&token), Some(request_body)),
    )
    .await;
    assert_eq!(second, StatusCode::CONFLICT, "{second_body}");
}

#[sqlx::test]
async fn wallet_history_is_chronological(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account, token) = common::register_customer(&app, "01000000507").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    // A hold moves 30 to held; the history must show both rows oldest first.
    let (_, service) = common::insert_biller_service(&pool, "ELECTROCO-HIST").await;
    let payment = common::insert_payment(
        &pool,
        account,
        service,
        "PAY-HIST-1",
        paylink::payment_processing::PaymentStatus::Initiated,
    )
    .await;
    let mut conn = pool.acquire().await.unwrap();
    paylink::accounts_wallet::WalletService::hold(
        &paylink::accounts_wallet::service::DbWallet,
        &mut conn,
        account,
        dec!(30),
        payment,
    )
    .await
    .unwrap();
    drop(conn);

    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/wallets/me", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available_balance"], json!("70.00"));
    assert_eq!(body["held_balance"], json!("30.00"));
    let transactions = body["transactions"].as_array().expect("transactions array");
    assert_eq!(transactions.len(), 2);
    assert_eq!(transactions[0]["type"], json!("TOP_UP"));
    assert_eq!(transactions[0]["amount"], json!("100.00"));
    assert_eq!(transactions[0]["status"], json!("COMPLETED"));
    assert_eq!(transactions[1]["type"], json!("HOLD"));
    assert_eq!(transactions[1]["amount"], json!("30.00"));
    assert_eq!(transactions[1]["status"], json!("INITIATED"));
}

#[sqlx::test]
async fn wallet_history_reports_payment_status(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account, token) = common::register_customer(&app, "01000000510").await;
    common::seed_top_up(&pool, account, dec!(100)).await;
    let (_, service) = common::insert_biller_service(&pool, "ELECTROCO-HIST2").await;
    let payment = common::insert_payment(
        &pool,
        account,
        service,
        "PAY-HIST-2",
        paylink::payment_processing::PaymentStatus::FundsHeld,
    )
    .await;
    let mut conn = pool.acquire().await.unwrap();
    paylink::accounts_wallet::WalletService::hold(
        &paylink::accounts_wallet::service::DbWallet,
        &mut conn,
        account,
        dec!(30),
        payment,
    )
    .await
    .unwrap();
    drop(conn);

    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/wallets/me", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let transactions = body["transactions"].as_array().expect("transactions array");
    assert_eq!(transactions[0]["status"], json!("COMPLETED"));
    assert_eq!(transactions[1]["status"], json!("FUNDS_HELD"));

    // A post-completion refund ledger row still reports the payment's COMPLETED
    // status (FR-27: a completed payment stays completed after a refund).
    sqlx::query("UPDATE payments SET status = 'COMPLETED', completed_at = now() WHERE id = $1")
        .bind(payment)
        .execute(&pool)
        .await
        .unwrap();
    let wallet = common::wallet_id(&pool, account).await;
    sqlx::query(
        "INSERT INTO ledger_entries (wallet_id, payment_id, type, amount, reference)
         VALUES ($1, $2, 'REFUND', 10.00, 'REFUND-HIST-2')",
    )
    .bind(wallet)
    .bind(payment)
    .execute(&pool)
    .await
    .unwrap();

    let (status, body) = common::send(
        &app,
        common::json_request("GET", "/wallets/me", Some(&token), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let transactions = body["transactions"].as_array().expect("transactions array");
    assert_eq!(transactions.len(), 3);
    assert_eq!(transactions[2]["type"], json!("REFUND"));
    assert_eq!(transactions[2]["status"], json!("COMPLETED"));
    assert_eq!(transactions[1]["status"], json!("COMPLETED"));
}

#[sqlx::test]
async fn top_up_accepts_reference_at_100_chars(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account, token) = common::register_customer(&app, "01000000508").await;
    let reference = "r".repeat(100);

    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/wallets/top-up",
            Some(&token),
            Some(json!({
                "amount": "10.00",
                "method": "SIMULATED_CARD",
                "reference": reference,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let wallet = common::wallet_id(&pool, account).await;
    let stored_len: i32 =
        sqlx::query_scalar("SELECT char_length(reference) FROM top_ups WHERE wallet_id = $1")
            .bind(wallet)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored_len, 100);
}

#[sqlx::test]
async fn top_up_rejects_reference_over_100(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_customer(&app, "01000000509").await;

    let (status, body) = common::send(
        &app,
        common::json_request(
            "POST",
            "/wallets/top-up",
            Some(&token),
            Some(json!({
                "amount": "10.00",
                "method": "SIMULATED_CARD",
                "reference": "r".repeat(101),
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let top_ups: i64 = sqlx::query_scalar("SELECT count(*) FROM top_ups")
        .fetch_one(&pool)
        .await
        .unwrap();
    let ledger: i64 = sqlx::query_scalar("SELECT count(*) FROM ledger_entries")
        .fetch_one(&pool)
        .await
        .unwrap();
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((top_ups, ledger, audits), (0, 0, 0));
}
