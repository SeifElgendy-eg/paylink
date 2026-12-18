# Design patterns in PayLink and why we used them

This is a walk through every design pattern that is actually in the code on
`main`, what problem in PayLink it solves, and what we would do differently if
we had more time. All code below is copied from the repo and trimmed.

We did not set out to "use patterns" for their own sake. Most of them showed up
because the requirements forced the same question again and again: how do we
change one thing (a fee, a limit, a biller) without touching the payment code
that three other people are also editing?

---

## 1. Strategy: fee calculation

**File:** `src/fees_commissions/mod.rs`

PayLink has four fee rules (section 2.6, FR-16): electricity and water pay a
flat 2.50 EGP, mobile top-up is 1.5% with a 1.00 minimum, internet is tiered
(2.00 up to 200, 4.00 above), and a running promotion makes the fee zero. On
top of that, FR-24 says an admin can change these values without a redeploy.

Without a pattern this would be one big `match` inside the payment code, with
the numbers typed in. Every new fee type would mean editing the payment engine,
and the hard-coded numbers would break FR-24 straight away.

So each rule is its own type behind one trait:

```rust
pub trait FeeCalculator: Send + Sync {
    fn calculate(&self, bill_amount: Money) -> Money;
}

impl FeeCalculator for PercentageFee {
    fn calculate(&self, bill_amount: Money) -> Money {
        round_egp(bill_amount * self.rate).max(self.min_fee)
    }
}
```

`DbFeeService::quote` reads the `fee_rules` row and the `promotions` table on
every call, then picks the calculator:

```rust
let calculator: Box<dyn FeeCalculator> = if row.promotion_active {
    Box::new(PromotionFee)
} else {
    row.rule.to_calculator()?
};
```

What we liked: each strategy is a few lines and has its own unit test (the
1.5% rule is tested at 50, 1000 and 101.70 EGP, where rounding matters). The
payment engine only ever sees `FeeService::quote` and gets back a `FeeQuote`.

The honest downside is that `FeeType` in the database still has to match the
Rust enum. Adding a fifth fee type means a new struct, a new enum variant and a
migration to widen the CHECK constraint. Strategy makes the calculation easy to
add, not the storage.

---

## 2. Chain of Responsibility: fraud checks

**File:** `src/fraud_checks/mod.rs`

Before money is held, a payment goes through four checks in a fixed order:
blocked account, velocity (more than 5 payments in 60 seconds blocks the
account for 10 minutes, FR-19), single payment between 5 and 10,000, and the
daily limit (5,000 basic, 30,000 verified, FR-18). The customer must get a
clear reason from whichever check refused them.

Each rule implements one small trait, and the chain runs them until one says no:

```rust
pub trait FraudRule: Send + Sync {
    fn check(&self, ctx: &FraudContext) -> Result<(), Rejection>;
}

impl FraudRuleChain {
    /// Run rules in order; stop at the first rejection.
    pub fn run(&self, ctx: &FraudContext) -> Result<(), Rejection> {
        self.rules.iter().try_for_each(|rule| rule.check(ctx))
    }
}
```

The order and the limits are not in the code. `FraudRuleChain::load` reads the
`fraud_rules` table, drops disabled rows and sorts by `chain_order`. That gives
us FR-24 for free: an admin can switch a rule off or raise a limit and the next
payment uses it, because the payment route calls `load` per request.

Without the chain we would have a long `if / else if` block in
`payment_processing`, and Track 2 and Track 3 would be editing the same
function all week. With it, Track 3 only depends on the `FraudChecker` trait
and used `AllowAllFraud` / `RejectAllFraud` from `src/testing/` until the real
rules were merged.

Strictly speaking this is the "list of handlers" version of the pattern, not
the textbook one where each handler holds a pointer to the next. We think that
is fine in Rust (`try_for_each` already stops at the first `Err`). One real
limitation: `FraudContext` has to be built after the wallet row is locked, or
two payments at the same moment both read the same `paid_today` and both pass.
The pattern doesn't protect you from that; the transaction does.

---

## 3. State: the payment life cycle

**Files:** `src/payment_processing/state.rs`, `PaymentStatus::can_transition_to`
in `src/payment_processing/mod.rs`

FR-11 says a payment follows section 2.5 and no other transitions. The tricky
ones are graded: Unknown can never go straight to Refunded (it has to go
Unknown → Failed → Refunded), and a Completed payment stays Completed even
after a refund (FR-27).

Each state is a small struct that knows where it is allowed to go next:

```rust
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
```

