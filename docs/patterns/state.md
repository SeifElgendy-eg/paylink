# Pattern Note: State (`PaymentStatus` Transitions)

## Problem
A payment moves through 8 states (`Initiated`, `FundsHeld`, `SentToBiller`, `Completed`, `Failed`, `Unknown`, `Rejected`, `Refunded`) with strict business rules—for example, `Unknown -> Refunded` is forbidden because money must stay held until the biller confirms or reconciliation resolves it, and terminal states (`Completed`, `Rejected`, `Refunded`) can never transition again.

## Implementation
- **`src/payment_processing/state.rs`**: Defines a `PaymentState` trait with `can_transition_to(&self, next: PaymentStatus) -> bool` and one unit struct per state (`InitiatedState`, `FundsHeldState`, `SentToBillerState`, `UnknownState`, `FailedState`, `CompletedState`, `RejectedState`, `RefundedState`).
- **`src/payment_processing/mod.rs`**: `PaymentStatus::can_transition_to(self, next)` delegates to the corresponding state object, and `PaymentTimeline` stamps each state's `*_at` column and returns chronological history.

## Benefits
- Transition rules are localized per state instead of scattered across `if`/`match` blocks in service code.
- All 64 state pairs (9 allowed, 55 forbidden) are exhaustively verified by pure unit tests without a database.