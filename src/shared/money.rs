//! Money is ALWAYS `rust_decimal::Decimal`. Never f32/f64.

pub use rust_decimal::Decimal;
pub use rust_decimal_macros::dec;

/// An amount in EGP, rounded to 2 decimal places.
pub type Money = Decimal;

/// Round to piasters (2 dp) using banker's-safe "half away from zero".
pub fn round_egp(amount: Money) -> Money {
    amount.round_dp_with_strategy(2, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_half_up_to_two_places() {
        assert_eq!(round_egp(dec!(1.005)), dec!(1.01));
        assert_eq!(round_egp(dec!(2.5)), dec!(2.50));
    }
}
