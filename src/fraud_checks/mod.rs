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

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::accounts_wallet::VerificationLevel;
use crate::audit::{self, ActorType, AuditEntry};
use crate::shared::error::{AppError, AppResult};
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
    pub fn run(&self, ctx: &FraudContext) -> Result<(), Rejection> {
        self.rules.iter().try_for_each(|rule| rule.check(ctx))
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

/// Rule 1: a blocked account can't pay until its block ends.
pub struct BlockedAccountRule;

/// Rule 2 (FR-19): more than `max_count` payments in the window → reject and
/// block the account for `block_minutes`. The caller counts the window.
pub struct VelocityRule {
    pub max_count: u32,
    pub block_minutes: i64,
}

/// Rule 3 (FR-18): one payment must be between `min` and `max`.
pub struct SinglePaymentLimitRule {
    pub min: Money,
    pub max: Money,
}

/// Rule 4 (FR-18): today's total (Cairo day) plus this payment must stay
/// within the limit for the customer's verification level.
pub struct DailyLimitRule {
    pub basic: Money,
    pub verified: Money,
}

fn reject(rule: &str, reason: String) -> Rejection {
    Rejection {
        rule: rule.to_string(),
        reason,
        block_until: None,
    }
}

impl FraudRule for BlockedAccountRule {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection> {
        let still_blocked = match ctx.blocked_until {
            Some(until) => until > ctx.now,
            None => true,
        };
        if ctx.is_blocked && still_blocked {
            return Err(reject(
                "BLOCKED_ACCOUNT",
                "this account is blocked; contact support".to_string(),
            ));
        }
        Ok(())
    }
}

impl FraudRule for VelocityRule {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection> {
        if ctx.payments_in_window >= self.max_count {
            return Err(Rejection {
                block_until: Some(ctx.now + Duration::minutes(self.block_minutes)),
                ..reject(
                    "VELOCITY",
                    format!(
                        "too many payments in a short time; try again in {} minutes",
                        self.block_minutes
                    ),
                )
            });
        }
        Ok(())
    }
}

impl FraudRule for SinglePaymentLimitRule {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection> {
        if ctx.amount < self.min || ctx.amount > self.max {
            return Err(reject(
                "SINGLE_PAYMENT_LIMIT",
                format!(
                    "a payment must be between {} and {} EGP",
                    self.min, self.max
                ),
            ));
        }
        Ok(())
    }
}

impl FraudRule for DailyLimitRule {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection> {
        let limit = match ctx.verification_level {
            VerificationLevel::Verified => self.verified,
            _ => self.basic,
        };
        if ctx.paid_today + ctx.amount > limit {
            return Err(reject(
                "DAILY_LIMIT",
                format!("this payment would pass your daily limit of {limit} EGP"),
            ));
        }
        Ok(())
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, utoipa::ToSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FraudRuleType {
    BlockedAccount,
    Velocity,
    SinglePaymentLimit,
    DailyLimit,
}

/// One `fraud_rules` row (admin-editable, FR-24).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct FraudRuleConfig {
    pub rule_type: FraudRuleType,
    pub chain_order: i16,
    pub is_enabled: bool,
    #[schema(value_type = Option<String>)]
    pub min_amount: Option<Money>,
    #[schema(value_type = Option<String>)]
    pub max_amount: Option<Money>,
    #[schema(value_type = Option<String>)]
    pub basic_daily_limit: Option<Money>,
    #[schema(value_type = Option<String>)]
    pub verified_daily_limit: Option<Money>,
    pub max_count: Option<i16>,
    pub window_seconds: Option<i32>,
    pub block_minutes: Option<i32>,
}

impl FraudRuleChain {
    /// Build the chain from stored rows: enabled ones only, in `chain_order`.
    /// A row missing a value its rule needs is a configuration error.
    pub fn from_configs(mut configs: Vec<FraudRuleConfig>) -> AppResult<Self> {
        configs.retain(|c| c.is_enabled);
        configs.sort_by_key(|c| c.chain_order);
        let rules = configs
            .iter()
            .map(FraudRuleConfig::to_rule)
            .collect::<AppResult<Vec<_>>>()?;
        Ok(Self::new(rules))
    }

    /// Read `fraud_rules` now, so an admin's change applies to the next
    /// payment without a restart (FR-24).
    pub async fn load(db: &PgPool) -> AppResult<Self> {
        let configs: Vec<FraudRuleConfig> =
            sqlx::query_as(&format!("SELECT {FRAUD_RULE_COLUMNS} FROM fraud_rules"))
                .fetch_all(db)
                .await?;
        Self::from_configs(configs)
    }
}

impl FraudRuleConfig {
    fn to_rule(&self) -> AppResult<Box<dyn FraudRule>> {
        fn need<T>(value: Option<T>, rule: FraudRuleType, column: &str) -> AppResult<T> {
            value.ok_or_else(|| AppError::Internal(format!("{rule:?} fraud rule has no {column}")))
        }
        let t = self.rule_type;
        Ok(match t {
            FraudRuleType::BlockedAccount => Box::new(BlockedAccountRule),
            FraudRuleType::Velocity => Box::new(VelocityRule {
                max_count: u32::try_from(need(self.max_count, t, "max_count")?)
                    .map_err(|_| AppError::Internal("negative max_count".into()))?,
                block_minutes: need(self.block_minutes, t, "block_minutes")?.into(),
            }),
            FraudRuleType::SinglePaymentLimit => Box::new(SinglePaymentLimitRule {
                min: need(self.min_amount, t, "min_amount")?,
                max: need(self.max_amount, t, "max_amount")?,
            }),
            FraudRuleType::DailyLimit => Box::new(DailyLimitRule {
                basic: need(self.basic_daily_limit, t, "basic_daily_limit")?,
                verified: need(self.verified_daily_limit, t, "verified_daily_limit")?,
            }),
        })
    }
}

const FRAUD_RULE_COLUMNS: &str = "rule_type, chain_order, is_enabled, min_amount, max_amount,
     basic_daily_limit, verified_daily_limit, max_count, window_seconds, block_minutes";

/// FR-24 admin edit of one fraud rule. Fields left out keep their current
/// value; the chain order never changes here.
#[derive(Debug, Clone, Default, Deserialize, utoipa::ToSchema)]
pub struct FraudRuleUpdate {
    pub is_enabled: Option<bool>,
    #[schema(value_type = Option<String>)]
    pub min_amount: Option<Money>,
    #[schema(value_type = Option<String>)]
    pub max_amount: Option<Money>,
    #[schema(value_type = Option<String>)]
    pub basic_daily_limit: Option<Money>,
    #[schema(value_type = Option<String>)]
    pub verified_daily_limit: Option<Money>,
    pub max_count: Option<i16>,
    pub window_seconds: Option<i32>,
    pub block_minutes: Option<i32>,
}

impl FraudRuleConfig {
    fn apply(mut self, changes: FraudRuleUpdate) -> Self {
        self.is_enabled = changes.is_enabled.unwrap_or(self.is_enabled);
        self.min_amount = changes.min_amount.or(self.min_amount);
        self.max_amount = changes.max_amount.or(self.max_amount);
        self.basic_daily_limit = changes.basic_daily_limit.or(self.basic_daily_limit);
        self.verified_daily_limit = changes.verified_daily_limit.or(self.verified_daily_limit);
        self.max_count = changes.max_count.or(self.max_count);
        self.window_seconds = changes.window_seconds.or(self.window_seconds);
        self.block_minutes = changes.block_minutes.or(self.block_minutes);
        self
    }

    /// The rule must build (even if disabled, so enabling it later is safe)
    /// and its numbers must make sense.
    fn validate(&self) -> AppResult<()> {
        let bad = |why: &str| Err(AppError::BadRequest(why.to_string()));
        let amounts = [
            self.min_amount,
            self.max_amount,
            self.basic_daily_limit,
            self.verified_daily_limit,
        ];
        if amounts.iter().flatten().any(|a| *a < Money::ZERO) {
            return bad("limits must not be negative");
        }
        if let (Some(min), Some(max)) = (self.min_amount, self.max_amount)
            && min > max
        {
            return bad("min_amount must not be above max_amount");
        }
        let counts = [
            self.max_count.map(i32::from),
            self.window_seconds,
            self.block_minutes,
        ];
        if counts.iter().flatten().any(|n| *n <= 0) {
            return bad("max_count, window_seconds and block_minutes must be above 0");
        }
        let enabled = Self {
            is_enabled: true,
            ..self.clone()
        };
        FraudRuleChain::from_configs(vec![enabled])
            .map(|_| ())
            .map_err(|_| {
                AppError::BadRequest(format!("{:?} rule is missing a limit", self.rule_type))
            })
    }
}

/// FR-24: change one fraud rule's limits or switch it on/off. The next
/// `FraudRuleChain::load` sees it, so the next payment uses it. Audited in
/// the same transaction.
pub async fn update_fraud_rule(
    db: &PgPool,
    admin: Uuid,
    rule_type: FraudRuleType,
    changes: FraudRuleUpdate,
) -> AppResult<FraudRuleConfig> {
    let mut tx = db.begin().await?;
    let current: FraudRuleConfig = sqlx::query_as(&format!(
        "SELECT {FRAUD_RULE_COLUMNS} FROM fraud_rules WHERE rule_type = $1 FOR UPDATE"
    ))
    .bind(rule_type)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("{rule_type:?} fraud rule")))?;
    let updated = current.apply(changes);
    updated.validate()?;

    let rule_id: Uuid = sqlx::query_scalar(
        "UPDATE fraud_rules SET is_enabled = $2, min_amount = $3, max_amount = $4,
                basic_daily_limit = $5, verified_daily_limit = $6, max_count = $7,
                window_seconds = $8, block_minutes = $9, updated_at = now()
         WHERE rule_type = $1 RETURNING id",
    )
    .bind(rule_type)
    .bind(updated.is_enabled)
    .bind(updated.min_amount)
    .bind(updated.max_amount)
    .bind(updated.basic_daily_limit)
    .bind(updated.verified_daily_limit)
    .bind(updated.max_count)
    .bind(updated.window_seconds)
    .bind(updated.block_minutes)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        AuditEntry {
            actor_account_id: Some(admin),
            actor_type: ActorType::User,
            action: "FRAUD_RULE_UPDATED".into(),
            entity_type: "FRAUD_RULE".into(),
            entity_id: rule_id,
            reason: format!(
                "admin edited the {rule_type:?} rule (enabled: {})",
                updated.is_enabled
            ),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::money::dec;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 18, 10, 0, 0).unwrap()
    }

    fn ctx() -> FraudContext {
        FraudContext {
            account_id: Uuid::nil(),
            verification_level: VerificationLevel::Basic,
            is_blocked: false,
            blocked_until: None,
            amount: dec!(100.00),
            payments_in_window: 0,
            paid_today: dec!(0),
            now: now(),
        }
    }

    #[test]
    fn blocked_account_is_rejected_until_the_block_ends() {
        let blocked = FraudContext {
            is_blocked: true,
            blocked_until: None,
            ..ctx()
        };
        assert!(BlockedAccountRule.check(&blocked).is_err());

        let still_blocked = FraudContext {
            is_blocked: true,
            blocked_until: Some(now() + Duration::minutes(5)),
            ..ctx()
        };
        assert!(BlockedAccountRule.check(&still_blocked).is_err());

        let block_over = FraudContext {
            is_blocked: true,
            blocked_until: Some(now() - Duration::seconds(1)),
            ..ctx()
        };
        assert!(BlockedAccountRule.check(&block_over).is_ok());
        assert!(BlockedAccountRule.check(&ctx()).is_ok());
    }

    #[test]
    fn sixth_payment_in_the_window_is_rejected_and_blocks_10_minutes() {
        let rule = VelocityRule {
            max_count: 5,
            block_minutes: 10,
        };
        // 4 already made: this is the 5th -> fine
        assert!(
            rule.check(&FraudContext {
                payments_in_window: 4,
                ..ctx()
            })
            .is_ok()
        );
        // 5 already made: this is the 6th -> "more than 5"
        let rejection = rule
            .check(&FraudContext {
                payments_in_window: 5,
                ..ctx()
            })
            .unwrap_err();
        assert_eq!(rejection.block_until, Some(now() + Duration::minutes(10)));
        assert!(!rejection.reason.is_empty());
    }

    #[test]
    fn single_payment_must_be_between_5_and_10000() {
        let rule = SinglePaymentLimitRule {
            min: dec!(5.00),
            max: dec!(10000.00),
        };
        for ok in [dec!(5.00), dec!(10000.00)] {
            assert!(
                rule.check(&FraudContext {
                    amount: ok,
                    ..ctx()
                })
                .is_ok(),
                "{ok}"
            );
        }
        for bad in [dec!(4.99), dec!(10000.01)] {
            assert!(
                rule.check(&FraudContext {
                    amount: bad,
                    ..ctx()
                })
                .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn daily_limit_depends_on_verification_level() {
        let rule = DailyLimitRule {
            basic: dec!(5000.00),
            verified: dec!(30000.00),
        };
        let at_limit = FraudContext {
            paid_today: dec!(4900.00),
            amount: dec!(100.00),
            ..ctx()
        };
        assert!(
            rule.check(&at_limit).is_ok(),
            "exactly at the limit is allowed"
        );

        let over = FraudContext {
            paid_today: dec!(4900.00),
            amount: dec!(100.01),
            ..ctx()
        };
        assert!(rule.check(&over).is_err());

        let verified = FraudContext {
            verification_level: VerificationLevel::Verified,
            ..over
        };
        assert!(rule.check(&verified).is_ok());
    }

    fn config(rule_type: FraudRuleType, chain_order: i16) -> FraudRuleConfig {
        FraudRuleConfig {
            rule_type,
            chain_order,
            is_enabled: true,
            min_amount: Some(dec!(5.00)),
            max_amount: Some(dec!(10000.00)),
            basic_daily_limit: Some(dec!(5000.00)),
            verified_daily_limit: Some(dec!(30000.00)),
            max_count: Some(5),
            window_seconds: Some(60),
            block_minutes: Some(10),
        }
    }

    #[test]
    fn chain_stops_at_the_first_rejection_in_chain_order() {
        // Blocked AND over the single limit: the blocked rule (order 1) answers.
        let chain = FraudRuleChain::from_configs(vec![
            config(FraudRuleType::SinglePaymentLimit, 3),
            config(FraudRuleType::BlockedAccount, 1),
        ])
        .unwrap();
        let both = FraudContext {
            is_blocked: true,
            amount: dec!(20000.00),
            ..ctx()
        };
        assert_eq!(chain.run(&both).unwrap_err().rule, "BLOCKED_ACCOUNT");
        assert!(chain.run(&ctx()).is_ok());
    }

    #[test]
    fn disabled_rules_are_skipped() {
        let chain = FraudRuleChain::from_configs(vec![FraudRuleConfig {
            is_enabled: false,
            ..config(FraudRuleType::SinglePaymentLimit, 1)
        }])
        .unwrap();
        assert!(
            chain
                .run(&FraudContext {
                    amount: dec!(20000.00),
                    ..ctx()
                })
                .is_ok()
        );
    }

    #[test]
    fn a_rule_missing_its_limits_is_a_configuration_error() {
        let broken = FraudRuleConfig {
            max_amount: None,
            ..config(FraudRuleType::SinglePaymentLimit, 1)
        };
        assert!(FraudRuleChain::from_configs(vec![broken]).is_err());
    }
}
