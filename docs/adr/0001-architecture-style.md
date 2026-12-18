# ADR-0001: Modular monolith

**Status:** Accepted · **Date:** 2026-12-18

## Context
PayLink has 8 modules (accounts & wallet, catalog, fees, fraud, payment processing, biller integration, notifications, reconciliation). Four students build them at the same time with a hard deadline. A payment must hold money, call a biller and capture or release it with no double charge and no negative balance (hard cases #4 and #6), which is easiest inside one database transaction. Biller-specific code must stay in one place (NFR-4).

## Options considered
1. **Microservices:** one service and one database per module. Each module can be deployed and scaled on its own, but a payment then spans several services, which needs sagas or a distributed transaction, plus service discovery and much more ops work than 4 people can deliver by the deadline.
2. **Layered monolith:** controllers / services / repositories across the whole app. Simple, but nothing stops one module from reaching into another's tables, so 4 people working in parallel collide.
3. **Modular monolith:** one Rust binary and one PostgreSQL database, split into modules with a public contract each (`src/<module>/mod.rs`, traits such as `WalletService`, `FeeService`, `FraudChecker`, `BillerAdapter`, `EventPublisher`) and table ownership (ADR-0003).

## Decision
Option 3. Each module owns its folder and tables and talks to the others only through its contract. Money moves inside one database transaction with the wallet row locked. Notifications leave the process through RabbitMQ (ADR-0002), so a slow SMS provider never blocks a payment.

## Consequences
- ✅ Atomic money movement and simple deployment: one image, one `docker compose up`.
- ✅ Parallel work: each track edits its own folder and uses the fakes in `src/testing/` until the real module merges.
- ✅ A new biller touches only `src/biller_integration/` + config (hard case #8, NFR-4).
- ❌ Every module scales together; a heavy module can't get its own servers.
- ❌ Module boundaries are enforced by convention and PR review (plus the PR bot), not by the network. One shared database means a bad migration affects everyone, so merged migrations are never edited and new ones are additive only.
- If one module ever needs independent scaling (for example biller integration), its trait contract is the seam where it could be split into a service.
