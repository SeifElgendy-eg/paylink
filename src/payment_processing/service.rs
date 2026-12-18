//! Payment Processing core engine — OWNER: Track 3.
//! Depends only on module traits (`WalletService`, `FeeService`, `FraudChecker`,
//! `BillerAdapter`, `EventPublisher`, `Clock`) so every flow is testable with fakes.


use crate::accounts_wallet::{LedgerEntryType, SYSTEM_ACCOUNT_ID, VerificationLevel, WalletService};
use crate::biller_integration::{BillerOutcome, PaymentRequest};
use crate::fraud_checks::{FraudChecker, FraudContext};
use crate::payment_processing::{PaymentStatus, ResolutionSource};
use crate::shared::clock::Clock;
use crate::shared::events::{EventPublisher, PaymentEvent};

use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::biller_integration::{BillerAdapter, BillerError};
use sha2::{Digest, Sha256};
use crate::fees_commissions::FeeService;
use crate::shared::error::{AppError, AppResult};
use crate::shared::money::Money;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InquiryResponse {
    pub bill_amount: Money,
    pub service_fee: Money,
    pub total_amount: Money,
    pub customer_name: Option<String>,
}

/// FR-8: ask the biller for the amount due (unless the customer supplied it,
/// e.g. mobile top-up), then ask `FeeService` for the fee and total.
pub async fn inquire_payment(
    db: &PgPool,
    service_id: Uuid,
    fields: &Value,
    supplied_amount: Option<Money>,
    biller: &dyn BillerAdapter,
    fees: &dyn FeeService,
) -> AppResult<InquiryResponse> {
    let (bill_amount, customer_name) = match supplied_amount {
        Some(amount) => (amount, None),
        None => {
            let quote = biller.inquire(fields).await.map_err(|err| match err {
                BillerError::BadResponse(msg) => AppError::BadRequest(msg),
                BillerError::Timeout => AppError::Internal("biller inquiry timed out".into()),
                BillerError::Unreachable(msg) => AppError::Internal(msg),
            })?;
            (quote.bill_amount, quote.customer_name)
        }
    };

    let fee_quote = fees.quote(db, service_id, bill_amount).await?;

    Ok(InquiryResponse {
        bill_amount: fee_quote.bill_amount,
        service_fee: fee_quote.service_fee,
        total_amount: fee_quote.total_amount,
        customer_name,
    })
}


/// FR-10: 64-char lowercase hex SHA-256 of the payment request fields.
/// Stored in `payments.request_hash` to detect same Idempotency-Key + different body (409).
pub fn compute_request_hash(
    biller_service_id: Uuid,
    bill_amount: Money,
    biller_input_data: &Value,
) -> String {
    let canonical = serde_json::json!({
        "biller_service_id": biller_service_id,
        "bill_amount": bill_amount.normalize().to_string(),
        "biller_input_data": biller_input_data,
    });
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string().as_bytes());
    hex::encode(hasher.finalize())
}

/// FR-13: Unknown payment re-query backoff schedule:
/// - retry 0 -> +1 min
/// - retry 1 -> +5 min
/// - retry 2 -> +15 min
/// - retry >= 3 -> None (wait for nightly reconciliation)
pub fn next_requery_at(retry_count: i16, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let delay_mins = match retry_count {
        0 => 1,
        1 => 5,
        2 => 15,
        _ => return None,
    };
    Some(now + chrono::Duration::minutes(delay_mins))
}

pub struct PaymentDeps<'a> {
    pub wallet: &'a dyn WalletService,
    pub fees: &'a dyn FeeService,
    pub fraud: &'a dyn FraudChecker,
    pub biller: &'a dyn BillerAdapter,
    pub events: &'a dyn EventPublisher,
    pub clock: &'a dyn Clock,
}

