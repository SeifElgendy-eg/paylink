//! Notifications — OWNER: Track 4 (Person 4)
//! Table: notifications
//! FRs: FR-22, FR-23   Pattern: OBSERVER (subscribes to PaymentEvent)
//! Hard case #5: SMS outage never blocks or rolls back a payment.
//! 3 retries, then UNDELIVERED. Use shared::clock for retry timing in tests.

pub mod routes;
