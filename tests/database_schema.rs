//! Step 0: the schema itself enforces these rules, whatever the Rust code does.
//! Each `#[sqlx::test]` gets a fresh database with every migration applied.

use sqlx::PgPool;
use uuid::Uuid;

const SYSTEM_ACCOUNT_ID: &str = "00000000-0000-0000-0000-000000000001";
const SYSTEM_WALLET_ID: &str = "00000000-0000-0000-0000-000000000002";

async fn insert_account(pool: &PgPool, phone: &str, email: &str) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO accounts (full_name, phone_number, email, password_hash, role, verification_level)
         VALUES ('Test User', $1, $2, 'hash', 'CUSTOMER', 'BASIC') RETURNING id",
    )
    .bind(phone)
    .bind(email)
    .fetch_one(pool)
    .await
}

async fn insert_biller_service(pool: &PgPool) -> Uuid {
    let biller_id: Uuid = sqlx::query_scalar(
        "INSERT INTO billers (name, code, protocol, adapter_key, is_active)
         VALUES ('Schema Test Biller', 'SCHEMA_TEST', 'REST', 'schema_test', true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount, is_active)
         VALUES ($1, 'Bill', '[]', 1.00, 1000.00, true) RETURNING id",
    )
    .bind(biller_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn insert_payment(
    pool: &PgPool,
    customer: Uuid,
    service: Uuid,
    idempotency_key: &str,
    status: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO payments (customer_account_id, biller_service_id, reference, idempotency_key,
             request_hash, biller_input_data, bill_amount, service_fee, total_amount, status)
         VALUES ($1, $2, $3, $4, repeat('a', 64), '{}', 100.00, 2.50, 102.50, $5) RETURNING id",
    )
    .bind(customer)
    .bind(service)
    .bind(Uuid::new_v4().to_string())
    .bind(idempotency_key)
    .bind(status)
    .fetch_one(pool)
    .await
}

#[sqlx::test]
async fn migrations_create_every_table(pool: PgPool) {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = 'public' AND table_name <> '_sqlx_migrations' ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    let mut expected = vec![
        "accounts",
        "audit_logs",
        "biller_services",
        "billers",
        "commissions",
        "fee_rules",
        "fraud_rules",
        "ledger_entries",
        "notifications",
        "payments",
        "promotions",
        "reconciliation_discrepancies",
        "reconciliation_reports",
        "refund_requests",
        "top_ups",
        "wallets",
    ];
    expected.sort();
    assert_eq!(tables, expected);
}

#[sqlx::test]
async fn duplicate_phone_is_rejected(pool: PgPool) {
    insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();
    let duplicate = insert_account(&pool, "01000000001", "b@example.com").await;
    assert!(duplicate.is_err(), "same phone number must be rejected");
}

#[sqlx::test]
async fn duplicate_email_is_rejected(pool: PgPool) {
    insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();
    let duplicate = insert_account(&pool, "01000000002", "a@example.com").await;
    assert!(duplicate.is_err(), "same email must be rejected");
}

#[sqlx::test]
async fn same_customer_same_idempotency_key_is_rejected(pool: PgPool) {
    let customer = insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();
    let service = insert_biller_service(&pool).await;

    insert_payment(&pool, customer, service, "key-1", "INITIATED")
        .await
        .unwrap();
    let duplicate = insert_payment(&pool, customer, service, "key-1", "INITIATED").await;
    assert!(
        duplicate.is_err(),
        "same customer + same key must be rejected"
    );
}

#[sqlx::test]
async fn different_customers_may_use_the_same_idempotency_key(pool: PgPool) {
    let first = insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();
    let second = insert_account(&pool, "01000000002", "b@example.com")
        .await
        .unwrap();
    let service = insert_biller_service(&pool).await;

    insert_payment(&pool, first, service, "key-1", "INITIATED")
        .await
        .unwrap();
    insert_payment(&pool, second, service, "key-1", "INITIATED")
        .await
        .expect("a different customer may reuse the key");
}

#[sqlx::test]
async fn invalid_payment_status_is_rejected(pool: PgPool) {
    let customer = insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();
    let service = insert_biller_service(&pool).await;

    let result = insert_payment(&pool, customer, service, "key-1", "Funds_Held").await;
    assert!(
        result.is_err(),
        "status must be one of the PaymentStatus values"
    );
}

#[sqlx::test]
async fn audit_logs_are_append_only(pool: PgPool) {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO audit_logs (actor_type, action, entity_type, entity_id, reason)
         VALUES ('SYSTEM', 'TEST', 'payment', gen_random_uuid(), 'schema test') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let update = sqlx::query("UPDATE audit_logs SET reason = 'changed' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await;
    assert!(update.is_err(), "UPDATE on audit_logs must fail");

    let delete = sqlx::query("DELETE FROM audit_logs WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await;
    assert!(delete.is_err(), "DELETE on audit_logs must fail");
}

#[sqlx::test]
async fn system_account_and_revenue_wallet_are_seeded(pool: PgPool) {
    let account_id = Uuid::parse_str(SYSTEM_ACCOUNT_ID).unwrap();
    let wallet_id = Uuid::parse_str(SYSTEM_WALLET_ID).unwrap();

    let wallet_owner: Uuid = sqlx::query_scalar("SELECT account_id FROM wallets WHERE id = $1")
        .bind(wallet_id)
        .fetch_one(&pool)
        .await
        .expect("PayLink revenue wallet must exist");
    assert_eq!(wallet_owner, account_id);

    let role: String = sqlx::query_scalar("SELECT role FROM accounts WHERE id = $1")
        .bind(account_id)
        .fetch_one(&pool)
        .await
        .expect("SYSTEM account must exist");
    assert_eq!(role, "CUSTOMER");
}
