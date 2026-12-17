//! In-memory fakes of the shared contracts, so every track can write and run
//! tests BEFORE the other tracks' real code is merged.
//!
//! Use in tests only. They follow the same rules as the real code (no negative
//! balance, exact decimals) but keep everything in memory.
//!
//! - `FakeWallet`     -> stands in for Track 1's `WalletService`
//! - `FakeFees`       -> stands in for Track 2's `FeeService`
//! - `AllowAllFraud` / `RejectAllFraud` -> Track 2's fraud chain
//! - `FakeBiller`     -> stands in for any `BillerAdapter` (Track 3/4)
//! - `shared::events::InMemoryPublisher` -> Track 4's publisher
//! - `shared::clock::FixedClock`         -> time

use async_trait::async_trait;
use serde_json::Value;
use sqlx::PgConnection;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

use crate::accounts_wallet::{LedgerEntryType, WalletBalance, WalletService};
use crate::biller_integration::{
    BillQuote, BillerAdapter, BillerError, BillerOutcome, BillerResult, PaymentRequest,
};
use crate::fees_commissions::{FeeQuote, FeeService};
use crate::fraud_checks::{FraudChecker, FraudContext, Rejection};
use crate::shared::error::{AppError, AppResult};
use crate::shared::money::{Money, dec, round_egp};

// ------------------------------------------------------------------ wallet

/// One recorded call, so tests can assert "held once, captured once".
#[derive(Debug, Clone, PartialEq)]
pub struct WalletCall {
    pub account_id: Uuid,
    pub kind: &'static str,
    pub amount: Money,
}

/// Wallet kept in a HashMap. The `conn` argument is ignored.
#[derive(Debug, Default, Clone)]
pub struct FakeWallet {
    balances: Arc<Mutex<HashMap<Uuid, WalletBalance>>>,
    pub calls: Arc<Mutex<Vec<WalletCall>>>,
}

impl FakeWallet {
    pub fn with_balance(account_id: Uuid, available: Money) -> Self {
        let wallet = Self::default();
        wallet.balances.lock().unwrap().insert(
            account_id,
            WalletBalance {
                available,
                held: dec!(0),
            },
        );
        wallet
    }

    pub fn balance_of(&self, account_id: Uuid) -> WalletBalance {
        self.balances
            .lock()
            .unwrap()
            .get(&account_id)
            .cloned()
            .unwrap_or(WalletBalance {
                available: dec!(0),
                held: dec!(0),
            })
    }

    fn update(
        &self,
        account_id: Uuid,
        kind: &'static str,
        amount: Money,
        change: impl FnOnce(&mut WalletBalance) -> AppResult<()>,
    ) -> AppResult<()> {
        let mut balances = self.balances.lock().unwrap();
        let balance = balances.entry(account_id).or_insert(WalletBalance {
            available: dec!(0),
            held: dec!(0),
        });
        // Same rules the real schema enforces (ledger amount > 0, held never
        // negative), so tests can't pass on bugs the database would reject.
        if amount <= dec!(0) {
            return Err(AppError::BadRequest("amount must be greater than 0".into()));
        }
        if matches!(kind, "capture" | "release_hold") && balance.held < amount {
            return Err(AppError::BadRequest(format!(
                "cannot {kind} {amount}: only {} is held",
                balance.held
            )));
        }
        change(balance)?;
        self.calls.lock().unwrap().push(WalletCall {
            account_id,
            kind,
            amount,
        });
        Ok(())
    }
}

#[async_trait]
impl WalletService for FakeWallet {
    async fn balance(
        &self,
        _conn: &mut PgConnection,
        account_id: Uuid,
    ) -> AppResult<WalletBalance> {
        Ok(self.balance_of(account_id))
    }

    async fn hold(
        &self,
        _conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        _payment_id: Uuid,
    ) -> AppResult<()> {
        self.update(account_id, "hold", amount, |b| {
            if b.available < amount {
                return Err(AppError::Rejected("insufficient funds".into()));
            }
            b.available -= amount;
            b.held += amount;
            Ok(())
        })
    }

    async fn release_hold(
        &self,
        _conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        _payment_id: Uuid,
    ) -> AppResult<()> {
        self.update(account_id, "release_hold", amount, |b| {
            b.held -= amount;
            b.available += amount;
            Ok(())
        })
    }

    async fn capture(
        &self,
        _conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        _payment_id: Uuid,
    ) -> AppResult<()> {
        self.update(account_id, "capture", amount, |b| {
            b.held -= amount;
            Ok(())
        })
    }

    async fn credit(
        &self,
        _conn: &mut PgConnection,
        account_id: Uuid,
        amount: Money,
        _entry_type: LedgerEntryType,
        _reference: &str,
        _payment_id: Option<Uuid>,
        _refund_request_id: Option<Uuid>,
    ) -> AppResult<()> {
        self.update(account_id, "credit", amount, |b| {
            b.available += amount;
            Ok(())
        })
    }
}

// -------------------------------------------------------------------- fees

/// Same flat fee for every service; commission = 40% of the fee.
#[derive(Debug, Clone)]
pub struct FakeFees {
    pub fee: Money,
}

impl Default for FakeFees {
    fn default() -> Self {
        Self { fee: dec!(2.50) }
    }
}

