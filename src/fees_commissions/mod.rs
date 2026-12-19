//! Fees & Commissions — OWNER: Track 2 (Person 2)
//! Tables: fee_rules, promotions, commissions
//! FRs: FR-16, FR-17, FR-24   Pattern: STRATEGY (FeeCalculator)
//!
//! Business rules (section 5): electricity & water fixed 2.50; mobile top-up
//! 1.5% min 1.00; internet tiered 2.00 up to 200 / 4.00 above; promotion = 0.00
//! for one biller between start and end dates; agent commission 40% of fee.

pub mod daily_totals;
pub mod routes;

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::audit::{self, ActorType, AuditEntry};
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

/// Electricity, water: one flat fee.
#[derive(Debug, Clone)]
pub struct FixedFee {
    pub fee: Money,
}

/// Mobile top-up: a share of the bill, never below `min_fee`.
#[derive(Debug, Clone)]
pub struct PercentageFee {
    pub rate: Money,
    pub min_fee: Money,
}

/// Internet: `below` up to and including `threshold`, `above` over it.
#[derive(Debug, Clone)]
pub struct TieredFee {
    pub threshold: Money,
    pub below: Money,
    pub above: Money,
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

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, utoipa::ToSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FeeType {
    Fixed,
    Percentage,
    Tiered,
}

/// One `fee_rules` row. Tiered rules use `fixed_amount` as the fee up to the
/// threshold and `tier_above_fee` over it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct FeeRule {
    pub fee_type: FeeType,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub fixed_amount: Option<Money>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub percentage_rate: Option<Money>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub min_fee: Option<Money>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub tier_threshold: Option<Money>,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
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
            FeeType::Fixed => Box::new(FixedFee {
                fee: need(self.fixed_amount, "fixed_amount")?,
            }),
            FeeType::Percentage => Box::new(PercentageFee {
                rate: need(self.percentage_rate, "percentage_rate")?,
                min_fee: need(self.min_fee, "min_fee")?,
            }),
            FeeType::Tiered => Box::new(TieredFee {
                threshold: need(self.tier_threshold, "tier_threshold")?,
                below: need(self.fixed_amount, "fixed_amount")?,
                above: need(self.tier_above_fee, "tier_above_fee")?,
            }),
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

/// FR-24: an admin replaces a service's fee rule (or adds one). The next
/// `quote` reads it, so no restart is needed. A rule missing a value its fee
/// type needs, a negative value or a rate above 100% is a 400 and changes
/// nothing. Audited in the same transaction.
pub async fn set_fee_rule(
    db: &PgPool,
    admin: Uuid,
    service_id: Uuid,
    rule: FeeRule,
) -> AppResult<FeeRule> {
    rule.to_calculator().map_err(|_| {
        AppError::BadRequest(format!("{:?} fee rule is missing a value", rule.fee_type))
    })?;
    let values = [
        rule.fixed_amount,
        rule.percentage_rate,
        rule.min_fee,
        rule.tier_threshold,
        rule.tier_above_fee,
    ];
    if values.iter().flatten().any(|v| *v < Money::ZERO) {
        return Err(AppError::BadRequest(
            "fee values must not be negative".into(),
        ));
    }
    if rule.percentage_rate.is_some_and(|rate| rate > dec!(1)) {
        return Err(AppError::BadRequest(
            "percentage_rate is a fraction: 0.015 means 1.5%".into(),
        ));
    }

    let mut tx = db.begin().await?;
    let service: Option<Uuid> = sqlx::query_scalar("SELECT id FROM biller_services WHERE id = $1")
        .bind(service_id)
        .fetch_optional(&mut *tx)
        .await?;
    if service.is_none() {
        return Err(AppError::NotFound(format!("biller service {service_id}")));
    }
    let rule_id: Uuid = sqlx::query_scalar(
        "INSERT INTO fee_rules (biller_service_id, fee_type, fixed_amount, percentage_rate,
                                min_fee, tier_threshold, tier_above_fee)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (biller_service_id) DO UPDATE SET
             fee_type = EXCLUDED.fee_type,
             fixed_amount = EXCLUDED.fixed_amount,
             percentage_rate = EXCLUDED.percentage_rate,
             min_fee = EXCLUDED.min_fee,
             tier_threshold = EXCLUDED.tier_threshold,
             tier_above_fee = EXCLUDED.tier_above_fee,
             updated_at = now()
         RETURNING id",
    )
    .bind(service_id)
    .bind(rule.fee_type)
    .bind(rule.fixed_amount)
    .bind(rule.percentage_rate)
    .bind(rule.min_fee)
    .bind(rule.tier_threshold)
    .bind(rule.tier_above_fee)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        AuditEntry {
            actor_account_id: Some(admin),
            actor_type: ActorType::User,
            action: "FEE_RULE_UPDATED".into(),
            entity_type: "FEE_RULE".into(),
            entity_id: rule_id,
            reason: format!(
                "admin set a {:?} fee for service {service_id}",
                rule.fee_type
            ),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(rule)
}

/// FR-16 input: no fee for `biller_id` from `start_date` (inclusive) to
/// `end_date` (exclusive).
#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct NewPromotion {
    pub biller_id: Uuid,
    pub start_date: DateTime<Utc>,
    pub end_date: DateTime<Utc>,
}

/// One `promotions` row.
#[derive(Debug, Clone, PartialEq, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct Promotion {
    pub id: Uuid,
    pub biller_id: Uuid,
    pub start_date: DateTime<Utc>,
    pub end_date: DateTime<Utc>,
}

/// FR-16: an admin adds a promotion. `DbFeeService::quote` reads `promotions`
/// on every call, so the next quote for that biller is 0.00 while it runs.
/// End not after start → 400; unknown biller → 404. Audited in the same
/// transaction.
pub async fn create_promotion(
    db: &PgPool,
    admin: Uuid,
    input: NewPromotion,
) -> AppResult<Promotion> {
    if input.end_date <= input.start_date {
        return Err(AppError::BadRequest(
            "a promotion must end after it starts".into(),
        ));
    }
    let mut tx = db.begin().await?;
    let biller: Option<Uuid> = sqlx::query_scalar("SELECT id FROM billers WHERE id = $1")
        .bind(input.biller_id)
        .fetch_optional(&mut *tx)
        .await?;
    if biller.is_none() {
        return Err(AppError::NotFound(format!("biller {}", input.biller_id)));
    }
    let promotion: Promotion = sqlx::query_as(
        "INSERT INTO promotions (biller_id, start_date, end_date) VALUES ($1, $2, $3)
         RETURNING id, biller_id, start_date, end_date",
    )
    .bind(input.biller_id)
    .bind(input.start_date)
    .bind(input.end_date)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        AuditEntry {
            actor_account_id: Some(admin),
            actor_type: ActorType::User,
            action: "PROMOTION_CREATED".into(),
            entity_type: "PROMOTION".into(),
            entity_id: promotion.id,
            reason: format!(
                "admin waived fees for biller {} from {} to {}",
                promotion.biller_id, promotion.start_date, promotion.end_date
            ),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(promotion)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
