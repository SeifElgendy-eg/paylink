# Design Pattern Note: Strategy

**Author:** Seif Eldin Elgendy for Person 2 (Track 2) · **Module:** `src/fees_commissions/`

## 1. Problem
Every biller service charges a different fee (section 5): electricity and water a fixed 2.50, mobile top-up 1.5% with a 1.00 minimum, internet tiered (2.00 up to 200, 4.00 above), and 0.00 while a promotion runs (FR-16). Admins change these at runtime (FR-24), so the rule can't be hard-coded per biller.

## 2. Before (without the pattern)
```rust
fn fee(service: &str, amount: Decimal) -> Decimal {
    match service {
        "electricity" | "water" => dec!(2.50),
        "mobile" => (amount * dec!(0.015)).max(dec!(1.00)),
        "internet" => if amount <= dec!(200) { dec!(2.00) } else { dec!(4.00) },
        _ => dec!(0),               // unknown service = free payment (bug)
    }
}
```
Every new fee type edits this function, the numbers are in code (breaks FR-24), and a missing case silently charges nothing.

## 3. AI prompt used
"Write the red tests for fees from section 5 and FR-16/17, then make them green with one strategy per fee type, reading `fee_rules` and `promotions` on every call." (Track 2 prompt log.)

## 4. Critique of the AI's answer
- The first version turned a stored rule with a missing value (e.g. `PERCENTAGE` without `min_fee`) into a fee of 0.00. **Fixed:** `FeeRule::to_calculator` now returns an error, because a configuration mistake must not become a free payment.
- It rounded only the final total. **Fixed:** every fee is rounded to piasters with `round_egp` before the total is built, so the receipt, SMS and ledger agree (101.70 → 1.53).
- Accepted: the promotion check runs in the same SQL query as the rule lookup, so a quote is one round trip.

## 5. Final code
```rust
pub trait FeeCalculator: Send + Sync {
    fn calculate(&self, bill_amount: Money) -> Money;
}

pub struct PercentageFee { pub rate: Money, pub min_fee: Money }

impl FeeCalculator for PercentageFee {
    fn calculate(&self, bill_amount: Money) -> Money {
        round_egp(bill_amount * self.rate).max(self.min_fee)
    }
}

// DbFeeService::quote picks the strategy from the stored row at runtime:
let calculator: Box<dyn FeeCalculator> = if row.promotion_active {
    Box::new(PromotionFee)
} else {
    row.rule.to_calculator()?   // Fixed / Percentage / Tiered
};
```

## 6. Where it lives
| Piece | File |
|---|---|
| Trait / interface | `src/fees_commissions/mod.rs` (`FeeCalculator`, `FeeService`) |
| Implementations | `FixedFee`, `PercentageFee`, `TieredFee`, `PromotionFee`, `DbFeeService` in the same file |
| Tests | unit tests at the bottom of `src/fees_commissions/mod.rs`; `tests/fees_fraud_catalog.rs` |