and `for_status` maps the stored enum to its state object. Completed, Rejected
and Refunded all share `FinalState`, which refuses everything. The unit tests
check all 64 pairs against the 9 allowed transitions in the diagram, plus a
named test for `unknown_cannot_transition_directly_to_refunded`.

We'll be honest about where this is thin. Our states only answer one question
(can I go there?). The actual work of each step, holding funds, calling the
biller, releasing the hold, still lives in `payment_processing/service.rs`, and
the `UPDATE payments` statements there set the new status themselves. So the
State objects are the single written-down source of the rules and are tested
hard, but the service code is not forced through them on every write. A fuller
State pattern would put `handle()` on each state. With the deadline we chose
the smaller version, and we'd call that out if asked.

---

## 4. Adapter: talking to billers

**Folder:** `src/biller_integration/`

This is the pattern that paid off the most. Every biller speaks a different
language:

- ElectroCo v1 is REST/JSON with `meter_number` and amounts in pounds.
- ElectroCo v2 (the Phase 2 change request) renamed fields to `meterId` /
  `paymentRef`, sends amounts as integer piasters and signs every request with
  HMAC-SHA256.
- AquaCo is SOAP/XML.
- TopUpNet answers "pending" and tells us the result later through a callback
  (FR-14).

The rest of the system must not know any of this (NFR-4, hard case #8). So all
adapters implement one trait and return one shape, `BillerResult`:

```rust
#[async_trait]
pub trait BillerAdapter: Send + Sync {
    async fn inquire(&self, fields: &Value) -> Result<BillQuote, BillerError>;
    async fn pay(&self, request: &PaymentRequest) -> Result<BillerResult, BillerError>;
    async fn query_status(&self, payment_reference: &str) -> Result<BillerResult, BillerError>;
}
```

Inside, each adapter does its own translation. Here is the whole v2 change to
the pay request:

```rust
pub fn pay_body(request: &PaymentRequest) -> Result<Value, BillerError> {
    Ok(json!({
        "paymentRef": request.reference,
        "meterId": meter_number(&request.fields)?,
        "amountPiasters": to_piasters(request.bill_amount)?,
    }))
}
```

When the ElectroCo v2 change came in, this saved us. The commit that added it
touched `electroco_v2.rs`, one `pub mod` line in `biller_integration/mod.rs`,
and `Cargo.toml` for the HMAC crates. Nothing in payments, fees, wallet or
notifications changed, which is exactly what NFR-4's "git diff audit" asks for.
Timeouts also live in the adapter (10 seconds, then `BillerError::Timeout`, and
the payment becomes Unknown), so a slow ElectroCo can't hang AquaCo payments
(hard case #2, NFR-3).

Trade-off: the common trait is a lowest common denominator. TopUpNet's callback
doesn't fit `pay()` returning a final answer, so we added
`BillerOutcome::Pending` and a separate `parse_callback`. Every adapter now has
to think about a "pending" case even if its biller never sends one.

**NetCo** (the batch CSV biller, optional in FR-15) is built. It is one more
file, `src/biller_integration/netco.rs`, implementing `BillerAdapter`: inquiry
is `GET /accounts/{account_number}`, a payment is a one-line CSV batch
(`reference,account_number,amount`) posted to `/batches`, and the status check
is `GET /batches/{reference}`. Each CSV answer line is turned into the same
`BillerResult` as every other biller. Apart from that file it needed one
`"netco"` line in the factory, its mock in `mock_billers/netco/` and a row in
the demo seed. Nothing in payments changed, which is the point of the pattern
(and hard case #8). It was written on branch `track-1/netco`, which is being
merged as we finish this document.

---

## 5. Factory: picking the adapter

**File:** `src/biller_integration/mod.rs`

Each biller row in the catalog has an `adapter_key`. The payment route needs an
adapter for whatever service the customer chose, without importing ElectroCo or
AquaCo by name. That's `BillerFactory::for_key`:

```rust
pub fn for_key(adapter_key: &str) -> Option<Arc<dyn BillerAdapter>> {
    match adapter_key {
        "electroco_v1" => Some(Arc::new(electroco_v1::ElectroCoV1::from_env())),
        "electroco_v2" => electroco_v2::ElectroCoV2::from_env()
            .map(|adapter| Arc::new(adapter) as Arc<dyn BillerAdapter>),
        "aquaco" => Some(Arc::new(aquaco::AquaCo::from_env())),
        "topupnet" => Some(Arc::new(topupnet::TopUpNet::from_env())),
        _ => None,
    }
}
```

Switching ElectroCo from v1 to v2 is then a config change (the biller's
`adapter_key`), not a code change outside this folder. The v2 arm returns
`None` when `ELECTROCO_V2_SECRET` is missing, on purpose: we'd rather fail
loudly than sign requests with a default secret.

It's a simple factory, a `match` on a string. A new biller still means one new
line here, so "zero edits to existing files" is not literally true; it's zero
edits outside `biller_integration/`. A registry that adapters add themselves to
would remove that line, but for five billers it felt like overkill. Also, it
builds a fresh adapter (and HTTP client) per call; caching them would be a
cheap performance win for the NFR-2 load test.

---

## 6. Observer: payment events and notifications

**Files:** `src/shared/events.rs`, `src/notifications/mod.rs`

Hard case #5: the SMS provider is down when a payment completes. The payment
must still complete, and the SMS is retried and finally marked undelivered
(FR-22, FR-23). If the payment code called the SMS client directly, an SMS
outage would either slow the payment down or roll it back.

So payments only announce what happened, and whoever cares listens:

```rust
#[async_trait]
pub trait EventPublisher: Send + Sync {
    /// Must never block or fail the payment. Log errors, don't return them up.
    async fn publish(&self, event: PaymentEvent);
}

#[async_trait]
pub trait EventSubscriber: Send + Sync {
    async fn on_event(&self, event: &PaymentEvent) -> Result<(), SubscriberError>;
}
```

Notice `publish` returns nothing. There is no error for the payment code to
handle, so it can't accidentally fail a payment over a notification. In
production `RabbitMqPublisher::publish` just does a `try_send` into an
in-process queue; a background task pushes events to a RabbitMQ fanout exchange
and keeps retrying while the broker is down. `NotificationSubscriber` consumes
from its own queue, stores the notification and handles the SMS retries. In
tests, `InMemoryPublisher` records events so we can assert on `published`.

One thing bit us and is now a rule in AGENTS.md: publish only after the
transaction commits. The subscriber drops events whose payment it can't find,
so an event sent from inside an open transaction could arrive first and the
customer never got an SMS.

Limitations: right now Notifications is the only subscriber; reconciliation
works from the settlement file, not from events. And the publisher's buffer is
in memory (10,000 events), so a crash during a broker outage loses what was
queued. The code comment says it plainly: an outbox table is the upgrade.

---

## Also in the code: dependency injection through traits

This isn't a GoF pattern, but it held the whole project together. The payment
engine never names a concrete wallet, fee, fraud or biller type. It takes a
bundle of trait objects:

```rust
pub wallet: &'a dyn WalletService,
pub fees: &'a dyn FeeService,
pub fraud: &'a dyn FraudChecker,
pub biller: &'a dyn BillerAdapter,
pub events: &'a dyn EventPublisher,
pub clock: &'a dyn Clock,
```

The real route passes `DbWallet`, `DbFeeService`, `FraudRuleChain::load(..)`
and the factory's adapter. Tests pass `FakeWallet`, `FakeFees`,
`AllowAllFraud` / `RejectAllFraud` and `FakeBiller` from `src/testing/`, plus
`FixedClock` so no test sleeps. This is what let four people build in parallel:
Track 3 had a working, tested payment engine before Track 1's ledger or Track
2's fees were merged. It also backs NFR-6 (testability).

Each module's `mod.rs` works as its public contract (`WalletService`,
`FeeService`, `FraudChecker`, ...). We'd describe that as "interfaces at module
boundaries" rather than a real Repository pattern: the SQL lives inside the
services (`DbFeeService`, `DbWallet`), not in separate repository objects.

---

## Summary

| Pattern | Where | Why, in one line |
|---|---|---|
| Strategy | `src/fees_commissions/mod.rs` | Four fee rules, picked from the DB at runtime, so fees change without touching payments (FR-16, FR-24) |
| Chain of Responsibility | `src/fraud_checks/mod.rs` | Ordered, admin-editable checks that stop at the first clear refusal (FR-18, FR-19, FR-24) |
| State | `src/payment_processing/state.rs` | One tested place that says which status changes are legal (FR-11, Unknown never goes straight to Refunded) |
| Adapter | `src/biller_integration/*.rs` | REST, SOAP, signed v2 and async callbacks all become one `BillerResult` (NFR-4, hard case #8) |
| Factory | `BillerFactory::for_key` | Picks the adapter from the catalog's `adapter_key`, so v1 → v2 is a config change |
| Observer | `src/shared/events.rs`, `src/notifications/` | Payments publish and move on, so an SMS outage can't block or roll back a payment (hard case #5) |
| DI via traits + fakes | `src/testing/`, `PaymentDeps` | Tracks built and tested in parallel against fakes (NFR-6) |
