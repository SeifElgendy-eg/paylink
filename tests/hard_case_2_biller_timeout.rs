//! Hard Case #2: Biller timeout -> Unknown, money stays held, "processing" notification.

use chrono::{Duration, TimeZone, Utc};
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
async fn hard_case_2_timeout_marks_unknown_keeps_hold_and_notifies_processing(db: PgPool) {
    let service_id = seed_service(&db).await;
    let t0 = Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap();
    let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
    let fees = FakeFees { fee: dec!(2.50) };
    let biller = FakeBiller::new(FakeBillerBehaviour::Timeout);
    let events = InMemoryPublisher::default();
    let clock = FixedClock::at(t0);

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
            idempotency_key: "hc2-timeout".into(),
            bill_amount: dec!(100.00),
            biller_input_data: json!({"meter_number": "12345678"}),
            verification_level: VerificationLevel::Verified,
            is_blocked: false,
            blocked_until: None,
        },
        &deps,
    )
    .await
    .unwrap();

    assert_eq!(payment.status, PaymentStatus::Unknown);
    assert_eq!(payment.next_requery_at, Some(t0 + Duration::minutes(1)));

    // Money stays held (not captured, not released)
    let balance = wallet.balance_of(SYSTEM_ACCOUNT_ID);
    assert_eq!(balance.held, dec!(102.50));
    assert_eq!(balance.available, dec!(397.50));

    // "processing" notification event published
    let published = events.published.lock().unwrap();
    assert_eq!(published.len(), 1);
    assert_eq!(published[0].status, PaymentStatus::Unknown);
    assert!(
        published[0]
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("processing")
    );
}
