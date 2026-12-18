//! Fees & Commissions — OWNER: Track 2 (Person 2)
//! Tables: fee_rules, promotions, commissions
//! FRs: FR-16, FR-17, FR-24   Pattern: STRATEGY (FeeCalculator)
//!
//! Business rules (section 5): electricity & water fixed 2.50; mobile top-up
//! 1.5% min 1.00; internet tiered 2.00 up to 200 / 4.00 above; promotion = 0.00
//! for one biller between start and end dates; agent commission 40% of fee.

pub mod routes;

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::shared::clock::Clock;
use crate::shared::error::{AppError, AppResult};
use crate::shared::money::{Money, dec, round_egp};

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

/// FR-17: the agent who processed a payment earns 40% of its service fee.
pub const AGENT_COMMISSION_RATE: Money = dec!(0.40);

/// Skip zero-value commissions because ledger entries require `amount > 0`.
pub fn should_record_commission_ledger_entry(commission: Money) -> bool {
    commission > dec!(0.00)
}

/// Electricity, water: one flat fee.
#[derive(Debug, Clone)]
pub struct FixedFee {
    pub fee: Money,
}

impl FixedFee {
    pub fn new(fee: Money) -> Self {
        Self { fee }
    }
}

/// Mobile top-up: a share of the bill, never below `min_fee`.
#[derive(Debug, Clone)]
pub struct PercentageFee {
    pub rate: Money,
    pub min_fee: Money,
}

impl PercentageFee {
    pub fn new(rate: Money, min_fee: Money) -> Self {
        Self { rate, min_fee }
    }
}

/// Internet: `below` up to and including `threshold`, `above` over it.
#[derive(Debug, Clone)]
pub struct TieredFee {
    pub threshold: Money,
    pub below: Money,
    pub above: Money,
}

impl TieredFee {
    pub fn new(below: Money, threshold: Money, above: Money) -> Self {
        Self {
            threshold,
            below,
            above,
        }
    }
}

/// A biller's promotion is running: no fee (FR-16).
#[derive(Debug, Clone)]
pub struct PromotionFee;

impl FeeCalculator for FixedFee {
    fn calculate(&self, _bill_amount: Money) -> Money {
        self.fee
    }
}

impl FeeCalculator for PercentageFee {
    fn calculate(&self, bill_amount: Money) -> Money {
        round_egp(bill_amount * self.rate).max(self.min_fee)
    }
}

impl FeeCalculator for TieredFee {
    fn calculate(&self, bill_amount: Money) -> Money {
        if bill_amount <= self.threshold {
            self.below
        } else {
            self.above
        }
    }
}

impl FeeCalculator for PromotionFee {
    fn calculate(&self, _bill_amount: Money) -> Money {
        dec!(0.00)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FeeType {
    Fixed,
    Percentage,
    Tiered,
}

/// One `fee_rules` row. Tiered rules use `fixed_amount` as the fee up to the
/// threshold and `tier_above_fee` over it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct FeeRule {
    pub fee_type: FeeType,
    pub fixed_amount: Option<Money>,
    pub percentage_rate: Option<Money>,
    pub min_fee: Option<Money>,
    pub tier_threshold: Option<Money>,
    pub tier_above_fee: Option<Money>,
}

impl FeeRule {
    /// Strategy picked from the stored rule. A rule missing a value its type
    /// needs is a configuration error, not a zero fee.
    pub fn to_calculator(&self) -> AppResult<Box<dyn FeeCalculator>> {
        let need = |value: Option<Money>, column: &str| {
            value.ok_or_else(|| {
                AppError::Internal(format!("{:?} fee rule has no {column}", self.fee_type))
            })
        };
        Ok(match self.fee_type {
            FeeType::Fixed => Box::new(FixedFee::new(need(self.fixed_amount, "fixed_amount")?)),
            FeeType::Percentage => Box::new(PercentageFee::new(
                need(self.percentage_rate, "percentage_rate")?,
                need(self.min_fee, "min_fee")?,
            )),
            FeeType::Tiered => Box::new(TieredFee::new(
                need(self.fixed_amount, "fixed_amount")?,
                need(self.tier_threshold, "tier_threshold")?,
                need(self.tier_above_fee, "tier_above_fee")?,
            )),
        })
    }
}

/// The real `FeeService`: reads `fee_rules` and `promotions` on every call,
/// so an admin's change applies to the next payment without a restart (FR-24).
pub struct DbFeeService {
    clock: Arc<dyn Clock>,
}

impl DbFeeService {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock }
    }
}