#[derive(Debug, Clone)]
pub struct ExecutePaymentInput {
    pub customer_account_id: Uuid,
    pub agent_account_id: Option<Uuid>,
    pub biller_service_id: Uuid,
    pub idempotency_key: String,
    pub bill_amount: Money,
    pub biller_input_data: Value,
    pub verification_level: VerificationLevel,
    pub is_blocked: bool,
    pub blocked_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct PaymentRecord {
    pub id: Uuid,
    pub customer_account_id: Uuid,
    pub agent_account_id: Option<Uuid>,
    pub biller_service_id: Uuid,
    pub reference: String,
    pub idempotency_key: String,
    pub request_hash: String,
    pub bill_amount: Money,
    pub service_fee: Money,
    pub total_amount: Money,
    pub status: PaymentStatus,
    pub failure_reason: Option<String>,
    pub biller_reference: Option<String>,
    pub biller_response_code: Option<String>,
    pub resolved_by: Option<ResolutionSource>,
    pub retry_count: i16,
    pub next_requery_at: Option<DateTime<Utc>>,
}

pub async fn execute_payment(
    _db: &PgPool,
    _input: ExecutePaymentInput,
    _deps: &PaymentDeps<'_>,
) -> AppResult<PaymentRecord> {
    todo!("Track 3: TDD FR-9/10/12 execute_payment")
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use serde_json::json;
    use sqlx::postgres::PgPoolOptions;

    use crate::biller_integration::{BillQuote, BillerError, BillerResult, PaymentRequest};
    use crate::fees_commissions::FeeQuote;
    use crate::shared::error::AppError;
    use crate::shared::money::dec;

    struct FakeBiller {
        quote: Result<BillQuote, String>,
    }

    #[async_trait]
    impl BillerAdapter for FakeBiller {
        async fn inquire(&self, _fields: &Value) -> Result<BillQuote, BillerError> {
            match &self.quote {
                Ok(q) => Ok(q.clone()),
                Err(msg) => Err(BillerError::BadResponse(msg.clone())),
            }
        }
        async fn pay(&self, _request: &PaymentRequest) -> Result<BillerResult, BillerError> {
            unreachable!()
        }
        async fn query_status(
            &self,
            _payment_reference: &str,
        ) -> Result<BillerResult, BillerError> {
            unreachable!()
        }
    }

    struct FakeFees {
        fee: Money,
    }

    #[async_trait]
    impl FeeService for FakeFees {
        async fn quote(
            &self,
            _db: &PgPool,
            _service_id: Uuid,
            bill_amount: Money,
        ) -> AppResult<FeeQuote> {
            Ok(FeeQuote {
                bill_amount,
                service_fee: self.fee,
                total_amount: bill_amount + self.fee,
            })
        }

        fn agent_commission(&self, service_fee: Money) -> Money {
            service_fee * dec!(0.40)
        }
    }

    fn lazy_pool() -> PgPool {
        PgPoolOptions::new()
            .connect_lazy("postgres://localhost/paylink")
            .expect("lazy pool")
    }

    #[tokio::test]
    async fn inquiry_returns_amount_fee_total_and_customer_name() {
        let biller = FakeBiller {
            quote: Ok(BillQuote {
                bill_amount: dec!(350.00),
                customer_name: Some("Ahmed Ali".into()),
            }),
        };
        let fees = FakeFees { fee: dec!(2.50) };

        let res = inquire_payment(
            &lazy_pool(),
            Uuid::new_v4(),
            &json!({"meter_number": "12345678"}),
            None,
            &biller,
            &fees,
        )
        .await
        .unwrap();

        assert_eq!(res.bill_amount, dec!(350.00));
        assert_eq!(res.service_fee, dec!(2.50));
        assert_eq!(res.total_amount, dec!(352.50));
        assert_eq!(res.customer_name.as_deref(), Some("Ahmed Ali"));
    }

    #[tokio::test]
    async fn inquiry_with_supplied_amount_skips_biller_and_quotes_fee() {
        let biller = FakeBiller {
            quote: Err("TopUpNet does not support inquiry".into()),
        };
        let fees = FakeFees { fee: dec!(1.00) };

        let res = inquire_payment(
            &lazy_pool(),
            Uuid::new_v4(),
            &json!({"phone_number": "01012345678"}),
            Some(dec!(50.00)),
            &biller,
            &fees,
        )
        .await
        .unwrap();

        assert_eq!(res.bill_amount, dec!(50.00));
        assert_eq!(res.service_fee, dec!(1.00));
        assert_eq!(res.total_amount, dec!(51.00));
        assert_eq!(res.customer_name, None);
    }

    #[tokio::test]
    async fn inquiry_maps_biller_refusal_to_bad_request() {
        let biller = FakeBiller {
            quote: Err("E100 Meter not found".into()),
        };
        let fees = FakeFees { fee: dec!(2.50) };

        let err = inquire_payment(
            &lazy_pool(),
            Uuid::new_v4(),
            &json!({"meter_number": "000"}),
            None,
            &biller,
            &fees,
        )
        .await
        .unwrap_err();

        assert!(matches!(err, AppError::BadRequest(msg) if msg.contains("E100")));
    }

    #[test]
    fn request_hash_is_64_hex_chars_and_detects_body_changes() {
        let service_id = Uuid::new_v4();
        let fields = json!({"meter_number": "12345678"});

        let h1 = compute_request_hash(service_id, dec!(350.00), &fields);
        let h2 = compute_request_hash(service_id, dec!(350.00), &fields);
        let h_diff_amount = compute_request_hash(service_id, dec!(351.00), &fields);
        let h_diff_fields =
            compute_request_hash(service_id, dec!(350.00), &json!({"meter_number": "99999999"}));

        assert_eq!(h1.len(), 64);
        assert_eq!(h1, h2);
        assert_ne!(h1, h_diff_amount);
        assert_ne!(h1, h_diff_fields);
    }

    #[test]
    fn requery_schedule_is_1_5_15_min_then_none_for_reconciliation() {
        use crate::shared::clock::{Clock, FixedClock};
        use chrono::{Duration, TimeZone};

        let t0 = chrono::Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap();
        let clock = FixedClock::at(t0);

        let r1 = next_requery_at(0, clock.now()).unwrap();
        assert_eq!(r1, t0 + Duration::minutes(1));

        clock.advance(Duration::minutes(1));
        let r2 = next_requery_at(1, clock.now()).unwrap();
        assert_eq!(r2, clock.now() + Duration::minutes(5));

        clock.advance(Duration::minutes(5));
        let r3 = next_requery_at(2, clock.now()).unwrap();
        assert_eq!(r3, clock.now() + Duration::minutes(15));

        clock.advance(Duration::minutes(15));
        assert_eq!(next_requery_at(3, clock.now()), None);
    }

    async fn seeded_service_id(db: &PgPool) -> Uuid {
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM biller_services LIMIT 1")
            .fetch_one(db)
            .await
            .expect("migrations seed at least one biller_service")
    }

    fn sample_input(service_id: Uuid, key: &str, amount: Money) -> ExecutePaymentInput {
        ExecutePaymentInput {
            customer_account_id: SYSTEM_ACCOUNT_ID,
            agent_account_id: None,
            biller_service_id: service_id,
            idempotency_key: key.into(),
            bill_amount: amount,
            biller_input_data: json!({"meter_number": "12345678"}),
            verification_level: VerificationLevel::Verified,
            is_blocked: false,
            blocked_until: None,
        }
    }

    #[sqlx::test]
    async fn execute_payment_happy_path_captures_credits_fee_and_publishes_event(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet};
        use chrono::TimeZone;

        let service_id = seeded_service_id(&db).await;
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Succeed);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(chrono::Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap());

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let payment = execute_payment(&db, sample_input(service_id, "key-1", dec!(100.00)), &deps)
            .await
            .unwrap();

