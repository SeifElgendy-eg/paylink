use super::PaymentStatus;

/// State pattern: each payment state encapsulates its own allowed transitions.
pub trait PaymentState {
    fn can_transition_to(&self, next: PaymentStatus) -> bool;
}

struct InitiatedState;
struct FundsHeldState;
struct SentToBillerState;
struct UnknownState;
struct FailedState;
struct FinalState;

impl PaymentState for InitiatedState {
    fn can_transition_to(&self, next: PaymentStatus) -> bool {
        matches!(next, PaymentStatus::FundsHeld | PaymentStatus::Rejected)
    }
}

impl PaymentState for FundsHeldState {
    fn can_transition_to(&self, next: PaymentStatus) -> bool {
        matches!(next, PaymentStatus::SentToBiller)
    }
}

impl PaymentState for SentToBillerState {
    fn can_transition_to(&self, next: PaymentStatus) -> bool {
        matches!(
            next,
            PaymentStatus::Completed | PaymentStatus::Failed | PaymentStatus::Unknown
        )
    }
}

impl PaymentState for UnknownState {
    fn can_transition_to(&self, next: PaymentStatus) -> bool {
        matches!(next, PaymentStatus::Completed | PaymentStatus::Failed)
    }
}

impl PaymentState for FailedState {
    fn can_transition_to(&self, next: PaymentStatus) -> bool {
        matches!(next, PaymentStatus::Refunded)
    }
}

impl PaymentState for FinalState {
    fn can_transition_to(&self, _next: PaymentStatus) -> bool {
        false
    }
}

pub fn for_status(status: PaymentStatus) -> &'static dyn PaymentState {
    match status {
        PaymentStatus::Initiated => &InitiatedState,
        PaymentStatus::FundsHeld => &FundsHeldState,
        PaymentStatus::SentToBiller => &SentToBillerState,
        PaymentStatus::Unknown => &UnknownState,
        PaymentStatus::Failed => &FailedState,
        PaymentStatus::Completed | PaymentStatus::Rejected | PaymentStatus::Refunded => &FinalState,
    }
}
