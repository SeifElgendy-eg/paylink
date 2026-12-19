# PayLink: Phase 2 Final Report

Advanced Software Engineering, year-work project. Team of four. Submitted 18 December 2026.
Repository: github.com/SeifElgendy-eg/paylink. Built with Rust (Axum), PostgreSQL 17, RabbitMQ, Docker and GitHub Actions.

---

## 1. Summary and what changed since Phase 1

Phase 1 was mostly paper: requirements, user stories and a first design. This phase we actually built the thing. PayLink is now a working backend. A customer, or an agent at a shop counter, can top up a wallet, look up a bill and pay it to one of five billers, and no two of those billers talk the same way. When you pay, we hold the money first, call the biller, and only then take the money or give it back. The customer gets an SMS and a push notification, support staff can check a biller's settlement file against our records, and every movement of money ends up in an audit log.

A few things ended up different from the Phase 1 design. We dropped the payment history table and put one timestamp per state directly on the payment instead (more on that in section 5). Notifications now go through RabbitMQ rather than a direct call, because we didn't want a slow SMS provider to be able to hold up a payment. Fees and fraud limits moved out of the code and into database tables, so when an admin changes a limit it applies to the next payment without a restart. And we ended up supporting two billers we hadn't planned for at the start: ElectroCo's new v2 API (the change request) and NetCo, which only accepts CSV batches.

## 2. Architecture

We went with a modular monolith: a single Rust program and a single database, split into eight modules. Each module has its own folder, owns its own tables, and exposes a small public interface in its `mod.rs`. Other modules are only allowed to use that interface. The package diagram is in `docs/design/package_diagram.puml`.

| Module | Tables it owns | How others use it |
|---|---|---|
| Accounts and Wallet | accounts, wallets, top_ups, ledger_entries | `WalletService` (hold, capture, release, credit) |
| Audit | audit_logs | `audit::record`, inside the caller's transaction |
| Biller Catalog | billers, biller_services | `find_service` and `GET /billers` |
| Fees and Commissions | fee_rules, promotions, commissions | `FeeService` |
| Fraud Checks | fraud_rules | `FraudChecker` |
| Payment Processing | payments | the payment endpoints and the state machine |
| Biller Integration | none | `BillerAdapter` and `BillerFactory` |
| Notifications, Reconciliation | notifications, reconciliation tables | events, and a settlement-file endpoint |

