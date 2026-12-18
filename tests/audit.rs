//! FR-25 / NFR-5: audit rows are written inside the caller's transaction.
mod common;

use paylink::audit::{ActorType, AuditEntry, record};
use sqlx::PgPool;
use uuid::Uuid;

fn entry(actor_account_id: Option<Uuid>, actor_type: ActorType, entity_id: Uuid) -> AuditEntry {
    AuditEntry {
        actor_account_id,
        actor_type,
        action: "TEST_ACTION".into(),
        entity_type: "ACCOUNT".into(),
        entity_id,
        reason: "test reason".into(),
    }
}

#[sqlx::test]
async fn record_writes_row_in_caller_transaction(pool: PgPool) {
    let account = common::insert_customer(&pool, "01000000101").await;
    let entity_id = Uuid::new_v4();

    let mut tx = pool.begin().await.unwrap();
    record(&mut tx, entry(Some(account), ActorType::User, entity_id))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let row: (Option<Uuid>, String, String, String, String) = sqlx::query_as(
        "SELECT actor_account_id, actor_type, action, entity_type, reason
         FROM audit_logs WHERE entity_id = $1",
    )
    .bind(entity_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(row.0, Some(account));
    assert_eq!(row.1, "USER");
    assert_eq!(row.2, "TEST_ACTION");
    assert_eq!(row.3, "ACCOUNT");
    assert_eq!(row.4, "test reason");
}

#[sqlx::test]
async fn rolled_back_record_leaves_no_row(pool: PgPool) {
    let entity_id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    record(&mut tx, entry(None, ActorType::System, entity_id))
        .await
        .unwrap();
    tx.rollback().await.unwrap();

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE entity_id = $1")
        .bind(entity_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test]
async fn user_actor_requires_account_id(pool: PgPool) {
    let mut tx = pool.begin().await.unwrap();
    let result = record(&mut tx, entry(None, ActorType::User, Uuid::new_v4())).await;
    assert!(
        result.is_err(),
        "a USER audit row without an actor_account_id must be rejected"
    );
    tx.rollback().await.unwrap();

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test]
async fn system_actor_stores_null_account(pool: PgPool) {
    let entity_id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    record(&mut tx, entry(None, ActorType::System, entity_id))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let actor: Option<Uuid> =
        sqlx::query_scalar("SELECT actor_account_id FROM audit_logs WHERE entity_id = $1")
            .bind(entity_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(actor, None);
}

#[sqlx::test]
async fn biller_actor_stores_null_account(pool: PgPool) {
    let entity_id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    record(&mut tx, entry(None, ActorType::Biller, entity_id))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let (actor, actor_type): (Option<Uuid>, String) =
        sqlx::query_as("SELECT actor_account_id, actor_type FROM audit_logs WHERE entity_id = $1")
            .bind(entity_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(actor, None);
    assert_eq!(actor_type, "BILLER");
}
