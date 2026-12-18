# PayLink — Phase 2 Final Report

**Course:** Advanced Software Engineering · **Team:** 4 students · **Submitted:** 18–19 December 2026
**Repository:** `github.com/SeifElgendy-eg/paylink` (private) · **Stack:** Rust 2024, Axum 0.8, PostgreSQL 17, RabbitMQ, Docker, GitHub Actions

---

## 1. Summary and what changed since Phase 1

In Phase 1 we wrote the requirements, the user stories and the first design. In Phase 2 we built it. PayLink is now a working backend where a customer (or an agent at a counter) can top up a wallet, look up a bill, and pay it to one of five billers. Each biller speaks a different protocol. Money is held first, the biller is called, and then the payment is either captured or released. Customers get an SMS and a push notification, support staff can reconcile a biller's settlement file against our records, and every money movement leaves an audit trail.

What changed from the Phase 1 design:
- **Payment history.** We dropped the separate history table. Each payment now has one timestamp column per state (`funds_held_at`, `completed_at`, …) plus `resolved_by` and `biller_response_code` (gap 4, see section 5).
- **Notifications went event-driven.** Notifications run over RabbitMQ instead of a direct call, so a dead SMS provider can't slow down or roll back a payment (ADR-0002).
- **Limits live in the database.** Fees and fraud limits moved out of code into `fee_rules`, `promotions` and `fraud_rules`, so an admin's change applies to the very next payment (FR-24).
- **Two new billers.** ElectroCo released API v2 (the change request) and we added NetCo, a batch CSV biller. Both are contained in the biller integration module.

## 2. Architecture

PayLink is a **modular monolith**: one Rust binary and one PostgreSQL database, split into eight modules. Each module owns a folder (`src/<module>/`), its tables, and a public contract in `src/<module>/mod.rs`. Other modules only call that contract, never the internals. The package diagram is in `docs/design/package_diagram.puml`.

| Module | Owns | Talks to others through |
|---|---|---|
| Accounts & Wallet | accounts, wallets, top_ups, ledger_entries | `WalletService` (hold / capture / release / credit) |
| Audit | audit_logs (append-only) | `audit::record` in the caller's transaction |
| Biller Catalog | billers, biller_services | `find_service`, `GET /billers` |
| Fees & Commissions | fee_rules, promotions, commissions | `FeeService` |
| Fraud Checks | fraud_rules | `FraudChecker` |
| Payment Processing | payments | the payment endpoints; the payment state machine |
| Biller Integration | (no tables) | `BillerAdapter` + `BillerFactory` |
| Notifications / Reconciliation | notifications, reconciliation_* | `EventPublisher` / settlement-file endpoint |

A payment request goes through these steps:

1. **Check the key.** The `Idempotency-Key` is checked first; a repeat returns the first result.
2. **Get the fee.** The fee is quoted from the live `fee_rules` row, or 0.00 if a promotion is running.
3. **Check, hold, record.** In one transaction, the fraud chain runs; if it passes, a `HOLD` ledger entry is written and the payment row is saved as `SENT_TO_BILLER`.
4. **Call the biller.** This happens outside any transaction, with a 10-second timeout.
5. **Settle it.** In a second transaction, a success becomes `FINAL_CHARGE` plus fee income plus the agent's commission, and a refusal becomes `RELEASE_HOLD`. A timeout becomes `UNKNOWN`, the money stays held, and we re-query the biller after 1, 5 and 15 minutes.
6. **Tell the customer.** After the commit, a `PaymentEvent` goes to RabbitMQ, and the notifications worker sends the SMS and push.

## 3. Architecture Decision Records

- **ADR-0001: Modular monolith** (`docs/adr/0001-architecture-style.md`). Microservices would have turned every payment into a distributed transaction across wallet, fees and payments. Four people can't build and run that by the deadline. A monolith with strict module contracts gives us atomic money movement in a single transaction and lets four people work in parallel. The cost: everything scales together, and the boundaries are enforced by review rather than by the network.
- **ADR-0002: Communication style** (`docs/adr/0002-communication.md`). We use three styles, each for a reason. Billers are synchronous HTTP with a timeout, because we need the answer to finish the payment (TopUpNet answers later by callback). Notifications are asynchronous events over RabbitMQ, published only after the transaction commits. Reconciliation is batch: a settlement file goes in, a report comes out.
- **ADR-0003: Data ownership** (`docs/adr/0003-data-ownership.md`). One database, but each table has exactly one module that writes it. A module that needs to change another module's data calls that module's trait and passes along its open transaction, so the change is still atomic.

