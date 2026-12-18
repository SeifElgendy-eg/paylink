//! Hard Case #1: Duplicate payment request -> one charge, same response (FR-10).

use chrono::{TimeZone, Utc};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use paylink::accounts_wallet::{SYSTEM_ACCOUNT_ID, VerificationLevel};
use paylink::payment_processing::PaymentStatus;
use paylink::payment_processing::service::{ExecutePaymentInput, PaymentDeps, execute_payment};
use paylink::shared::clock::FixedClock;
use paylink::shared::events::InMemoryPublisher;
use paylink::shared::money::dec;
use paylink::testing::{AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet};

async fn seed_service(db: &PgPool) -> Uuid {
    let biller_id: Uuid = sqlx::query_scalar(
        "INSERT INTO billers (name, code, protocol, adapter_key)
         VALUES ('ElectroCo', 'ELECTROCO', 'REST', 'electroco_v1')
         RETURNING id",
    )
    .fetch_one(db)
    .await
    .unwrap();

    sqlx::query_scalar(
        "INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount)
         VALUES ($1, 'Electricity Bill', '[\"meter_number\"]'::jsonb, 5.00, 10000.00)
         RETURNING id",
    )
    .bind(biller_id)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test]
async fn hard_case_1_duplicate_request_charges_once_and_returns_same_response(db: PgPool) {
    let service_id = seed_service(&db).await;
    let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
    let fees = FakeFees { fee: dec!(2.50) };
    let biller = FakeBiller::new(FakeBillerBehaviour::Succeed);
    let events = InMemoryPublisher::default();
    let clock = FixedClock::at(Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap());

    let deps = PaymentDeps {
        wallet: &wallet,
        fees: &fees,
        fraud: &AllowAllFraud,
        biller: &biller,
        events: &events,
        clock: &clock,
    };

    let input = ExecutePaymentInput {
        customer_account_id: SYSTEM_ACCOUNT_ID,
        agent_account_id: None,
        biller_service_id: service_id,
        idempotency_key: "hc1-same-key".into(),
        bill_amount: dec!(100.00),
        biller_input_data: json!({"meter_number": "12345678"}),
        verification_level: VerificationLevel::Verified,
        is_blocked: false,
        blocked_until: None,
    };

    let first = execute_payment(&db, input.clone(), &deps).await.unwrap();
    let second = execute_payment(&db, input, &deps).await.unwrap();

    assert_eq!(first.id, second.id);
    assert_eq!(first.reference, second.reference);
    assert_eq!(first.status, PaymentStatus::Completed);
    assert_eq!(*biller.pay_calls.lock().unwrap(), 1);
    assert_eq!(events.published.lock().unwrap().len(), 1);

    let captures = wallet
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.kind == "capture")
        .count();
    assert_eq!(captures, 1);
}
