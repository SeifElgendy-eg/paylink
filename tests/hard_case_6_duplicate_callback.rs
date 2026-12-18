//! Hard Case #6: TopUpNet calls back "success" twice -> completes once, second ignored.

use chrono::{TimeZone, Utc};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use paylink::accounts_wallet::{SYSTEM_ACCOUNT_ID, VerificationLevel};
use paylink::payment_processing::service::{
    ExecutePaymentInput, PaymentDeps, execute_payment, handle_topupnet_callback,
};
use paylink::payment_processing::{PaymentStatus, ResolutionSource};
use paylink::shared::clock::FixedClock;
use paylink::shared::events::InMemoryPublisher;
use paylink::shared::money::dec;
use paylink::testing::{AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet};

async fn seed_service(db: &PgPool) -> Uuid {
    let biller_id: Uuid = sqlx::query_scalar(
        "INSERT INTO billers (name, code, protocol, adapter_key)
         VALUES ('TopUpNet', 'TOPUPNET', 'REST_ASYNC', 'topupnet')
         RETURNING id",
    )
    .fetch_one(db)
    .await
    .unwrap();

    sqlx::query_scalar(
        "INSERT INTO biller_services (biller_id, name, required_fields, min_amount, max_amount)
         VALUES ($1, 'Mobile Top-Up', '[\"phone_number\"]'::jsonb, 5.00, 10000.00)
         RETURNING id",
    )
    .bind(biller_id)
    .fetch_one(db)
    .await
    .unwrap()
}

#[sqlx::test]
async fn hard_case_6_duplicate_topupnet_callback_completes_once(db: PgPool) {
    let service_id = seed_service(&db).await;
    let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
    let fees = FakeFees { fee: dec!(1.00) };
    let biller = FakeBiller::new(FakeBillerBehaviour::Pending);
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

    let pending = execute_payment(
        &db,
        ExecutePaymentInput {
            customer_account_id: SYSTEM_ACCOUNT_ID,
            agent_account_id: None,
            biller_service_id: service_id,
            idempotency_key: "hc6-topup".into(),
            bill_amount: dec!(50.00),
            biller_input_data: json!({"phone_number": "01012345678"}),
            verification_level: VerificationLevel::Verified,
            is_blocked: false,
            blocked_until: None,
        },
        &deps,
    )
    .await
    .unwrap();
    assert_eq!(pending.status, PaymentStatus::SentToBiller);

    let payload = json!({
        "transaction_id": "TN-0c41d2",
        "reference": pending.reference,
        "status": "success",
        "error_code": null
    });

    let first = handle_topupnet_callback(&db, &payload, &deps)
        .await
        .unwrap();
    assert!(!first.duplicate);
    assert_eq!(first.payment.status, PaymentStatus::Completed);
    assert_eq!(first.payment.resolved_by, Some(ResolutionSource::Callback));

    let second = handle_topupnet_callback(&db, &payload, &deps)
        .await
        .unwrap();
    assert!(second.duplicate);
    assert_eq!(second.payment.status, PaymentStatus::Completed);

    // Only one capture and one event published
    let captures = wallet
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.kind == "capture")
        .count();
    assert_eq!(captures, 1);
    assert_eq!(events.published.lock().unwrap().len(), 1);
}
