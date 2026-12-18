# ADR-0003: Module-Owned Tables in a Shared PostgreSQL Database

**Status:** Accepted · **Date:** 2026-12-18 · **Author:** Marwan (Track 3)

## Context
PayLink is a modular monolith where four tracks work in parallel on distinct domains (Accounts/Wallet, Fees/Fraud/Catalog, Payment Processing, Notifications/Reconciliation). Multiple flows—such as holding funds, recording a payment, capturing a hold, and booking fee income/commissions—must stay strictly consistent without double-charging or leaking money (NFR-5, hard cases #1, #2, #3, #4, #6)[cite: 1, 5]. We need clear data ownership boundaries so modules stay decoupled without sacrificing atomic financial transactions.

## Options considered
| Option | Good | Bad |
|---|---|---|
| A. Shared DB, free cross-module SQL | Fast to write initially | Hidden coupling, broken invariants, merge conflicts across tracks |
| B. Separate DB per module | Hard physical isolation | No atomic SQL transactions across wallet + payment; requires distributed sagas/2PC |
| C. Shared PostgreSQL DB, strict table ownership per module | Atomic single-DB transactions (`PgConnection` passed into traits), clear schema ownership, DB-enforced constraints | Requires team discipline and trait contracts (`WalletService`, `FeeService`, `FraudChecker`) |

## Decision
We use a single PostgreSQL database where each module strictly owns its tables and is the only writer to them; cross-module writes happen exclusively through Rust trait contracts (`WalletService`, `FeeService`, `FraudChecker`, `EventPublisher`) that accept the caller's open transaction (`&mut PgConnection`) when atomicity is required[cite: 1, 2, 3, 5].

## Consequences
- **Good:** Guarantees atomic payment + ledger updates in one ACID transaction (NFR-5), enforces financial invariants at the DB level (`UNIQUE (payment_id, type)`, `CHECK (amount > 0)`), and lets every track test in isolation using in-memory fakes (`FakeWallet`, `FakeFees`, `FakeBiller`) before other tracks merge[cite: 1].
- **Bad / risk:** Modules share one database instance and could accidentally query another module's tables directly. We limit this by code review, per-track folder ownership, and keeping cross-module access behind traits.
- **Where to see it in code:** `src/payment_processing/service.rs` (`PaymentDeps`), `src/accounts_wallet/mod.rs` (`WalletService`), `src/fees_commissions/mod.rs` (`FeeService`), `src/fraud_checks/mod.rs` (`FraudChecker`)[cite: 1, 2, 3].