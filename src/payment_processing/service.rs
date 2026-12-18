//! Payment Processing core engine — OWNER: Track 3.
//! Depends only on module traits (`WalletService`, `FeeService`, `FraudChecker`,
//! `BillerAdapter`, `EventPublisher`, `Clock`) so every flow is testable with fakes.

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
}
