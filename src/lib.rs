//! PayLink — bill-payment and wallet backend (modular monolith).
//!
//! One folder per module. Each module owns its own routes, domain logic and
//! database queries. Modules talk to each other only through the public
//! traits/structs re-exported from their `mod.rs` — never by reaching into
//! another module's files or tables.
//!
//! See `AGENTS.md` (master prompt) and `docs/design/` (diagrams).

pub mod app;
pub mod shared;
/// In-memory fakes for tests (so no track waits on another).
pub mod testing;

// ---- Track 1 (Person 1)
pub mod accounts_wallet;
pub mod audit;

// ---- Track 2 (Person 2)
pub mod biller_catalog;
pub mod fees_commissions;
pub mod fraud_checks;

// ---- Track 3 (Person 3)
pub mod biller_integration;
pub mod payment_processing;

// ---- Track 4 (Person 4)
pub mod notifications;
pub mod reconciliation;
