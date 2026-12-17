//! Fraud Checks — OWNER: Track 2 (Person 2)
//! Table: fraud_rules
//! FRs: FR-18, FR-19, FR-24   Pattern: CHAIN OF RESPONSIBILITY
//!
//! Chain order (from fraud_rules.chain_order): Blocked account -> Velocity
//! (>5 payments in 60 s blocks 10 min) -> Single payment 5..10,000 ->
//! Daily limit 5,000 basic / 30,000 verified.
//!
//! Payment Processing builds the FraudContext, so this module never needs to
//! query payments (no circular dependency).

pub mod routes;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::accounts_wallet::VerificationLevel;
use crate::shared::money::Money;

/// Everything the fraud rules look at.
///
/// Build it AFTER locking the customer's wallet (`SELECT ... FOR UPDATE`),
/// inside the same transaction as the hold. Otherwise two payments sent at the
/// same moment both read the same `paid_today` / `payments_in_window` and both
/// pass — e.g. two 4,000 payments beating a 5,000 daily limit (FR-19).
#[derive(Debug, Clone)]
pub struct FraudContext {
    pub account_id: Uuid,
    pub verification_level: VerificationLevel,
    pub is_blocked: bool,
    pub blocked_until: Option<DateTime<Utc>>,
    pub amount: Money,
    /// Payments by this account inside the velocity window.
    pub payments_in_window: u32,
    /// Total already paid today (Cairo day).
    pub paid_today: Money,
    pub now: DateTime<Utc>,
}

/// Clear reason returned to the customer (FR-18).
#[derive(Debug, Clone, PartialEq)]
pub struct Rejection {
    pub rule: String,
    pub reason: String,
    /// Set by the velocity rule: block the account until this time.
    pub block_until: Option<DateTime<Utc>>,
}

pub trait FraudRule: Send + Sync {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection>;
}

pub struct FraudRuleChain {
    pub rules: Vec<Box<dyn FraudRule>>,
}

impl FraudRuleChain {
    pub fn new(rules: Vec<Box<dyn FraudRule>>) -> Self {
        Self { rules }
    }

    /// Run rules in order; stop at the first rejection.
    pub fn run(&self, _ctx: &FraudContext) -> Result<(), Rejection> {
        todo!("Track 2: TDD this")
    }
}

/// What Payment Processing depends on. The real `FraudRuleChain` implements
/// it; tests use `testing::AllowAllFraud` / `testing::RejectAllFraud` so
/// Track 3 never waits for Track 2.
pub trait FraudChecker: Send + Sync {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection>;
}

impl FraudChecker for FraudRuleChain {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection> {
        self.run(ctx)
    }
}
