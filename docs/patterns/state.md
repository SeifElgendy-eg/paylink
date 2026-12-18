# Design Pattern Note: State

**Author:** Marwan Mohammed Hassan (Track 3) · **Module:** `src/payment_processing/`
**AI tool:** Gemini · **Commits:** `f03d542` (red), `1129af9` (green)

## 1. Problem

A payment can be in one of eight states: Initiated, FundsHeld, SentToBiller,
Unknown, Completed, Failed, Rejected and Refunded. Section 2.5 of the brief
allows only nine moves between them, and FR-11 says nothing else is allowed.
Two of the rules are graded directly:

- Unknown can never go straight to Refunded. The money has to stay held until
  the biller answers or reconciliation settles it, so the path is
  Unknown → Failed → Refunded.
- Completed, Rejected and Refunded are final. A Completed payment stays
  Completed even after a post-completion refund (FR-27).

We wanted one place in the code that says which moves are legal, that every
track could read, and that we could test without a database.

## 2. Before (without the pattern)

In the Phase 2 skeleton the rule was only a stub in the module contract:

```rust
impl PaymentStatus {
    /// Section 2.5 rules. Track 3: TDD this (a test for every allowed AND
    /// every forbidden transition), then implement the State pattern.
    pub fn can_transition_to(self, _next: PaymentStatus) -> bool {
        todo!("Track 3: TDD this")
    }
}
```

The obvious way to fill it is one big `match` on pairs. It works, but every
rule for every state sits in one function, a new state means editing that
function in several places, and it's easy to add a `(Unknown, Refunded)` arm
by accident while fixing something else:

```rust
// the naive version we would have written
match (self, next) {
    (Initiated, FundsHeld) | (Initiated, Rejected) => true,
    (FundsHeld, SentToBiller) => true,
    (SentToBiller, Completed | Failed | Unknown) => true,
    (Unknown, Completed | Failed) => true,
    (Failed, Refunded) => true,
    _ => false,
}
```

## 3. AI prompt and answer

The prompt (from the Track 3 prompt log, Gemini):

> Shared the Track 3 TODO and `src/payment_processing/mod.rs` and asked to
> start `track-3/payment-states` using strict TDD (RED tests first, then the
> State pattern implementation).

What Gemini gave back: four unit tests that cover all 64 (from, to) pairs,
9 allowed and 55 forbidden, with a named test for Unknown → Refunded. Then a
`PaymentState` trait with one small struct per state, and
`PaymentStatus::can_transition_to` delegating to whichever struct matches the
current status.

To be honest about the process: this was a "write it with the pattern" prompt,
not a "refactor this existing code" prompt. There was no older working version
to refactor, only the `todo!()` above. The red commit `f03d542` is the tests
alone, and `1129af9` adds `state.rs`.

## 4. Critique of the AI's answer

**Fixed: test module in the wrong place.** The first answer put
`#[cfg(test)] mod tests` at the top of `mod.rs`. We moved it to the bottom
before committing, to follow Rust convention and our own rules in `AGENTS.md`.
Small, but it was the first thing we changed.

**Risky, and still true on `main`: the rules aren't enforced where it
matters.** `can_transition_to` is tested for all 64 pairs, but
`service.rs` never calls it. Every status change there is a direct
`UPDATE payments SET status = ...`. Nothing stops a future edit from writing an
illegal status, and the 64 tests would stay green. Two examples of how the
service gets around the state objects today:

- When a biller refuses, one `UPDATE` sets the status to Refunded and stamps
  `failed_at` and `refunded_at` with the same time. The payment "passes
  through" Failed only in the timestamps.
- When an Unknown payment is later found to have failed (re-query or
  callback), the same thing happens: Unknown → Failed → Refunded in a single
  statement.

The result is legal (it matches section 2.5's path), but the code never asks
the state objects first. The AI didn't flag this, and we only noticed it when we read
`service.rs` side by side with `state.rs` while writing this note. The fix we'd make
next is small: call `current.can_transition_to(next)` before each `UPDATE` and
return an error if it's false, or put the allowed "from" states in the
`WHERE` clause so the database refuses the change.

**Unnecessary: a trait and six structs for a nine-row table.** In Rust the
`match` in section 2 is just as readable and the compiler checks it's
exhaustive. The trait, the `&'static dyn PaymentState` and `for_status` add
indirection without adding behaviour, because each state only answers one
question ("can I go there?"). A full State pattern would also move the work of
each step (`handle()`: hold the money, call the biller, release the hold) into
the states. We kept the smaller version because the brief asked for this
pattern and the structs give us somewhere to put that work later, but we'd
call it a thin State pattern if asked.

**Wrong: the first pattern note.** Gemini also drafted the earlier version of
this note. It listed eight structs (`CompletedState`, `RejectedState`,
`RefundedState` and so on). The real code has six: the three final states
share one `FinalState` that refuses everything. A good reminder that AI-written
docs need the same check as AI-written code.

**Accepted:** the exhaustive 64-pair test. It's cheap, it runs without a
database, and it's what proves hard rule #5 in `AGENTS.md`.

## 5. Final code

`src/payment_processing/state.rs`, trimmed:

```rust
pub trait PaymentState {
    fn can_transition_to(&self, next: PaymentStatus) -> bool;
}

impl PaymentState for UnknownState {
    fn can_transition_to(&self, next: PaymentStatus) -> bool {
        // no Refunded here: Unknown -> Failed -> Refunded
        matches!(next, PaymentStatus::Completed | PaymentStatus::Failed)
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
```

and the public contract in `src/payment_processing/mod.rs`:

```rust
impl PaymentStatus {
    pub fn can_transition_to(self, next: PaymentStatus) -> bool {
        state::for_status(self).can_transition_to(next)
    }
}
```

The history side of the same decision lives next to it: `PaymentTimeline`
holds one `Option<DateTime<Utc>>` per state (`funds_held_at`,
`completed_at`, ...) and `history()` returns the stamped states in time order.
That's what replaced the payment history table (see `AGENTS.md` rule 6).

## 6. Where it lives

| Piece | File |
|---|---|
| Trait / interface | `src/payment_processing/state.rs` (`PaymentState`, `for_status`) |
| Implementations | `InitiatedState`, `FundsHeldState`, `SentToBillerState`, `UnknownState`, `FailedState`, `FinalState` in the same file |
| Public entry point | `PaymentStatus::can_transition_to` in `src/payment_processing/mod.rs` |
| Tests | unit tests at the bottom of `src/payment_processing/mod.rs` (all 64 pairs, plus `unknown_cannot_transition_directly_to_refunded`) |
| Where statuses are actually written | `src/payment_processing/service.rs` (direct `UPDATE`s, see the critique) |