Here is what happens when someone pays a bill. First we check the `Idempotency-Key` header, so if the phone sends the same request twice the customer gets the first answer back instead of paying twice. Then we work out the fee from whatever fee rule is in the database right now (or zero if a promotion is running). After that, in one database transaction, we run the fraud checks, put a hold on the money and save the payment as "sent to biller". The call to the biller happens outside any transaction and gives up after 10 seconds. A second transaction then either takes the money (and books our fee and the agent's commission) or releases the hold. If the biller never answered, the payment goes to "unknown", the money stays held, and we ask the biller again after 1, 5 and 15 minutes. Only after everything is committed do we publish an event, which the notifications worker picks up to send the SMS.

## 3. Architecture decisions

We wrote three ADRs, all in `docs/adr/`.

The first one (ADR-0001) is the modular monolith itself. We did think about microservices, but then a single payment would have to coordinate wallet, fees and payments across separate services and databases, and none of us wanted to debug that with four people and a fixed deadline. Keeping one database means a payment's money movement fits in one transaction. The downside is that everything scales together, and the module boundaries are only as strong as our code reviews.

ADR-0002 is about how the parts talk to each other, and we ended up using three styles on purpose. Billers are plain HTTP calls with a timeout, because we need their answer to finish the payment (TopUpNet is the exception and calls us back later). Notifications are events over RabbitMQ, published after the commit. Reconciliation is a batch job: you give it a settlement file and it gives you a report.

ADR-0003 is about data ownership. There's one database, but every table has exactly one module that writes to it. When a module needs to change someone else's data it calls their interface and passes its open transaction along, so the whole thing still commits or fails together.

## 4. Quality analysis

| Requirement | What we did | Where to see it |
|---|---|---|
| NFR-1, correctness (no negative balance, no double charge) | The wallet row is locked on every change. Balances are never stored, only added up from the ledger. The database refuses a second ledger entry of the same kind for one payment. Repeated idempotency keys return the first result, and a changed body gets a 409. | hard cases 1, 4 and 6; `tests/payment_api.rs` |
| NFR-2, performance (100 payments a second for a minute) | Async I/O, a connection pool, no lock held while waiting for a biller, and notifications kept off the request path. | not measured yet, see section 9 |
| NFR-3, resilience | 10-second biller timeout, held money and re-queries; SMS failures retried three times and then marked undelivered without touching the payment. | hard cases 2 and 5 |
| NFR-4, modifiability | Everything biller-specific lives in `src/biller_integration/`, and the adapter is picked from the database. | ElectroCo v2 (PR #12), NetCo (PR #31) |
| NFR-5, auditability | Every money movement and every support or admin action writes an audit row in the same transaction. A trigger stops anyone updating or deleting audit rows. | `tests/database_schema.rs`, `tests/reconciliation.rs` |
| NFR-6, testability | Modules depend on interfaces, so tests use fakes and a fixed clock and never sleep. CI measures coverage on every run. | `build-lint-test` job in CI |

## 5. Data model

The ER diagram is `docs/design/entity_relationship_diagram.puml`, and the real schema is in `migrations/`. We let the database enforce as much as it could. Ledger amounts are always positive and the entry type says which way the money moves, so a sign mistake can't quietly reverse a payment. The total on a payment has to equal bill plus fee, or the insert fails. Status columns only accept the exact values our Rust enums use. We also never edit a migration once it's merged, only add new ones, so an older version of the app can still run on a newer database if we have to roll back.

The "gap 4" question from Phase 1 was how to keep a payment's history. We decided against a separate history table. A payment only moves forward and visits each state at most once, so a history table would hold exactly the same information as one timestamp per state, just with an extra table to join and an extra insert on every change. With columns like `funds_held_at` and `completed_at` you can answer "when did this happen" from one row, and `resolved_by` tells you whether an unknown payment was settled by a re-query, a callback or reconciliation.

## 6. Design patterns

There's a longer write-up with code in `docs/report/design-patterns.md`, and a note per pattern in `docs/report/` and `docs/patterns/`. The short version:

| Pattern | Where | Why |
|---|---|---|
| Strategy | `src/fees_commissions/` | Four kinds of fee (fixed, percentage with a minimum, tiered, promotion) chosen from the stored rule at runtime. |
| Chain of Responsibility | `src/fraud_checks/` | Four fraud checks in an order the admin controls; the first one that fails stops the payment and says why. |
| State | `src/payment_processing/state.rs` | Eight payment states with strict rules about which can follow which. |
| Adapter | `src/biller_integration/` | JSON, SOAP, callbacks, signed requests and CSV batches all turned into one result type. |
| Factory | `BillerFactory::for_key` | Picks the adapter from the database, so moving ElectroCo to v2 is a data change. |
| Observer | `EventPublisher` and its subscribers | Payments publish events and notifications listen, so a payment never waits for an SMS. |

One thing we should be upfront about: the State pattern's transition rules are fully tested, but the payment code currently sets statuses directly instead of asking the state object first. It's on our list to wire in.

## 7. Testing and TDD

Every feature went in as at least two commits, a failing test first (`test: ... (red)`) and then the code that makes it pass (`feat: ... (green)`), sometimes followed by a refactor. We merged with normal merge commits, never squash, so you can still see that order in the history. Some examples from `main`:

| Feature | Red commit | Green commit |
|---|---|---|
| ElectroCo v1 adapter and timeout | dca0bc7 | 2805456 |
| AquaCo SOAP adapter | 52d4170 | 2e17a10 |
| Payment execution, idempotency, refusal, timeout | f136a07 | 88395a4 |
| Fees, fraud chain and catalog | f6d2de8 | 52092d6 |
| Payment API end to end | ab89f54 | 7953cae |
| Audited reconciliation runs | 54274d5 | a7833f6 |

The database tests run against a real PostgreSQL in CI, with a fresh database for each test. We also set up a bot that comments on every pull request and checks the red/green order, whether someone edited another track's files, whether a merged migration was changed, and whether anyone used floats for money.

| # | Hard case | Test file | Result |
|---|---|---|---|
| 1 | Same request sent twice | `hard_case_1_duplicate_request.rs` | one payment, same answer both times |
| 2 | ElectroCo takes 12 seconds | `hard_case_2_biller_timeout.rs` | payment unknown, money held, re-query planned |
| 3 | AquaCo refuses | `hard_case_3_biller_refusal.rs` | payment failed, hold released, SMS with the reason |
| 4 | Two payments at once, money for only one | `hard_case_4_concurrent_payments.rs` | one goes through, one is rejected, balance never negative |
| 5 | SMS provider is down | `hard_case_5_notification_outage.rs` | payment completes, three retries, then undelivered |
| 6 | TopUpNet sends "success" twice | `hard_case_6_duplicate_callback.rs` | completed once, second callback ignored |
| 7 | Settlement file disagrees with us | `hard_case_7_reconciliation_mismatch.rs` | discrepancy flagged |
| 8 | Adding a new biller | NetCo, PR #31 | only the biller module, its mock and config changed |

The best lesson from testing came near the end. The payment engine's unit tests used a fake wallet and they all passed. The moment we plugged in the real wallet behind `POST /payments`, every single payment failed. The code was writing the money hold before the payment row existed, and the real database's foreign key rejected it. The fake wallet obviously didn't care. Our end-to-end test caught it, and the fix was moving two lines inside the same transaction. We wouldn't have found it with unit tests alone.

CI measures coverage with `cargo-llvm-cov` on every run. On `main` (run 50390007651) domain code is at 90.36% line coverage, 87.83% of regions and 86.15% of functions, against a target of 70%. That number leaves out the parts that are only wiring (`main.rs`, `app.rs`, the `routes.rs` files, config and test helpers). We're now turning on the hard gate, so a pull request that drops below 70% fails instead of just getting a warning.

## 8. Change request: ElectroCo API v2

Halfway through, ElectroCo "released" v2 of its API: fields were renamed, amounts switched from pounds to piasters, and every request now has to carry an HMAC signature. We wrote the v2 tests first (`c8cba61`, red), then the adapter (`ffe2738`, green). Moving a biller from v1 to v2 is just changing its `adapter_key` in the database.

Pull request #12 (merge commit `ae89f66`) changed exactly these files, from `git diff --stat ae89f66^1 ae89f66`:

| File | What changed |
|---|---|
| `src/biller_integration/electroco_v2.rs` | new file: field mapping, pounds to piasters, HMAC signing, 10-second timeout, and its tests (378 lines) |
| `src/biller_integration/mod.rs` | one line, `pub mod electroco_v2;` |
| `Cargo.toml` | `reqwest` without default features, plus `hmac`, `sha2` and `hex` for the signature |
| `Cargo.lock` | the lock entries for those crates |
| `docs/progress/track-4-events-devops.md` | our progress notes, not code |

No file in payments, wallet, fees, fraud, catalog, notifications, reconciliation or `shared` changed, and no migration changed. The v2 arm in `BillerFactory::for_key` came a little later in Track 3's factory commit (`ef4cf2a`), which also only touched `src/biller_integration/mod.rs`. The v2 endpoints of the ElectroCo mock were already in `mock_billers/electroco/` from the earlier mock billers PR. That is what NFR-4 asks for. NetCo later went the same way for a completely new biller: one adapter file, one factory line, its mock and a seed row.

## 9. DevOps and deployment

Every pull request runs formatting, clippy with warnings as errors, and the full test suite against Postgres, plus coverage. A second job builds every Docker image and starts the whole stack (app, Postgres, RabbitMQ, the mock billers and the SMS mock) to check that `/health` answers. Pull requests that only change docs skip the build. When something merges to `main`, the CD workflow builds the images, deploys them locally and runs a health check. If it passes, the image becomes the new `stable`; if it fails, it rolls back to the previous one. There's a manual switch to fake a bad release so we can show the rollback in the demo. We used it once for the record ([run 50405560178](https://github.com/SeifElgendy-eg/paylink/actions/runs/50405560178), `docs/report/rollback.md`): the broken release failed its health check after 60 seconds, wasn't promoted, and the old `stable` image was back and healthy about 2 seconds later. Running everything locally takes two commands: clone the repository, then run `docker compose up --build` (the `.env` file with local defaults is already in the repository).

We ran the load test on one laptop (details in `docs/report/load-test.md`). We sent 6,000 ElectroCo payments at a steady 100 a second for 60 seconds, spread over 1,300 customers so the fraud limits didn't get in the way. All 6,000 came back Completed, with a median of 13 ms and 99% under 17 ms. The app didn't restart, there were no pool errors in the logs, and afterwards no wallet had a negative balance, no payment was charged twice and no finished payment still had money held. The mocks answer instantly and everything ran on the same machine, so a slow real biller would be a harder test.

For hosting we compared our local setup with two cloud options (full numbers and sources in `docs/report/deployment-comparison.md`):

| | Local (now) | AWS (Fargate, RDS, Amazon MQ) | Render with CloudAMQP |
|---|---|---|---|
| Monthly cost | $0 | about $240, or $50 to $80 with CloudAMQP | about $45 to $95 |
| Scaling | none | the most options | simple, fewer knobs |
| Biggest risk | nobody outside can reach it | surprise bills and lots of config | two vendors, less control |

If we had to put PayLink online tomorrow we'd go with Render and CloudAMQP, since it's cheap and quick to set up. AWS makes sense later, if traffic or compliance ever justifies the cost and setup work.

## 10. How we used AI

Each of us worked with an AI assistant (Claude, Gemini, or DeepSeek through OpenCode). To stop four assistants from pulling in four directions, we wrote one shared master prompt, `AGENTS.md`, listing the rules that can't be broken: money is always a decimal type, balances are never stored, wallet changes lock the row, everything gets audited, and so on. Every prompt that shaped the code is logged in our track files and collected in `docs/prompt-log.md`.

The log has 66 entries in total, 15 from Phase 1 and 51 from Phase 2. In 41 of them we fixed or rejected what the AI first gave us (34 of those are from Phase 2, well over the 5 the brief asks for), and 9 contain an outright rejection. Split by tool:

| Tool and model | Entries | Fixed or rejected |
|---|---|---|
| Claude Opus 5.5 (Claude and Claude Code) | 40 | 28 |
| Gemini | 19 | 8 |
| DeepSeek V4.1 Flash through OpenCode | 7 | 5 |
| Total | 66 | 41 |

The share of fixes is higher for Claude, probably because most of the review and bug-fix prompts went through it, and a review prompt exists to find problems. It doesn't mean the other tools were better. A lot of the "accepted" Gemini rows are diagrams and requirements from Phase 1, where we checked the output against the brief and it was right first time.

The AI was most useful for writing edge-case tests quickly (200.00 against 200.01, 4.99 against 5.00), for boilerplate in the adapters and mock billers, and for reviewing pull requests against the master prompt. It was also wrong often enough that we learned to check everything. A few examples of suggestions we rejected or fixed:

1. It turned a fee rule with a missing value into a fee of zero. We made that an error instead, because a typo in the admin panel shouldn't give people free payments.
2. It read "more than 5 payments in 60 seconds" as blocking the fifth payment. We added a test that pins it to the sixth.
3. It wanted the demo billers as a database migration, which would have broken tests that create their own billers. We moved them to a startup seed.
4. It wanted to change the signature of `reconciliation::run`, which would have meant editing another test. We added a separate `run_by` function instead.
5. An early design published payment events inside the open transaction. The notification worker drops events for payments it can't find yet, so the SMS would have been lost. We made "publish after commit" a written rule.
6. The hold-before-insert bug from section 7 came from generated code that only ever ran against a fake.

## 11. Team and roles

The brief asks for the lead roles to rotate between phases. This is who led what:

| Role | Phase 1 | Phase 2 |
|---|---|---|
| Requirements and product lead | Mohamed Talaat Sayed (with Tameer Saeed as co-lead) | [confirm] |
| Architecture lead | Marwan Mohammed Hassan | [confirm] |
| Quality and DevOps lead | Seif Eldin Elgendy [confirm] | Seif Eldin Elgendy (CI/CD, the PR check bot, and reviewer on every pull request) |

And this is how the Phase 2 work was split by track:

| Track | Member | Main work |
|---|---|---|
| 1. Ledger, login, audit, demo page | Mohamed Talaat Sayed | login with JWT, wallet with row locking, idempotency, audit log, demo page, hard case 4 |
| 2. Catalog, fees, fraud, refunds | Tameer Saeed | fee strategies, fraud chain, biller catalog, default limits, admin endpoints for billers, fees and limits, promotions, daily totals, refunds |
| 3. Payment engine and adapters | Marwan Mohammed Hassan | state machine, payment execution, ElectroCo, AquaCo and TopUpNet adapters, hard cases 1, 2, 3 and 6, ADR-0003 |
| 4. Events, reconciliation, DevOps | Seif Eldin Elgendy, also reviewer | RabbitMQ and notifications, reconciliation, mock billers, CI/CD, ElectroCo v2, NetCo, payment API wiring, hard cases 5 and 7 |

## Appendix

Repository: github.com/SeifElgendy-eg/paylink (the `final` tag marks the submitted commit). Requirements and stories: `docs/requirements.md`, `docs/user-stories.md`. Diagrams: `docs/design/`. Biller formats: `docs/contracts/mock-billers.md`. API description: `/api-docs/openapi.json` on a running instance. Demo video: [link].
