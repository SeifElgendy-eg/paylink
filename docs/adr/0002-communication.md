# ADR-0002: Event-driven notifications, synchronous billers

**Status:** Accepted · **Date:** 2026-12-18 · **Author:** Seif Eldin Elgendy (Track 4)

## Context

A payment touches slow, unreliable outside systems: billers and the SMS/push
provider. The rules that push on how modules talk:

- **Hard case #5 / FR-23:** an SMS outage must never block or roll back a payment.
- **FR-22:** the customer still gets an SMS + push for completed and failed payments.
- **NFR-2:** 100 payments/s. One slow SMS call must not slow every payment.
- **FR-13 / hard case #2:** a biller that doesn't answer in 10 s makes the payment `UNKNOWN`.
- **NFR-4:** biller details stay inside `biller_integration`.

## Options considered

| Option | Good | Bad |
|---|---|---|
| **A. All synchronous** (payment calls SMS directly) | Simple. One code path. | SMS outage fails or delays payments (breaks hard case #5). |
| **B. All event-driven** (billers too) | Fully decoupled. | Customer needs the biller's answer now. Async billing = harder idempotency, harder demo. |
| **C. Mixed: billers sync, side effects via a broker** | Payment gets its answer; slow side effects can't hurt it. | Two styles to understand. Needs RabbitMQ + retry code. |

## Decision

**Option C.**
- **Billers: synchronous HTTP** with a 10 s timeout (`BillerAdapter`). No answer → `UNKNOWN` → re-query 1/5/15 min. TopUpNet answers later by callback (`POST /callbacks/topupnet`).
- **Notifications: events over RabbitMQ.** Payment Processing publishes a `PaymentEvent` to fanout exchange `paylink.payment_events` **after its transaction commits**. Notifications reads its own durable queue `paylink.notifications`.
- **Reconciliation: batch.** Run on a settlement file (`POST /reconciliation/run`). It reads payments; it never changes them.

## Consequences

- **Good:**
  - SMS down → payment still completes. Row stays, retried 3 times, then `UNDELIVERED` (hard case #5 test).
  - `publish()` never waits on the broker: it drops the event into a 10 000-slot in-memory queue and returns (NFR-2).
  - 8 consumers share the queue (`prefetch 1`), so one slow SMS holds up one event, not all.
  - A new subscriber = a new queue bound to the same exchange. Payment code doesn't change.
- **Bad / risk, and how we limit it:**
  - **Duplicate delivery** (RabbitMQ can redeliver). → Per-payment lock + "insert only if absent", so no second SMS.
  - **Event before the payment row exists.** → Rule: publish only after commit (AGENTS.md rule 9). Unknown payment = logged and dropped.
  - **Broker down.** → Events wait in the in-memory queue; sender retries every 1 s with publisher confirms (5 s timeout). Limit: an app restart during an outage loses queued events (marked `shortcut:`).
  - **Subscriber's DB down.** → Event stays unacked, retried after 2, 4, 8 s, then logged and dropped.
  - **More moving parts.** → RabbitMQ in compose with a healthcheck; CI runs the broker tests against a real RabbitMQ.
- **Where to see it in code:**
  - Contract + RabbitMQ: `src/shared/events.rs` (`PaymentEvent`, `EventPublisher`, `EventSubscriber`, `RabbitMqPublisher`, `consume`)
  - Subscriber: `src/notifications/mod.rs` (`NotificationSubscriber`, `spawn_workers`)
  - Wiring: `src/main.rs`, `AppState::events` in `src/app.rs`
  - Tests: `tests/hard_case_5_notification_outage.rs`, `tests/rabbitmq_events.rs`
  - Diagrams: `docs/design/package_diagram.puml`, `docs/design/sequence_diagrams/pay_a_bill.puml`