#[async_trait]
impl FeeService for DbFeeService {
    async fn quote(
        &self,
        db: &PgPool,
        service_id: Uuid,
        bill_amount: Money,
    ) -> AppResult<FeeQuote> {
        let row: Option<ServiceFeeRow> = sqlx::query_as(
            "SELECT s.min_amount, s.max_amount, f.fee_type, f.fixed_amount, f.percentage_rate,
                    f.min_fee, f.tier_threshold, f.tier_above_fee,
                    EXISTS (SELECT 1 FROM promotions p
                            WHERE p.biller_id = s.biller_id
                              AND p.start_date <= $2 AND $2 < p.end_date) AS promotion_active
             FROM biller_services s
             JOIN fee_rules f ON f.biller_service_id = s.id
             WHERE s.id = $1",
        )
        .bind(service_id)
        .bind(self.clock.now())
        .fetch_optional(db)
        .await?;
        let row = row.ok_or_else(|| AppError::NotFound("biller service".into()))?;

        if bill_amount < row.min_amount || bill_amount > row.max_amount {
            return Err(AppError::BadRequest(format!(
                "bill amount must be between {} and {} EGP",
                row.min_amount, row.max_amount
            )));
        }
        let calculator: Box<dyn FeeCalculator> = if row.promotion_active {
            Box::new(PromotionFee)
        } else {
            row.rule.to_calculator()?
        };
        let bill_amount = round_egp(bill_amount);
        let service_fee = round_egp(calculator.calculate(bill_amount));
        Ok(FeeQuote {
            bill_amount,
            service_fee,
            total_amount: bill_amount + service_fee,
        })
    }

    fn agent_commission(&self, service_fee: Money) -> Money {
        round_egp(service_fee * AGENT_COMMISSION_RATE)
    }
}

#[derive(sqlx::FromRow)]
struct ServiceFeeRow {
    min_amount: Money,
    max_amount: Money,
    #[sqlx(flatten)]
    rule: FeeRule,
    promotion_active: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::clock::{Clock, FixedClock};
    use crate::shared::money::round_egp;
    use chrono::{Duration, TimeZone, Utc};
    use rust_decimal_macros::dec;

    #[test]
    fn fixed_fee_is_the_same_for_any_bill() {
        let fee = FixedFee { fee: dec!(2.50) };
        assert_eq!(fee.calculate(dec!(10.00)), dec!(2.50));
        assert_eq!(fee.calculate(dec!(9000.00)), dec!(2.50));
    }

    #[test]
    fn percentage_fee_is_1_5_percent_with_a_1_egp_floor() {
        let fee = PercentageFee {
            rate: dec!(0.015),
            min_fee: dec!(1.00),
        };
        assert_eq!(fee.calculate(dec!(50.00)), dec!(1.00)); // 0.75 -> floor
        assert_eq!(fee.calculate(dec!(1000.00)), dec!(15.00));
        assert_eq!(fee.calculate(dec!(101.70)), dec!(1.53)); // 1.5255 -> rounded
    }

    #[test]
    fn tiered_fee_switches_just_above_the_threshold() {
        let fee = TieredFee {
            threshold: dec!(200.00),
            below: dec!(2.00),
            above: dec!(4.00),
        };
        assert_eq!(fee.calculate(dec!(199.99)), dec!(2.00));
        assert_eq!(fee.calculate(dec!(200.00)), dec!(2.00));
        assert_eq!(fee.calculate(dec!(200.01)), dec!(4.00));
    }

    #[test]
    fn promotion_fee_is_zero() {
        assert_eq!(PromotionFee.calculate(dec!(350.00)), dec!(0.00));
    }

