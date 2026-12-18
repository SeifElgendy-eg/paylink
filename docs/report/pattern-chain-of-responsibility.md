# Design Pattern Note: Chain of Responsibility

**Author:** Seif Eldin Elgendy for Person 2 (Track 2) · **Module:** `src/fraud_checks/`

## 1. Problem
Before money is held, a payment must pass four checks in a set order (FR-18, FR-19): blocked account → velocity (more than 5 payments in 60 s blocks for 10 min) → single payment between 5 and 10,000 → daily limit (5,000 basic / 30,000 verified). The first failure must stop the payment with a clear reason. Admins can reorder, disable or retune rules in `fraud_rules` without a restart (FR-24).

## 2. Before (without the pattern)
```rust
if account.is_blocked { return Err("blocked") }
if recent >= 5 { return Err("too many") }
if amount < dec!(5) || amount > dec!(10000) { return Err("limit") }
if paid_today + amount > limit { return Err("daily") }
```
Order and limits are frozen in code, a rule can't be switched off, and Payment Processing would have to know every rule.

## 3. AI prompt used
"Write the red tests for the fraud rules from FR-18/19 (boundaries: 4.99, 5.00, 10,000.00, 10,000.01, exactly at the daily limit, the 6th payment in the window), then build the chain from the `fraud_rules` rows in `chain_order`." (Track 2 prompt log.)

## 4. Critique of the AI's answer
- It read "more than 5 payments" as rejecting the 5th. **Fixed** with a test: 4 earlier payments pass, 5 earlier payments (this is the 6th) are rejected and get `block_until = now + 10 min`.
- It let a rule row with a missing limit fall back to "no limit". **Fixed:** `from_configs` returns a configuration error instead.
- **Found in review, still open (Track 3):** the payment engine builds `FraudContext` before locking the wallet, so two simultaneous payments can both pass the daily limit, and `block_until` isn't saved to the account yet.

## 5. Final code
```rust
pub trait FraudRule: Send + Sync {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection>;
}

impl FraudRuleChain {
    pub fn run(&self, ctx: &FraudContext) -> Result<(), Rejection> {
        self.rules.iter().try_for_each(|rule| rule.check(ctx)) // stops at first Err
    }

    pub fn from_configs(mut configs: Vec<FraudRuleConfig>) -> AppResult<Self> {
        configs.retain(|c| c.is_enabled);
        configs.sort_by_key(|c| c.chain_order);
        let rules = configs.iter().map(FraudRuleConfig::to_rule).collect::<AppResult<_>>()?;
        Ok(Self::new(rules))
    }
}
```
Payment Processing only sees the `FraudChecker` trait; tests swap in `AllowAllFraud` / `RejectAllFraud`.

## 6. Where it lives
| Piece | File |
|---|---|
| Trait / interface | `src/fraud_checks/mod.rs` (`FraudRule`, `FraudChecker`) |
| Implementations | `BlockedAccountRule`, `VelocityRule`, `SinglePaymentLimitRule`, `DailyLimitRule`, `FraudRuleChain` |
| Default rules | `migrations/0008_default_fraud_rules.sql` |
| Tests | unit tests in `src/fraud_checks/mod.rs`; `tests/fees_fraud_catalog.rs`; `tests/payment_api.rs` (422 over the daily limit) |
