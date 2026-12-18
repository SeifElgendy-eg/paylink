//! Step 0: the schema itself enforces these rules, whatever the Rust code does.
//! Each `#[sqlx::test]` gets a fresh database with every migration applied.

use paylink::accounts_wallet::{SYSTEM_ACCOUNT_ID, SYSTEM_WALLET_ID};
use sqlx::PgPool;
use uuid::Uuid;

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

    let truncate = sqlx::query("TRUNCATE audit_logs").execute(&pool).await;
    assert!(truncate.is_err(), "TRUNCATE on audit_logs must fail");
}

#[sqlx::test]
async fn system_account_and_revenue_wallet_are_seeded(pool: PgPool) {
    let wallet_owner: Uuid = sqlx::query_scalar("SELECT account_id FROM wallets WHERE id = $1")
        .bind(SYSTEM_WALLET_ID)
        .fetch_one(&pool)
        .await
        .expect("PayLink revenue wallet must exist");
    assert_eq!(wallet_owner, SYSTEM_ACCOUNT_ID);

    let role: String = sqlx::query_scalar("SELECT role FROM accounts WHERE id = $1")
        .bind(SYSTEM_ACCOUNT_ID)
        .fetch_one(&pool)
        .await
        .expect("SYSTEM account must exist");
    assert_eq!(role, "CUSTOMER");
}

async fn insert_ledger_entry(pool: &PgPool, amount: &str) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO ledger_entries (wallet_id, type, amount, reference)
         VALUES ($1, 'TOP_UP', $2::numeric, 'schema-test') RETURNING id",
    )
    .bind(SYSTEM_WALLET_ID)
    .bind(amount)
    .fetch_one(pool)
    .await
}

async fn insert_top_up(pool: &PgPool, amount: &str) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO top_ups (wallet_id, amount, method, reference)
         VALUES ($1, $2::numeric, 'SIMULATED_CARD', $3) RETURNING id",
    )
    .bind(SYSTEM_WALLET_ID)
    .bind(amount)
    .bind(Uuid::new_v4().to_string())
    .fetch_one(pool)
    .await
}

async fn insert_payment_with_amounts(
    pool: &PgPool,
    customer: Uuid,
    service: Uuid,
    bill_amount: &str,
    service_fee: &str,
    total_amount: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO payments (customer_account_id, biller_service_id, reference, idempotency_key,
             request_hash, biller_input_data, bill_amount, service_fee, total_amount, status)
         VALUES ($1, $2, $3, $3, repeat('a', 64), '{}', $4::numeric, $5::numeric, $6::numeric,
             'INITIATED') RETURNING id",
    )
    .bind(customer)
    .bind(service)
    .bind(Uuid::new_v4().to_string())
    .bind(bill_amount)
    .bind(service_fee)
    .bind(total_amount)
    .fetch_one(pool)
    .await
}

#[sqlx::test]
async fn ledger_amount_must_be_positive(pool: PgPool) {
    insert_ledger_entry(&pool, "10.00")
        .await
        .expect("positive amount is allowed");
    assert!(
        insert_ledger_entry(&pool, "0.00").await.is_err(),
        "zero must be rejected"
    );
    assert!(
        insert_ledger_entry(&pool, "-5.00").await.is_err(),
        "negative must be rejected"
    );
}

#[sqlx::test]
async fn top_up_amount_must_be_positive(pool: PgPool) {
    insert_top_up(&pool, "10.00")
        .await
        .expect("positive amount is allowed");
    assert!(
        insert_top_up(&pool, "0.00").await.is_err(),
        "zero must be rejected"
    );
    assert!(
        insert_top_up(&pool, "-5.00").await.is_err(),
        "negative must be rejected"
    );
}

#[sqlx::test]
async fn payment_amounts_cannot_be_negative(pool: PgPool) {
    let customer = insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();
    let service = insert_biller_service(&pool).await;

    insert_payment_with_amounts(&pool, customer, service, "100.00", "0.00", "100.00")
        .await
        .expect("zero fee is allowed");
    for (bill, fee, total) in [
        ("-1.00", "2.00", "1.00"),
        ("100.00", "-1.00", "99.00"),
        ("100.00", "0.00", "-1.00"),
    ] {
        let result = insert_payment_with_amounts(&pool, customer, service, bill, fee, total).await;
        assert!(
            result.is_err(),
            "negative amount ({bill}, {fee}, {total}) must be rejected"
        );
    }
}

#[sqlx::test]
async fn biller_service_min_must_not_exceed_max(pool: PgPool) {
    let service = insert_biller_service(&pool).await;
    let biller_id: Uuid = sqlx::query_scalar("SELECT biller_id FROM biller_services WHERE id = $1")
        .bind(service)
        .fetch_one(&pool)
        .await
        .unwrap();

    let result = sqlx::query(
        "INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount)
         VALUES ($1, 'Backwards', '[]', 500.00, 100.00)",
    )
    .bind(biller_id)
    .execute(&pool)
    .await;
    assert!(result.is_err(), "min_amount > max_amount must be rejected");
}

