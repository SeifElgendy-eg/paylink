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

pub mod routes;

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
    /// Section 2.5 rules. Track 3: TDD this (a test for every allowed AND
    /// every forbidden transition), then implement the State pattern.
    pub fn can_transition_to(self, _next: PaymentStatus) -> bool {
        todo!("Track 3: TDD this")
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
}
