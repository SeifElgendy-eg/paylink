//! Injectable clock so tests never sleep.
//! Use `FixedClock` in tests for the 1/5/15-min re-query, the 60 s velocity
//! window, the 10-min block, promotion dates and notification retries.

use chrono::{DateTime, Duration, TimeZone, Utc};
use chrono_tz::Africa::Cairo;
use std::sync::{Arc, Mutex};

/// Start and end (UTC) of the Cairo calendar day that contains `now`.
/// Use this for the DAILY limit and the DAILY totals report: "today" means
/// Cairo midnight to Cairo midnight, not UTC (handles Egypt summer time too).
pub fn cairo_day_bounds(now: DateTime<Utc>) -> (DateTime<Utc>, DateTime<Utc>) {
    let today = now.with_timezone(&Cairo).date_naive();
    let tomorrow = today.succ_opt().expect("date in range");
    (cairo_day_start(today), cairo_day_start(tomorrow))
}

/// First moment of a Cairo calendar day, in UTC. Usually midnight, but on the
/// day Egypt starts summer time the clock jumps 00:00 -> 01:00, so midnight
/// doesn't exist and the day starts at the first hour that does.
fn cairo_day_start(date: chrono::NaiveDate) -> DateTime<Utc> {
    (0..=2)
        .find_map(|hour| {
            Cairo
                .from_local_datetime(&date.and_hms_opt(hour, 0, 0)?)
                .earliest()
        })
        .expect("a Cairo day always has a real time within its first 2 hours")
        .with_timezone(&Utc)
}

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

#[derive(Debug, Default, Clone)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// A clock you move by hand in tests.
#[derive(Debug, Clone)]
pub struct FixedClock(Arc<Mutex<DateTime<Utc>>>);

impl FixedClock {
    pub fn at(t: DateTime<Utc>) -> Self {
        Self(Arc::new(Mutex::new(t)))
    }

    pub fn advance(&self, by: Duration) {
        let mut t = self.0.lock().expect("clock poisoned");
        *t += by;
    }
}

impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock().expect("clock poisoned")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_clock_advances() {
        let start = Utc::now();
        let clock = FixedClock::at(start);
        clock.advance(Duration::minutes(15));
        assert_eq!(clock.now(), start + Duration::minutes(15));
    }

    // Egypt starts summer time at midnight on the last Friday of April:
    // on 24 April 2026 the clock jumps 00:00 -> 01:00, so 00:00 never exists.
    #[test]
    fn cairo_day_on_summer_time_start_begins_at_first_real_time() {
        let now = Utc.with_ymd_and_hms(2026, 4, 24, 10, 0, 0).unwrap();
        let (start, end) = cairo_day_bounds(now);
        // 01:00 Cairo (UTC+3) on 24 Apr = 22:00 UTC on 23 Apr
        assert_eq!(start, Utc.with_ymd_and_hms(2026, 4, 23, 22, 0, 0).unwrap());
        // 00:00 Cairo (UTC+3) on 25 Apr = 21:00 UTC on 24 Apr
        assert_eq!(end, Utc.with_ymd_and_hms(2026, 4, 24, 21, 0, 0).unwrap());
    }

    #[test]
    fn cairo_day_before_summer_time_start_ends_at_first_real_time() {
        let now = Utc.with_ymd_and_hms(2026, 4, 23, 10, 0, 0).unwrap();
        let (start, end) = cairo_day_bounds(now);
        assert_eq!(start, Utc.with_ymd_and_hms(2026, 4, 22, 22, 0, 0).unwrap());
        assert_eq!(end, Utc.with_ymd_and_hms(2026, 4, 23, 22, 0, 0).unwrap());
    }

    #[test]
    fn cairo_day_starts_at_cairo_midnight_not_utc() {
        // 23:30 UTC on 17 Dec = 01:30 on 18 Dec in Cairo (UTC+2 in winter).
        let now = Utc.with_ymd_and_hms(2026, 12, 17, 23, 30, 0).unwrap();
        let (start, end) = cairo_day_bounds(now);
        assert_eq!(start, Utc.with_ymd_and_hms(2026, 12, 17, 22, 0, 0).unwrap());
        assert_eq!(end, Utc.with_ymd_and_hms(2026, 12, 18, 22, 0, 0).unwrap());
    }
}