## 4. Quality analysis

| NFR | How we meet it | Evidence |
|---|---|---|
| **NFR-1 Correctness** (no negative balance, no double charge) | Every wallet change locks the wallet row (`SELECT … FOR UPDATE`). Balances are never stored; they are summed from the ledger. The database allows one ledger entry per (payment, type). Idempotency keys are stored with a request hash: a repeat returns the first result, a different body gets 409. | `tests/hard_case_4_concurrent_payments.rs`, `hard_case_1_duplicate_request.rs`, `hard_case_6_duplicate_callback.rs`, `tests/payment_api.rs` |
| **NFR-2 Performance** (100 payments/s for 60 s) | Async I/O (Tokio), a connection pool, no locks held during the biller call, notifications off the request path. | Load test **not run yet** (see section 9) |
| **NFR-3 Resilience** | 10-second biller timeout → `UNKNOWN`, money stays held, re-query schedule. The SMS outage is retried 3 times, then marked `UNDELIVERED`, and the payment still completes. The publisher reconnects to the broker. | `hard_case_2_biller_timeout.rs`, `hard_case_5_notification_outage.rs` |
| **NFR-4 Modifiability** | All biller-specific code is in `src/biller_integration/`; the adapter is chosen by `billers.adapter_key`. | ElectroCo v2 (PR #12) and NetCo (PR #31) only touch that module, config and mocks |
| **NFR-5 Auditability** | Every money movement and admin/support action writes an `audit_logs` row in the same transaction. A database trigger blocks UPDATE, DELETE and TRUNCATE on that table. | `tests/database_schema.rs`, `tests/reconciliation.rs` (`…_is_audited`) |
| **NFR-6 Testability** | Every module depends on traits, so tests swap in fakes (`src/testing/`) and a fixed clock (no sleeps). Coverage is measured by `cargo-llvm-cov` in CI. | CI job `build-lint-test`; coverage report artifact on every run |

## 5. Data model

The ER diagram is in `docs/design/entity_relationship_diagram.puml` and the real schema in `migrations/0001`–`0008`. The database enforces several rules itself:

- **Ledger amounts are always positive**; the entry type (`TOP_UP`, `HOLD`, `RELEASE_HOLD`, `FINAL_CHARGE`, `REFUND`, `FEE_INCOME`, `COMMISSION`) gives the direction. So a sign bug can't silently flip money around.
- **`payments.total_amount = bill_amount + service_fee`** is a CHECK constraint.
- **Status columns are VARCHAR plus a CHECK** with exactly the Rust enum values.
- **Merged migrations are never edited.** New ones are additive only, so an older release can roll back onto a newer database.

**Gap 4 decision.** Instead of a `payment_history` table we keep one timestamp per state on the payment row. A payment can only move forward through the state machine, and each state happens at most once, so a history table would store the same information with an extra join and an extra write per transition. The per-state columns answer "when did this payment get held / completed / fail?" in a single row read, and `resolved_by` records who settled an unknown payment (re-query, callback or reconciliation).

## 6. Design patterns

The full write-up with code excerpts is in `docs/report/design-patterns.md`, and each pattern has its own note in `docs/report/pattern-*.md` and `docs/patterns/`. In short:

| Pattern | Where | Why we needed it |
|---|---|---|
| **Strategy** | `src/fees_commissions/` (`FeeCalculator`) | Four fee types (fixed, percentage with minimum, tiered, promotion), picked at runtime from the stored rule. |
| **Chain of Responsibility** | `src/fraud_checks/` (`FraudRuleChain`) | Four fraud checks in an admin-controlled order; the first failure stops the payment with a clear reason. |
| **State** | `src/payment_processing/state.rs` | Eight payment states with strict transitions (Unknown can never jump to Refunded). |
| **Adapter** | `src/biller_integration/` (`BillerAdapter`) | JSON, SOAP/XML, async callback, signed v2 and batch CSV billers, all translated into one `BillerResult`. |
| **Factory** | `BillerFactory::for_key` | Chooses the adapter from the database (`adapter_key`), so switching ElectroCo to v2 is a data change. |
| **Observer** | `EventPublisher` / `EventSubscriber` | Payments publish events; notifications subscribe. The payment never waits for an SMS. |

## 7. Testing and TDD

Every feature was built as three commits: `test: … (red)`, then `feat: … (green)`, then optionally `refactor:`. We always merged with merge commits, never squash, so the order stays visible in history. A few examples from `main`:

| Feature | Red | Green |
|---|---|---|
| ElectroCo v1 adapter + timeout | `dca0bc7` | `2805456` |
| AquaCo SOAP/XML adapter | `52d4170` | `2e17a10` |
| Payment execution, idempotency, refusal, timeout | `f136a07` | `88395a4` |
| Fee strategies + fraud chain + catalog | `f6d2de8` | `52092d6` |
| Payment API end to end | `ab89f54` | `7953cae` |
| Reconciliation runs audited | `54274d5` | `a7833f6` |

Tests run against a real PostgreSQL in CI: each `#[sqlx::test]` gets a fresh migrated database. A bot comment on every PR checks the red→green commit order, track ownership, edited migrations and floats used for money.

**Hard cases**

| # | Case | Test | Result |
|---|---|---|---|
| 1 | Same request sent twice | `tests/hard_case_1_duplicate_request.rs` | ✅ one payment, same answer |
| 2 | ElectroCo answers after 12 s | `tests/hard_case_2_biller_timeout.rs` | ✅ `UNKNOWN`, money held, re-query scheduled |
| 3 | AquaCo refuses | `tests/hard_case_3_biller_refusal.rs` | ✅ `FAILED`, hold released, SMS with reason |
| 4 | Two payments at once, not enough money for both | `tests/hard_case_4_concurrent_payments.rs` | ✅ one passes, one rejected, balance never negative |
| 5 | SMS provider down | `tests/hard_case_5_notification_outage.rs` | ✅ payment completed, 3 retries, then `UNDELIVERED` |
| 6 | TopUpNet sends the success callback twice | `tests/hard_case_6_duplicate_callback.rs` | ✅ completed once, second ignored |
| 7 | Settlement file disagrees with us | `tests/hard_case_7_reconciliation_mismatch.rs` | ✅ discrepancy flagged |
| 8 | Add a new biller | NetCo, PR #31 | ✅ only `biller_integration`, mock, compose and seed changed; a dedicated test file is still to do |

**Integration caught a real bug.** The payment engine's unit tests used a fake wallet and all passed. Once we connected the real wallet behind `POST /payments`, every payment failed: the money hold was written before the payment row existed, and the ledger's foreign key refused it. The end-to-end test in `tests/payment_api.rs` found it, and the fix was a two-line reorder inside the same transaction. It's a good argument for having both kinds of test.

**Coverage.** CI measures domain line coverage with `cargo-llvm-cov` on every run and flags anything under 70%. The hard 70% gate (`ENFORCE_COVERAGE`) is still off; turning it on is on our list before the `final` tag.

## 8. Change request: ElectroCo API v2

ElectroCo v2 renamed its fields, switched amounts from pounds to piasters, and requires every request to be signed with HMAC. We wrote the v2 tests first, then added `src/biller_integration/electroco_v2.rs` and one line in `BillerFactory`. Switching a biller from v1 to v2 is a data change: `billers.adapter_key = 'electroco_v2'`. The PR (#12) touches no file outside `biller_integration`, the mock biller and config. That is the NFR-4 evidence, and NetCo (PR #31) later repeated it for a brand-new biller.

## 9. DevOps and deployment

- **CI (GitHub Actions).** On every PR it runs format, clippy with warnings as errors, and the full test suite against a Postgres service, plus coverage. A `compose-smoke` job builds every image and boots the whole stack (app, Postgres, RabbitMQ, 5 mock billers, SMS mock), then checks `/health`. Docs-only PRs skip the Rust build.
- **CD.** On `main` it builds the images, deploys them locally, and runs a health check. If the check passes, it promotes the image to `:stable`; if it fails, it rolls back to the last `:stable`. A manual "simulate bad release" switch exists for the demo.
- **Running it:** `cp .env.example .env && docker compose up`. Two commands, as in the README.
- **Load test (NFR-2).** Now that `POST /payments` exists, this is runnable, but we have **not run it yet**, so we don't claim the 100 payments per second figure.

**Deployment comparison** (full table with sources in `docs/report/deployment-comparison.md`):

| | Local (today) | AWS (Fargate + RDS + MQ) | Render + CloudAMQP |
|---|---|---|---|
| Cost / month | $0 | ≈ $240 (≈ $50–80 with CloudAMQP) | ≈ $45–95 |
| Scaling | none | best | easy, fewer knobs |
| Main risk | not reachable by users | cost surprises, most config | two vendors, less control |

For a student project heading to a first real deployment we'd pick Render + CloudAMQP: it's cheap and easy to set up. We'd move to AWS when traffic or compliance needs justify the extra cost and setup.

## 10. Use of AI

Each of us worked with an AI assistant: Claude, Gemini, or DeepSeek through OpenCode. They worked from the same master prompt (`AGENTS.md`), which spells out the rules that must never break: decimal money only, balances never stored, locking, audit, the state machine, idempotency, and publishing events only after commit. Every prompt that shaped the code is logged in the track files and collected into `docs/prompt-log.md`.

**What helped:** writing boundary tests quickly (200.00 vs 200.01, 4.99 vs 5.00), boilerplate for the adapters and mocks, and reviewing PRs against the master prompt's rules.

**What we rejected or fixed:**
1. **Free payments from bad rules.** A fee rule with a missing value became a fee of 0.00. We changed it to a configuration error, because a mistake must not become a free payment.
2. **The velocity rule off by one.** "More than 5 payments in 60 s" was first read as rejecting the 5th payment. A test now pins it: the 6th is rejected and blocks the account for 10 minutes.
3. **Billers seeded as a migration.** That would have clashed with existing tests. We moved the demo catalog to a startup seed and kept only the fraud limits as a migration.
4. **An API change that would break a test.** Adding an actor argument to `reconciliation::run` would have forced an edit to the hard case #7 test. We added `run_by` instead, so no existing test changed.
5. **Publishing before commit.** An early design published events inside the open transaction. Since the consumer drops events for payments it can't find, the SMS would be lost. We made publish-after-commit a written rule.
6. **The hold before the payment row.** This is the payment engine bug from section 7, caught by integration rather than unit tests.

## 11. Team and contributions

| Track | Member | Main work |
|---|---|---|
| 1. Core ledger, login, audit, demo page | Mohamed Talaat Sayed | JWT login, wallet with row locking, idempotency, audit, demo page, hard case #4 |
| 2. Catalog, fees, fraud, refunds | [name] | Fee strategies, fraud chain, biller catalog, default limits (finished with the lead's help near the deadline) |
| 3. Payment engine + adapters | Marwan Mohammed Hassan | State machine, payment execution, ElectroCo/AquaCo/TopUpNet adapters, hard cases #1, #2, #3, #6, ADR-0003 |
| 4. Events, reconciliation, DevOps, v2 | Mohamed Hesham (Shade), also reviewer | RabbitMQ events and notifications, reconciliation, mock billers, CI/CD, ElectroCo v2, NetCo, payment API wiring, hard cases #5, #7 |

## 12. What is still open

We'd rather be honest about these than hide them:

- **Refunds and admin tools.** Refund requests (FR-27), the admin endpoints for billers, fees and limits (FR-6, FR-16, FR-24) and the daily totals report (FR-28) are not built. The database tables for them exist.
- **Two fraud gaps.** Two payments sent at exactly the same moment can both pass the daily limit, because the counts are read before the wallet lock. The 10-minute velocity block is decided but not saved to the account.
- **Release tasks.** The load test, the hard coverage gate, a dedicated hard case #8 test file, and the API docs entries for the payment endpoints.

## Appendix

- Repository: `github.com/SeifElgendy-eg/paylink`, `final` tag on the submitted commit
- Requirements and stories: `docs/requirements.md`, `docs/user-stories.md`
- Diagrams: `docs/design/*.puml` (rendered by CI)
- Biller contracts: `docs/contracts/mock-billers.md`
- API: `/api-docs/openapi.json` on a running instance
- Demo video: [link]
