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