#[async_trait]
impl FeeService for FakeFees {
    async fn quote(
        &self,
        _db: &sqlx::PgPool,
        _service_id: Uuid,
        bill_amount: Money,
    ) -> AppResult<FeeQuote> {
        let service_fee = round_egp(self.fee);
        Ok(FeeQuote {
            bill_amount,
            service_fee,
            total_amount: bill_amount + service_fee,
        })
    }

    fn agent_commission(&self, service_fee: Money) -> Money {
        round_egp(service_fee * dec!(0.40))
    }
}

// ------------------------------------------------------------------- fraud

pub struct AllowAllFraud;

impl FraudChecker for AllowAllFraud {
    fn check(&self, _ctx: &FraudContext) -> Result<(), Rejection> {
        Ok(())
    }
}

pub struct RejectAllFraud {
    pub reason: String,
}

impl FraudChecker for RejectAllFraud {
    fn check(&self, _ctx: &FraudContext) -> Result<(), Rejection> {
        Err(Rejection {
            rule: "TEST".into(),
            reason: self.reason.clone(),
            block_until: None,
        })
    }
}

// ------------------------------------------------------------------ biller

/// How the fake biller should answer.
#[derive(Debug, Clone)]
pub enum FakeBillerBehaviour {
    Succeed,
    Refuse {
        code: String,
    },
    /// Accepted; result comes later by callback (like TopUpNet).
    Pending,
    /// No answer in time (like ElectroCo with delay_ms=12000).
    Timeout,
}

#[derive(Debug, Clone)]
pub struct FakeBiller {
    pub behaviour: FakeBillerBehaviour,
    pub bill_amount: Money,
    /// How many times `pay` was called — duplicate-request tests check this is 1.
    pub pay_calls: Arc<Mutex<u32>>,
}

impl FakeBiller {
    pub fn new(behaviour: FakeBillerBehaviour) -> Self {
        Self {
            behaviour,
            bill_amount: dec!(100.00),
            pay_calls: Arc::new(Mutex::new(0)),
        }
    }

    fn result(&self, reference: &str) -> Result<BillerResult, BillerError> {
        let (outcome, code) = match &self.behaviour {
            FakeBillerBehaviour::Succeed => (BillerOutcome::Success, None),
            FakeBillerBehaviour::Refuse { code } => (BillerOutcome::Refused, Some(code.clone())),
            FakeBillerBehaviour::Pending => (BillerOutcome::Pending, None),
            FakeBillerBehaviour::Timeout => return Err(BillerError::Timeout),
        };
        Ok(BillerResult {
            payment_reference: reference.to_string(),
            biller_reference: Some(format!("FAKE-{reference}")),
            outcome,
            response_code: code,
            message: None,
        })
    }
}

#[async_trait]
impl BillerAdapter for FakeBiller {
    async fn inquire(&self, _fields: &Value) -> Result<BillQuote, BillerError> {
        Ok(BillQuote {
            bill_amount: self.bill_amount,
            customer_name: Some("Test Customer".into()),
        })
    }

    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError> {
        *self.pay_calls.lock().unwrap() += 1;
        self.result(&request.reference)
    }

    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError> {
        self.result(payment_reference)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fake_biller_counts_pay_calls_and_times_out() {
        let biller = FakeBiller::new(FakeBillerBehaviour::Timeout);
        let request = PaymentRequest {
            reference: "PAY-1".into(),
            fields: Value::Null,
            bill_amount: dec!(10),
        };
        assert!(matches!(
            biller.pay(&request).await,
            Err(BillerError::Timeout)
        ));
        assert_eq!(*biller.pay_calls.lock().unwrap(), 1);
    }

    #[test]
    fn fake_fees_commission_is_forty_percent() {
        assert_eq!(FakeFees::default().agent_commission(dec!(2.50)), dec!(1.00));
    }

    // The database keeps 2 decimals and rounds silently, so amounts must be
    // rounded before they're stored, sent in an event or shown to a customer.
    #[test]
    fn fake_fees_commission_is_rounded_to_piasters() {
        assert_eq!(FakeFees::default().agent_commission(dec!(1.53)), dec!(0.61));
    }

    // The fake wallet must refuse what the real database refuses, or other
    // tracks' tests pass on bugs that fail in production.
    #[test]
    fn fake_wallet_rejects_zero_or_negative_amounts() {
        let account = Uuid::new_v4();
        let wallet = FakeWallet::with_balance(account, dec!(100));
        assert!(
            wallet
                .update(account, "hold", dec!(-5), |_| Ok(()))
                .is_err()
        );
        assert!(
            wallet
                .update(account, "credit", dec!(0), |_| Ok(()))
                .is_err()
        );
        assert_eq!(wallet.balance_of(account).available, dec!(100));
    }

    #[test]
    fn fake_wallet_cannot_capture_or_release_more_than_is_held() {
        let account = Uuid::new_v4();
        let wallet = FakeWallet::with_balance(account, dec!(100));
        let capture = |b: &mut WalletBalance| {
            b.held -= dec!(10);
            Ok(())
        };
        // nothing held yet -> a capture (or a second capture) must fail
        assert!(
            wallet
                .update(account, "capture", dec!(10), capture)
                .is_err()
        );
        assert!(
            wallet
                .update(account, "release_hold", dec!(10), |_| Ok(()))
                .is_err()
        );
        assert_eq!(wallet.balance_of(account).held, dec!(0));
    }
}
