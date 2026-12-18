# Design Pattern Note: Observer (event-driven)

**Author:** Seif Eldin Elgendy (Track 4) · **Module:** `src/shared/events.rs`, `src/notifications/`

## 1. Problem

When a payment finishes, the customer must get an SMS + push (FR-22).
But the SMS provider can be slow or down, and that must **never** block or
roll back the payment (FR-23, hard case #5). At 100 payments/s (NFR-2), one
slow SMS call must not slow every payment.

## 2. Before (without the pattern)

The payment code calls the SMS provider itself:

```rust
// inside PaymentService::pay, after the biller says SUCCESS
payment.transition_to(Completed)?;
sms.send(&customer.phone, &format!("Paid {}", payment.total_amount)).await?; // ← provider down = payment fails
push.send(&customer.device, "Payment completed").await?;                    // ← 5 s timeout = payment waits
// every new reaction (email, reconciliation, analytics) = another line here
```

Why it hurts:
- SMS down → `?` fails the payment (breaks hard case #5).
- Slow SMS → every payment waits.
- Payment code must know every module that reacts to it.

## 3. AI prompt used

> **Context:** FR-22/23 + hard case #5; Observer pattern on `PaymentEvent`.
> **Task:** `NotificationSubscriber` implementing `EventSubscriber`: on COMPLETED / FAILED / REFUNDED / UNKNOWN write a notifications row and send SMS + push through an `SmsClient` trait (fake in tests); retry 3 times using `next_retry_at` and `FixedClock`, then UNDELIVERED.
>
> Then: **`RabbitMqPublisher` (lapin) implementing `EventPublisher`; a publish failure is logged, never returned.**

(Full rows: `docs/progress/track-4-events-devops.md`, prompt log.)

## 4. Critique of the AI's answer

| AI did | Problem | What we changed |
|---|---|---|
| `publish()` awaited the broker connection | Broker down → payment waits up to 5 s. Breaks rule 9. | `publish()` only puts the event in a 10 000-slot queue; one background task sends it. |
| No duplicate check in `notify()` | RabbitMQ can deliver twice → customer gets 2 SMS. | Per-payment lock + insert only if this (payment, channel, message) is new. |
| Failed event: nack + requeue right away | All retries in milliseconds; with 8 consumers the retry count resets on each one. | Retry in place after 2, 4, 8 s; event stays unacked, so a crash still returns it. |
| Sent "confirmed" events to an exchange with no queue yet | After a broker restart, confirmed events landed nowhere. | Publisher declares and binds the queue itself. |
| Tests counted every event on the shared exchange | Parallel tests saw each other's events → wrong counts, one flaky test. | Each test counts only its own `payment_id`; unknown accounts are dropped. |
| Double-send test had nothing running at the same time | Passed even with the lock deleted. | Fill the queue first, then start 8 consumers: fails without the lock. |

## 5. Final code

The contract (subject and observers never know each other):

```rust
// src/shared/events.rs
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

The payment side (Track 3) only does this, after its transaction commits:

```rust
state.events.publish(PaymentEvent { status: Completed, total_amount, .. }).await; // returns at once
```

One observer:

```rust
// src/notifications/mod.rs
impl EventSubscriber for NotificationSubscriber {
    async fn on_event(&self, event: &PaymentEvent) -> Result<(), SubscriberError> {
        let Some(message) = message_for(event) else { return Ok(()) }; // not every status notifies
        match self.notify(event, &message).await {
            Ok(()) => Ok(()),
            Err(e) if is_permanent(&e) => Ok(()),   // unknown account/payment: log + drop
            Err(e) => Err(e.into()),                // DB blip: consumer retries 2/4/8 s
        }
    }
}
```

`notify()` stores one row per channel, then tries to send. Provider down →
the row stays and `retry_due()` tries again every minute, 3 times, then
`UNDELIVERED`. The payment is never touched.

## 6. Where it lives

| Piece | File |
|---|---|
| Event + traits (`PaymentEvent`, `EventPublisher`, `EventSubscriber`) | `src/shared/events.rs` |
| Publishers: `RabbitMqPublisher` (real), `InMemoryPublisher` (tests) | `src/shared/events.rs` |
| Consumer loop (`consume`: retry 2/4/8 s, ack after success) | `src/shared/events.rs` |
| Observer: `NotificationSubscriber`, 8 workers (`spawn_workers`) | `src/notifications/mod.rs` |
| Wiring (`AppState::events`, workers started when `AMQP_URL` is set) | `src/app.rs`, `src/main.rs` |
| Tests | `tests/hard_case_5_notification_outage.rs`, `tests/rabbitmq_events.rs`, `tests/notifications.rs` |
