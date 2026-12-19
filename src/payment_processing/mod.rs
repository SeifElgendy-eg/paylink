//! Payment Processing — OWNER: Track 3 (Person 3)
//! Table: payments
//! FRs: FR-8..FR-13, FR-20   Pattern: STATE   Hard cases: #1, #2, #3, #6
//!
//! Lifecycle (section 2.5) — the ONLY allowed transitions:
//!   Initiated -> FundsHeld | Rejected
//!   FundsHeld -> SentToBiller
//!   SentToBiller -> Completed | Failed | Unknown
//!   Unknown -> Completed | Failed      (NEVER Unknown -> Refunded)
//!   Failed -> Refunded
//! Each state happens at most once, so history = one timestamp column per
//! state on the payments row (no history table). See docs/design ER note.

pub mod jobs;
pub mod refunds;
pub mod routes;
pub mod service;
mod state;

use chrono::{DateTime, Utc};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentTimeline {
    pub initiated_at: Option<DateTime<Utc>>,
    pub funds_held_at: Option<DateTime<Utc>>,
    pub sent_to_biller_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub failed_at: Option<DateTime<Utc>>,
    pub unknown_at: Option<DateTime<Utc>>,
    pub rejected_at: Option<DateTime<Utc>>,
    pub refunded_at: Option<DateTime<Utc>>,
}

impl PaymentTimeline {
    pub fn stamp(&mut self, status: PaymentStatus, at: DateTime<Utc>) {
        match status {
            PaymentStatus::Initiated => self.initiated_at = Some(at),
            PaymentStatus::FundsHeld => self.funds_held_at = Some(at),
            PaymentStatus::SentToBiller => self.sent_to_biller_at = Some(at),
            PaymentStatus::Completed => self.completed_at = Some(at),
            PaymentStatus::Failed => self.failed_at = Some(at),
            PaymentStatus::Unknown => self.unknown_at = Some(at),
            PaymentStatus::Rejected => self.rejected_at = Some(at),
            PaymentStatus::Refunded => self.refunded_at = Some(at),
        }
    }

    pub fn history(&self) -> Vec<(PaymentStatus, DateTime<Utc>)> {
        let mut entries: Vec<(PaymentStatus, DateTime<Utc>)> = [
            (PaymentStatus::Initiated, self.initiated_at),
            (PaymentStatus::FundsHeld, self.funds_held_at),
            (PaymentStatus::SentToBiller, self.sent_to_biller_at),
            (PaymentStatus::Completed, self.completed_at),
            (PaymentStatus::Failed, self.failed_at),
            (PaymentStatus::Unknown, self.unknown_at),
            (PaymentStatus::Rejected, self.rejected_at),
            (PaymentStatus::Refunded, self.refunded_at),
        ]
        .into_iter()
        .filter_map(|(status, ts)| ts.map(|t| (status, t)))
        .collect();

        entries.sort_by_key(|&(_, ts)| ts);
        entries
    }
}

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PaymentStatus {
    Initiated,
    FundsHeld,
    SentToBiller,
    Completed,
    Failed,
    Unknown,
    Rejected,
    Refunded,
}

/// What finally settled the payment (stored in payments.resolved_by).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(type_name = "VARCHAR", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResolutionSource {
    Direct,
    Callback,
    Requery,
    Reconciliation,
}

impl PaymentStatus {
    pub fn can_transition_to(self, next: PaymentStatus) -> bool {
        state::for_status(self).can_transition_to(next)
    }
}

#[cfg(test)]
mod tests {
    use super::PaymentStatus;
    use PaymentStatus::*;

    const ALL_STATES: [PaymentStatus; 8] = [
        Initiated,
        FundsHeld,
        SentToBiller,
        Completed,
        Failed,
        Unknown,
        Rejected,
        Refunded,
    ];

    const ALLOWED_TRANSITIONS: [(PaymentStatus, PaymentStatus); 9] = [
        (Initiated, FundsHeld),
        (Initiated, Rejected),
        (FundsHeld, SentToBiller),
        (SentToBiller, Completed),
        (SentToBiller, Failed),
        (SentToBiller, Unknown),
        (Unknown, Completed),
        (Unknown, Failed),
        (Failed, Refunded),
    ];

    #[test]
    fn allowed_transitions_return_true() {
        for (from, to) in ALLOWED_TRANSITIONS {
            assert!(
                from.can_transition_to(to),
                "expected {from:?} -> {to:?} to be allowed"
            );
        }
    }

    #[test]
    fn unknown_cannot_transition_directly_to_refunded() {
        assert!(!Unknown.can_transition_to(Refunded));
    }

    #[test]
    fn final_states_cannot_transition_to_anything() {
        for final_state in [Completed, Rejected, Refunded] {
            for next in ALL_STATES {
                assert!(
                    !final_state.can_transition_to(next),
                    "expected final state {final_state:?} -> {next:?} to be forbidden"
                );
            }
        }
    }

    #[test]
    fn all_other_transitions_are_forbidden() {
        for from in ALL_STATES {
            for to in ALL_STATES {
                if !ALLOWED_TRANSITIONS.contains(&(from, to)) {
                    assert!(
                        !from.can_transition_to(to),
                        "expected {from:?} -> {to:?} to be forbidden"
                    );
                }
            }
        }
    }

    #[test]
    fn stamp_sets_matching_timestamp_column() {
        use chrono::TimeZone;
        let t1 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 10, 0, 0)
            .unwrap();
        let t2 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 10, 0, 5)
            .unwrap();

        let mut timeline = super::PaymentTimeline::default();
        timeline.stamp(Initiated, t1);
        timeline.stamp(FundsHeld, t2);

        assert_eq!(timeline.initiated_at, Some(t1));
        assert_eq!(timeline.funds_held_at, Some(t2));
        assert_eq!(timeline.completed_at, None);
    }

    #[test]
    fn history_returns_stamped_states_sorted_by_time() {
        use chrono::TimeZone;
        let t1 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 10, 0, 0)
            .unwrap();
        let t2 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 10, 0, 2)
            .unwrap();
        let t3 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 10, 0, 12)
            .unwrap();
        let t4 = chrono::Utc
            .with_ymd_and_hms(2026, 12, 18, 10, 1, 12)
            .unwrap();

        let mut timeline = super::PaymentTimeline::default();
        // Stamp out of order to prove history() sorts by timestamp
        timeline.stamp(Completed, t4);
        timeline.stamp(Initiated, t1);
        timeline.stamp(SentToBiller, t3);
        timeline.stamp(FundsHeld, t2);

        assert_eq!(
            timeline.history(),
            vec![
                (Initiated, t1),
                (FundsHeld, t2),
                (SentToBiller, t3),
                (Completed, t4),
            ]
        );
    }
}
