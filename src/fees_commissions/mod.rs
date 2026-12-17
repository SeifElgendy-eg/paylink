//! Fees & Commissions — OWNER: Track 2 (Person 2)
//! Tables: fee_rules, promotions, commissions
//! FRs: FR-16, FR-17, FR-24   Pattern: STRATEGY (FeeCalculator)
//!
//! Business rules (section 5): electricity & water fixed 2.50; mobile top-up
//! 1.5% min 1.00; internet tiered 2.00 up to 200 / 4.00 above; promotion = 0.00
//! for one biller between start and end dates; agent commission 40% of fee.

pub mod routes;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::shared::error::AppResult;
use crate::shared::money::Money;

/// Strategy: one implementation per fee type (Fixed, Percentage, Tiered, Promotion).
pub trait FeeCalculator: Send + Sync {
    fn calculate(&self, bill_amount: Money) -> Money;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeeQuote {
    pub bill_amount: Money,
    pub service_fee: Money,
    pub total_amount: Money,
}

/// What Payment Processing calls. Reads current rules from the DB on every
/// call (or a very short cache) so admin edits apply without restart (FR-24).
/// Every amount returned is already rounded to piasters with
/// `shared::money::round_egp` — the database keeps 2 decimals and would round
/// silently, making the receipt, the SMS and the ledger disagree.
#[async_trait]
pub trait FeeService: Send + Sync {
    async fn quote(&self, db: &PgPool, service_id: Uuid, bill_amount: Money)
    -> AppResult<FeeQuote>;
    fn agent_commission(&self, service_fee: Money) -> Money;
}