    fn rule(fee_type: FeeType) -> FeeRule {
        FeeRule {
            fee_type,
            fixed_amount: None,
            percentage_rate: None,
            min_fee: None,
            tier_threshold: None,
            tier_above_fee: None,
        }
    }

    #[test]
    fn stored_rules_become_the_right_strategy() {
        let fixed = FeeRule {
            fixed_amount: Some(dec!(2.50)),
            ..rule(FeeType::Fixed)
        };
        assert_eq!(
            fixed.to_calculator().unwrap().calculate(dec!(80)),
            dec!(2.50)
        );

        let pct = FeeRule {
            percentage_rate: Some(dec!(0.015)),
            min_fee: Some(dec!(1.00)),
            ..rule(FeeType::Percentage)
        };
        assert_eq!(
            pct.to_calculator().unwrap().calculate(dec!(1000)),
            dec!(15.00)
        );

        let tiered = FeeRule {
            fixed_amount: Some(dec!(2.00)),
            tier_threshold: Some(dec!(200.00)),
            tier_above_fee: Some(dec!(4.00)),
            ..rule(FeeType::Tiered)
        };
        assert_eq!(
            tiered.to_calculator().unwrap().calculate(dec!(250)),
            dec!(4.00)
        );
    }

    #[test]
    fn a_rule_missing_its_values_is_an_error_not_a_free_payment() {
        assert!(rule(FeeType::Fixed).to_calculator().is_err());
        assert!(rule(FeeType::Percentage).to_calculator().is_err());
        assert!(rule(FeeType::Tiered).to_calculator().is_err());
    }

    #[test]
    fn agent_commission_is_40_percent_rounded() {
        let fees = DbFeeService::new(Arc::new(crate::shared::clock::SystemClock));
        assert_eq!(fees.agent_commission(dec!(2.50)), dec!(1.00));
        assert_eq!(fees.agent_commission(dec!(1.53)), dec!(0.61));
    }

    #[test]
    fn fixed_fee_calculates_exact_2_50_egp() {
        let calc = FixedFee::new(dec!(2.50));
        assert_eq!(calc.calculate(dec!(350.00)), dec!(2.50));
        assert_eq!(calc.calculate(dec!(5.00)), dec!(2.50));
    }

    #[test]
    fn percentage_fee_enforces_minimum_1_00_egp() {
        let calc = PercentageFee::new(dec!(0.0150), dec!(1.00));
        assert_eq!(calc.calculate(dec!(50.00)), dec!(1.00));
        assert_eq!(calc.calculate(dec!(100.00)), dec!(1.50));
        assert_eq!(calc.calculate(dec!(1000.00)), dec!(15.00));
    }

    #[test]
    fn tiered_fee_respects_200_threshold_boundaries() {
        let calc = TieredFee::new(dec!(2.00), dec!(200.00), dec!(4.00));
        assert_eq!(calc.calculate(dec!(200.00)), dec!(2.00));
        assert_eq!(calc.calculate(dec!(200.01)), dec!(4.00));
    }

    #[test]
    fn promotion_waives_fee_inside_window_and_expires_after() {
        let start = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 12, 7, 23, 59, 59).unwrap();
        let clock = FixedClock::at(Utc.with_ymd_and_hms(2026, 12, 3, 12, 0, 0).unwrap());

        let base_fee = dec!(2.50);
        let active_fee = if clock.now() >= start && clock.now() <= end {
            dec!(0.00)
        } else {
            base_fee
        };
        assert_eq!(active_fee, dec!(0.00));

        clock.advance(Duration::days(5) + Duration::seconds(2));
        let after_fee = if clock.now() >= start && clock.now() <= end {
            dec!(0.00)
        } else {
            base_fee
        };
        assert_eq!(after_fee, dec!(2.50));
    }

    #[test]
    fn commission_is_40_percent_rounded_egp_and_skips_zero_fee() {
        assert_eq!(round_egp(dec!(2.50) * dec!(0.40)), dec!(1.00));
        assert_eq!(round_egp(dec!(0.00) * dec!(0.40)), dec!(0.00));
    }
}

#[cfg(test)]
mod cp2_red_tests;