        assert_eq!(payment.status, PaymentStatus::Completed);
        assert_eq!(payment.resolved_by, Some(ResolutionSource::Direct));
        assert_eq!(payment.total_amount, dec!(102.50));
        assert_eq!(*biller.pay_calls.lock().unwrap(), 1);

        let published = events.published.lock().unwrap();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].status, PaymentStatus::Completed);
    }

    #[sqlx::test]
    async fn idempotency_returns_first_result_and_rejects_different_body_with_409(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet};
        use chrono::TimeZone;

        let service_id = seeded_service_id(&db).await;
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Succeed);
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(chrono::Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap());

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let first = execute_payment(&db, sample_input(service_id, "dup-key", dec!(100.00)), &deps)
            .await
            .unwrap();
        let second = execute_payment(&db, sample_input(service_id, "dup-key", dec!(100.00)), &deps)
            .await
            .unwrap();

        assert_eq!(first.id, second.id);
        assert_eq!(*biller.pay_calls.lock().unwrap(), 1);

        let conflict = execute_payment(&db, sample_input(service_id, "dup-key", dec!(200.00)), &deps)
            .await
            .unwrap_err();
        assert!(matches!(conflict, AppError::Conflict(_)));
    }

    #[sqlx::test]
    async fn biller_refusal_transitions_failed_to_refunded_and_releases_hold(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet};
        use chrono::TimeZone;

        let service_id = seeded_service_id(&db).await;
        let wallet = FakeWallet::with_balance(SYSTEM_ACCOUNT_ID, dec!(500.00));
        let fees = FakeFees { fee: dec!(2.50) };
        let biller = FakeBiller::new(FakeBillerBehaviour::Refuse {
            code: "AQ-102".into(),
        });
        let events = InMemoryPublisher::default();
        let clock = FixedClock::at(chrono::Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap());

        let deps = PaymentDeps {
            wallet: &wallet,
            fees: &fees,
            fraud: &AllowAllFraud,
            biller: &biller,
            events: &events,
            clock: &clock,
        };

        let payment = execute_payment(&db, sample_input(service_id, "ref-key", dec!(100.00)), &deps)
            .await
            .unwrap();

        assert_eq!(payment.status, PaymentStatus::Refunded);
        assert_eq!(payment.biller_response_code.as_deref(), Some("AQ-102"));
        assert_eq!(wallet.balance_of(SYSTEM_ACCOUNT_ID).available, dec!(500.00));
        assert_eq!(wallet.balance_of(SYSTEM_ACCOUNT_ID).held, dec!(0));
    }

    #[sqlx::test]
    async fn biller_timeout_transitions_to_unknown_keeps_hold_and_schedules_requery(db: PgPool) {
        use crate::shared::clock::FixedClock;
        use crate::shared::events::InMemoryPublisher;
        use crate::testing::{AllowAllFraud, FakeBiller, FakeBillerBehaviour, FakeFees, FakeWallet};
        use chrono::{Duration, TimeZone};

        let service_id = seeded_service_id(&db).await;
        let t0 = chrono::Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap();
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

        let payment = execute_payment(&db, sample_input(service_id, "to-key", dec!(100.00)), &deps)
            .await
            .unwrap();

        assert_eq!(payment.status, PaymentStatus::Unknown);
        assert_eq!(payment.next_requery_at, Some(t0 + Duration::minutes(1)));
        assert_eq!(wallet.balance_of(SYSTEM_ACCOUNT_ID).held, dec!(102.50));
        assert_eq!(events.published.lock().unwrap()[0].status, PaymentStatus::Unknown);
    }
}