#[sqlx::test]
async fn promotion_must_end_after_it_starts(pool: PgPool) {
    let service = insert_biller_service(&pool).await;
    let biller_id: Uuid = sqlx::query_scalar("SELECT biller_id FROM biller_services WHERE id = $1")
        .bind(service)
        .fetch_one(&pool)
        .await
        .unwrap();
    let insert = |start: &'static str, end: &'static str| {
        sqlx::query(
            "INSERT INTO promotions (biller_id, start_date, end_date)
             VALUES ($1, $2::timestamptz, $3::timestamptz)",
        )
        .bind(biller_id)
        .bind(start)
        .bind(end)
        .execute(&pool)
    };

    insert("2026-12-01T00:00:00Z", "2026-12-31T00:00:00Z")
        .await
        .expect("end after start is allowed");
    assert!(
        insert("2026-12-31T00:00:00Z", "2026-12-01T00:00:00Z")
            .await
            .is_err(),
        "end before start must be rejected"
    );
    assert!(
        insert("2026-12-01T00:00:00Z", "2026-12-01T00:00:00Z")
            .await
            .is_err(),
        "end equal to start must be rejected"
    );
}

#[sqlx::test]
async fn fraud_rule_chain_order_is_unique(pool: PgPool) {
    // Migration 0008 seeds the default rules; start from an empty table so
    // this test checks only the constraint.
    sqlx::query("DELETE FROM fraud_rules")
        .execute(&pool)
        .await
        .unwrap();
    let insert = |rule_type: &'static str| {
        sqlx::query("INSERT INTO fraud_rules (rule_type, chain_order) VALUES ($1, 1)")
            .bind(rule_type)
            .execute(&pool)
    };

    insert("BLOCKED_ACCOUNT").await.unwrap();
    assert!(
        insert("VELOCITY").await.is_err(),
        "two rules with the same chain_order must be rejected"
    );
}

async fn insert_payment_ledger_entry(
    pool: &PgPool,
    payment: Uuid,
    entry_type: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO ledger_entries (wallet_id, payment_id, type, amount, reference)
         VALUES ($1, $2, $3, 102.50, 'schema-test') RETURNING id",
    )
    .bind(SYSTEM_WALLET_ID)
    .bind(payment)
    .bind(entry_type)
    .fetch_one(pool)
    .await
}

async fn insert_top_up_ledger_entry(pool: &PgPool, top_up: Uuid) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO ledger_entries (wallet_id, top_up_id, type, amount, reference)
         VALUES ($1, $2, 'TOP_UP', 10.00, 'schema-test') RETURNING id",
    )
    .bind(SYSTEM_WALLET_ID)
    .bind(top_up)
    .fetch_one(pool)
    .await
}

#[sqlx::test]
async fn second_final_charge_for_same_payment_is_rejected(pool: PgPool) {
    let customer = insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();
    let service = insert_biller_service(&pool).await;
    let payment = insert_payment(&pool, customer, service, "key-1", "COMPLETED")
        .await
        .unwrap();

    insert_payment_ledger_entry(&pool, payment, "HOLD")
        .await
        .unwrap();
    insert_payment_ledger_entry(&pool, payment, "FINAL_CHARGE")
        .await
        .expect("first final charge is allowed");
    assert!(
        insert_payment_ledger_entry(&pool, payment, "FINAL_CHARGE")
            .await
            .is_err(),
        "a second FINAL_CHARGE for the same payment must be rejected"
    );
}

#[sqlx::test]
async fn second_ledger_row_for_same_top_up_is_rejected(pool: PgPool) {
    let top_up = insert_top_up(&pool, "10.00").await.unwrap();

    insert_top_up_ledger_entry(&pool, top_up)
        .await
        .expect("first ledger row for the top-up is allowed");
    assert!(
        insert_top_up_ledger_entry(&pool, top_up).await.is_err(),
        "a second ledger row for the same top-up must be rejected"
    );
}

#[sqlx::test]
async fn payment_total_must_equal_bill_plus_fee(pool: PgPool) {
    let customer = insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();
    let service = insert_biller_service(&pool).await;

    insert_payment_with_amounts(&pool, customer, service, "100.00", "2.50", "102.50")
        .await
        .expect("total = bill + fee is allowed");
    let result =
        insert_payment_with_amounts(&pool, customer, service, "100.00", "2.50", "100.00").await;
    assert!(result.is_err(), "total != bill + fee must be rejected");
}

#[sqlx::test]
async fn user_audit_entry_needs_an_actor_account(pool: PgPool) {
    let insert = |actor: Option<Uuid>| {
        sqlx::query(
            "INSERT INTO audit_logs (actor_account_id, actor_type, action, entity_type, entity_id, reason)
             VALUES ($1, 'USER', 'TEST', 'account', gen_random_uuid(), 'schema test')",
        )
        .bind(actor)
        .execute(&pool)
    };
    let user = insert_account(&pool, "01000000001", "a@example.com")
        .await
        .unwrap();

    insert(Some(user))
        .await
        .expect("USER action with an account is allowed");
    assert!(
        insert(None).await.is_err(),
        "USER action without actor_account_id must be rejected"
    );
}
