use chrono::{Duration, TimeZone, Utc};
use rust_decimal_macros::dec;

use crate::fees_commissions::{
    AGENT_COMMISSION_RATE, FeeCalculator, FixedFee, PercentageFee, PromotionFee, TieredFee,
    should_record_commission_ledger_entry,
};
use crate::shared::clock::{Clock, FixedClock};
use crate::shared::money::{Money, round_egp};

fn promotion_active(now: chrono::DateTime<Utc>) -> bool {
    let start = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let end = Utc.with_ymd_and_hms(2026, 12, 7, 23, 59, 59).unwrap();
    now >= start && now <= end
}

fn agent_commission_egp(service_fee: Money) -> Money {
    round_egp(service_fee * AGENT_COMMISSION_RATE)
}

#[test]
fn cp2_fixed_fee_electricity_and_water() {
    let calc = FixedFee::new(dec!(2.50));
    assert_eq!(calc.calculate(dec!(350.00)), dec!(2.50));
    assert_eq!(calc.calculate(dec!(5.00)), dec!(2.50));
}

#[test]
fn cp2_percentage_fee_with_minimum_floor() {
    let calc = PercentageFee::new(dec!(0.015), dec!(1.00));
    assert_eq!(calc.calculate(dec!(50.00)), dec!(1.00));
    assert_eq!(calc.calculate(dec!(1000.00)), dec!(15.00));
}

#[test]
fn cp2_tiered_fee_boundaries() {
    let calc = TieredFee::new(dec!(2.00), dec!(200.00), dec!(4.00));
    assert_eq!(calc.calculate(dec!(200.00)), dec!(2.00));
    assert_eq!(calc.calculate(dec!(200.01)), dec!(4.00));
}

#[test]
fn cp2_promotion_window_with_fixed_clock() {
    let start = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let end = Utc.with_ymd_and_hms(2026, 12, 7, 23, 59, 59).unwrap();
    let clock = FixedClock::at(start);

    assert!(promotion_active(clock.now()));
    assert_eq!(PromotionFee.calculate(dec!(350.00)), dec!(0.00));

    clock.advance(
        Duration::days(6) + Duration::hours(23) + Duration::minutes(59) + Duration::seconds(59),
    );
    assert_eq!(clock.now(), end);
    assert!(promotion_active(clock.now()));

    clock.advance(Duration::seconds(1));
    assert!(!promotion_active(clock.now()));
    assert_eq!(
        FixedFee::new(dec!(2.50)).calculate(dec!(350.00)),
        dec!(2.50)
    );
}

#[test]
fn cp2_agent_commission_rounding_and_zero_skip_guard() {
    let c1 = agent_commission_egp(dec!(2.50));
    let c2 = agent_commission_egp(dec!(1.53));
    let c3 = agent_commission_egp(dec!(0.00));

    assert_eq!(c1, dec!(1.00));
    assert_eq!(c2, dec!(0.61));
    assert_eq!(c3, dec!(0.00));

    assert!(should_record_commission_ledger_entry(c1));
    assert!(should_record_commission_ledger_entry(c2));
    assert!(!should_record_commission_ledger_entry(c3));
}
