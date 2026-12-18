//! FR-21: support manual block/unblock with a required reason + audit.
mod common;

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test]
async fn support_blocks_account_with_reason_and_audits(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account, _) = common::register_customer(&app, "01000000401").await;
    let (support, token) = common::register_support(&app, &pool, "01000000402").await;

    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/support/accounts/{account}/block"),
            Some(&token),
            Some(json!({"blocked": true, "reason": "Suspected compromised credentials"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let blocked: bool = sqlx::query_scalar("SELECT is_blocked FROM accounts WHERE id = $1")
        .bind(account)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(blocked);

    let (actor, action, reason): (Option<Uuid>, String, String) = sqlx::query_as(
        "SELECT actor_account_id, action, reason FROM audit_logs WHERE entity_id = $1",
    )
    .bind(account)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actor, Some(support));
    assert_eq!(action, "ACCOUNT_BLOCKED");
    assert_eq!(reason, "Suspected compromised credentials");
}

#[sqlx::test]
async fn support_unblocks_account_with_reason_and_audits(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account, _) = common::register_customer(&app, "01000000403").await;
    let (support, token) = common::register_support(&app, &pool, "01000000404").await;
    sqlx::query("UPDATE accounts SET is_blocked = true WHERE id = $1")
        .bind(account)
        .execute(&pool)
        .await
        .unwrap();

    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/support/accounts/{account}/block"),
            Some(&token),
            Some(json!({"blocked": false, "reason": "Identity verified by support"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let blocked: bool = sqlx::query_scalar("SELECT is_blocked FROM accounts WHERE id = $1")
        .bind(account)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!blocked);

    let (actor, action): (Option<Uuid>, String) =
        sqlx::query_as("SELECT actor_account_id, action FROM audit_logs WHERE entity_id = $1")
            .bind(account)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(actor, Some(support));
    assert_eq!(action, "ACCOUNT_UNBLOCKED");
}

#[sqlx::test]
async fn block_requires_a_non_empty_reason(pool: PgPool) {
    let app = common::app(pool.clone());
    let (account, _) = common::register_customer(&app, "01000000405").await;
    let (_, token) = common::register_support(&app, &pool, "01000000406").await;

    for reason in ["", "   "] {
        let (status, body) = common::send(
            &app,
            common::json_request(
                "PATCH",
                &format!("/support/accounts/{account}/block"),
                Some(&token),
                Some(json!({"blocked": true, "reason": reason})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }

    let blocked: bool = sqlx::query_scalar("SELECT is_blocked FROM accounts WHERE id = $1")
        .bind(account)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!blocked);
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE entity_id = $1")
        .bind(account)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audits, 0);
}

#[sqlx::test]
async fn block_requires_support_or_admin(pool: PgPool) {
    let app = common::app(pool.clone());
    let (target, _) = common::register_customer(&app, "01000000407").await;
    let (_, token) = common::register_customer(&app, "01000000408").await;
    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/support/accounts/{target}/block"),
            Some(&token),
            Some(json!({"blocked": true, "reason": "not my job"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

#[sqlx::test]
async fn block_unknown_account_is_not_found(pool: PgPool) {
    let app = common::app(pool.clone());
    let (_, token) = common::register_support(&app, &pool, "01000000409").await;
    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/support/accounts/{}/block", Uuid::new_v4()),
            Some(&token),
            Some(json!({"blocked": true, "reason": "no such account"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[sqlx::test]
async fn block_without_token_is_unauthorized(pool: PgPool) {
    let app = common::app(pool.clone());
    let (target, _) = common::register_customer(&app, "01000000410").await;
    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/support/accounts/{target}/block"),
            None,
            Some(json!({"blocked": true, "reason": "no token"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
}

#[sqlx::test]
async fn block_rejects_reason_over_1000(pool: PgPool) {
    let app = common::app(pool.clone());
    let (target, _) = common::register_customer(&app, "01000000411").await;
    let (_, token) = common::register_support(&app, &pool, "01000000412").await;

    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/support/accounts/{target}/block"),
            Some(&token),
            Some(json!({"blocked": true, "reason": "r".repeat(1001)})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let blocked: bool = sqlx::query_scalar("SELECT is_blocked FROM accounts WHERE id = $1")
        .bind(target)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!blocked);
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE entity_id = $1")
        .bind(target)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audits, 0);
}

#[sqlx::test]
async fn verify_rejects_reason_over_1000(pool: PgPool) {
    let app = common::app(pool.clone());
    let (target, _) = common::register_customer(&app, "01000000413").await;
    let (_, token) = common::register_support(&app, &pool, "01000000414").await;

    let (status, body) = common::send(
        &app,
        common::json_request(
            "PATCH",
            &format!("/accounts/{target}/verify"),
            Some(&token),
            Some(json!({"reason": "r".repeat(1001)})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let level: String = sqlx::query_scalar("SELECT verification_level FROM accounts WHERE id = $1")
        .bind(target)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(level, "BASIC");
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE entity_id = $1")
        .bind(target)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audits, 0);
}
