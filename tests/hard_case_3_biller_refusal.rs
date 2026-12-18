//! Hard Case #3: AquaCo refuses -> Failed -> Refunded, hold released, clear reason.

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
         VALUES ('AquaCo', 'AQUACO', 'SOAP', 'aquaco')
         RETURNING id",
    )
    .fetch_one(db)
    .await
    .unwrap();

    sqlx::query_scalar(
        "INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount)
         VALUES ($1, 'Water Bill', '[\"account_number\"]'::jsonb, 5.00, 10000.00)
         RETURNING id",
    )
    .bind(biller_id)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test]
async fn hard_case_3_refusal_refunds_releases_hold_and_publishes_reason(db: PgPool) {
    let service_id = seed_service(&db).await;
    let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
    let fees = FakeFees { fee: dec!(2.50) };
    let biller = FakeBiller::new(FakeBillerBehaviour::Refuse {
        code: "AQ-102".into(),
    });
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

    let payment = execute_payment(
        &db,
        ExecutePaymentInput {
            customer_account_id: SYSTEM_ACCOUNT_ID,
            agent_account_id: None,
            biller_service_id: service_id,
            idempotency_key: "hc3-refusal".into(),
            bill_amount: dec!(120.00),
            biller_input_data: json!({"account_number": "W-1001"}),
            verification_level: VerificationLevel::Verified,
            is_blocked: false,
            blocked_until: None,
        },
        &deps,
    )
    .await
    .unwrap();

    assert_eq!(payment.status, PaymentStatus::Refunded);
    assert_eq!(payment.biller_response_code.as_deref(), Some("AQ-102"));

    // Hold fully released back to available
    let balance = wallet.balance_of(SYSTEM_ACCOUNT_ID);
    assert_eq!(balance.available, dec!(500.00));
    assert_eq!(balance.held, dec!(0));

    // Notification event carries the clear reason
    let published = events.published.lock().unwrap();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0].status, PaymentStatus::Refunded);
    assert_eq!(published[0].reason.as_deref(), Some("AQ-102"));
}
