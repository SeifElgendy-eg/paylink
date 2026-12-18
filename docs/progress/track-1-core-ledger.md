# Track 1 — Skeleton, Wallet, Login, Audit, Demo page, NetCo

**Owner:** Person 1 — _(name)_ · **Reviewer:** Seif Eldin Elgendy
**Folders:** `src/accounts_wallet/`, `src/audit/`, middleware in `src/app.rs`, `static/`, NetCo adapter + mock
**Tables:** accounts, wallets, top_ups, ledger_entries, audit_logs
**FRs:** FR-1..FR-5, FR-21, FR-25 · **Hard case:** #4

Only Person 1 edits this file.

---

## TODO

### Step 0 — first 1–2 hours (everyone depends on this)
- [x] Crates added (Axum, Tokio, SQLx, rust_decimal, utoipa, …)
- [x] Axum app skeleton + `/health` (`src/app.rs`, `src/main.rs`)
- [x] Shared kernel: `Money`, `AppError`, config, `Clock`/`FixedClock`, events stubs
- [x] Module folders + contract stubs (`WalletService`, `FeeService`, `FraudRuleChain`, `BillerAdapter`, `BillerResult`, `PaymentEvent`)
- [x] Test fakes in `src/testing/` (`FakeWallet`, `FakeFees`, `AllowAllFraud`, `FakeBiller`) + `cairo_day_bounds`
- [x] Database migrations pushed to `migrations/` (from whoever built the DB) + Postgres in docker-compose
- [x] Gap migration if the DB is missing new-ER columns (see `migrations/README.md`) — not needed: every (P2) column is in the Step 0 migrations
- [x] JWT + role middleware (extractor that gives handlers `account_id` + `role`)
- [x] Idempotency-Key middleware / extractor (with `request_hash`)
- [x] Test helpers: `app(pool)`, `register_customer`, `register_support`, `seed_top_up`, `login` in `tests/common/mod.rs`

### Accounts & login (tests first)
- [x] FR-1 register: creates account (BASIC) + EGP wallet 0.00/0.00; duplicate phone/email rejected — `POST /auth/register`
- [x] Login returns JWT; wrong password 401 — `POST /auth/login`
- [x] FR-2 verify upgrade, idempotent — `PATCH /accounts/{id}/verify`
- [x] FR-21 support block/unblock + audit — `PATCH /support/accounts/{id}/block`

### Wallet (tests first)
- [x] FR-5 balances summed from ledger (no stored balance)
- [x] FR-3 balance + history — `GET /wallets/me`
- [x] FR-4 top-up (card / agent cash), zero/negative rejected — `POST /wallets/top-up`
- [x] `WalletService` impl: `hold`, `release_hold`, `capture`, `credit`
- [x] Seed SYSTEM account + PayLink revenue wallet (seeded by migration 0007; verified in `tests/database_schema.rs`)

### Audit
- [x] `audit::record` writes inside caller's transaction (FR-25 / NFR-5)
- [x] Test: no update/delete path exists for audit_logs (`tests/database_schema.rs::audit_logs_are_append_only`)

### Hard case
- [x] **#4** two parallel payments, balance covers one → one held, other rejected, never negative (`tests/hard_case_4_concurrent_payments.rs`)

### Extras
- [x] Demo web page (`static/index.html`): login, balance, top up, pay a bill
- [x] NetCo (batch CSV) adapter + mock, test first
- [x] Help Track 3 with hard case tests #1 and #4

### Docs
- [x] ADR-1: architecture style (modular monolith) — copy `docs/adr/0000-template.md` → `0001-architecture-style.md`
- [x] 1-page quality analysis
- [x] Assemble final report (≤ 15 pages) — follow `docs/report/final-report-outline.md`

---

## Blocked by / needs from others
- Track 2 seed migration for billers/services is not merged yet, so tests use the local `shortcut:` fixture `tests/common::insert_biller_service` (switch to the seeded ElectroCo once it lands).
- `JWT_SECRET` is not in `.env`/`docker-compose.yml` (Track 4 owns compose); `AppState::new` logs a warning and falls back to the development secret until Track 4 adds it.
- Track 3's `POST /payments` is needed for end-to-end hard case #1/#4 over HTTP; currently hard case #4 exercises `DbWallet::hold` directly.
- Track 4 can un-ignore `support_resolves_a_discrepancy_once_and_it_is_audited` in `tests/reconciliation.rs` now that `audit::record` is merged.

## Update log (newest first)
- 2026-12-19 00:40 — ticked work already done: hard case tests #1/#4 exist, quality analysis is section 4 of docs/report/final-report.md, final report assembled · next: submission
- 2026-12-19 00:10 — NetCo batch CSV adapter (`netco`), NetCo mock on 9005, compose + demo seed (NetCo active), contract filled in; done by Seif Eldin Elgendy with Claude (branch `track-1/netco`) · next: quality analysis, final report
- 2026-12-18 — Spec-gap fixes (branch `track-1`): FR-3 history `status` (`payments.status`, `COMPLETED` for top-ups), `DbWallet` auto-audits every ledger movement in the caller's tx (incl. top-up amount/reference/method), exact per-payment hold validation in release/capture, `credit` guards (only REFUND/COMMISSION/FEE_INCOME, `payment_id` + REFUND `refund_request_id` required), stricter assertions + Unicode character-limit test; 18 new tests · next: finalize P1 review, then ADR-1/quality analysis/NetCo
- 2026-12-18 — Track 1 P1 implemented test-first (branch `track-1`): `audit::record`, JWT auth/role extractor, Idempotency-Key + `request_hash`, FR-1 register/login, FR-2 verify, FR-21 block/unblock, `DbWallet` locked ledger ops, FR-3/FR-4/FR-5 wallet endpoints, input length limits matching the schema, demo page, OpenAPI; 78 new tests incl. hard case #4 · next: finish per-test review walkthrough, then docs items (ADR-1, quality analysis) or NetCo
- 2026-12-17 22:25 — PR #3 review fixes 2 (by Seif Eldin Elgendy): no double charges (unique (payment_id, type), unique top_up_id in ledger), total = bill + fee, USER audit rows need an actor, indexes for audit lookup and notification retries; tests use `SYSTEM_*_ID` consts · next: JWT + role middleware
- 2026-12-17 22:10 — PR #3 review fixes (by Seif Eldin Elgendy): ledger/top-up amounts > 0 with sign rule by type, payment amounts >= 0, biller service min <= max, promotion end > start, unique fraud chain_order, `SYSTEM_ACCOUNT_ID`/`SYSTEM_WALLET_ID` consts, compose APP_PORT fix · next: JWT + role middleware
- 2026-12-17 22:06 — Step 0 database (by Seif Eldin Elgendy): full PostgreSQL 17 schema as 7 SQLx migrations, SYSTEM account + revenue wallet seed, Postgres in docker-compose + CI, `tests/database_schema.rs` (branch `step-0/database`) · next: JWT + role middleware
- 2026-12-17 — Added test fakes, Cairo-day helper, ADR/pattern/report/demo templates. · next: migrations + JWT middleware
- 2026-12-17 — Repo prepared: skeleton, shared kernel, module stubs, master prompt (`AGENTS.md`). · next: migrations + JWT middleware

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 2026-12-17 | Seif Eldin Elgendy | Step 0 database | Claude Code, Claude Opus 5.5 | Build the full PostgreSQL 17 schema from the ER diagram as SQLx migrations (UUID keys, NUMERIC money, CHECKs matching the Rust enums, no stored balance, one timestamp per payment state, append-only audit trigger, indexes), TDD the constraints with `#[sqlx::test]` | 7 migrations + 8 schema tests (red then green), Postgres in compose and CI | Accepted: matches ER diagram and migrations/README checklist; tests green on a fresh DB |
| 2026-12-17 | Seif Eldin Elgendy | Step 0 database | Claude Code, Claude Opus 5.5 | How should the SYSTEM account be marked when AccountRole has no SYSTEM value? | Suggested fixed UUID with role ADMIN, blocked, unusable password | Fixed: changed to role CUSTOMER so the system account can never carry admin rights, even if a login bug let someone in |
| 2026-12-17 | Seif Eldin Elgendy | Step 0 database | Claude Code, Claude Opus 5.5 | fraud_rules.rule_type values differ between ER diagram (BLOCKED/SINGLE_LIMIT) and class diagram (BLOCKED_ACCOUNT/SINGLE_PAYMENT_LIMIT) | AI stopped and asked instead of guessing | Accepted class-diagram names, since Track 2 will turn that enum into Rust |
| 2026-12-17 | Seif Eldin Elgendy | Step 0 database | Claude Code, Claude Opus 5.5 | Run Postgres on host port 5432 | Port taken by a local system Postgres; AI proposed host port 5433 for local runs only | Accepted: committed config stays at 5432; local runs export DATABASE_URL with 5433 |
| 2026-12-17 | Seif Eldin Elgendy | Step 0 database (review) | Claude Code, Claude Opus 5.5 | Review fixes for PR #3: positive ledger amounts with direction from type, non-negative payment amounts, min <= max, end > start, unique chain_order, SYSTEM id consts, compose APP_PORT | 6 new schema tests (red), then constraints in the unmerged migrations (green) | Fixed: first version allowed negative/zero ledger amounts and left the sign rule implicit; reviewer required one explicit rule |
| 2026-12-17 | Seif Eldin Elgendy | Step 0 database (review 2) | Claude Code, Claude Opus 5.5 | Review fixes for PR #3: block double charges in the ledger, total = bill + fee, USER audit rows need an actor, audit/notification indexes, tests use the Rust SYSTEM id consts | 4 new tests (red), migration constraints (green), test refactor + TRUNCATE check | Fixed: earlier schema let the same payment be charged twice and let a USER audit row have no actor; reviewer required DB-level guards |
| 2026-12-18 | Talaat | P1 tests (TDD red) | OpenCode, DeepSeek V4.1 Flash | Proceed for P1 tests | Wrote the Track 1 RED suite (audit, auth, idempotency, register/login, verify/block, wallet service/endpoints, hard case #4, demo page, OpenAPI) plus minimal `todo!()` skeletons so it compiles | **Fixed:** compile error (moved `pool`) in hard case #4, clippy explicit auto-deref in audit tests, and when DB tests ran: `insert_customer` fixture created no wallet and `top_up_duplicate_reference_is_conflict` shadowed its request body with the first response (422 instead of 409) |
| 2026-12-18 | Talaat | P1 implementation | OpenCode, DeepSeek V4.1 Flash | Can you implement P1 based on the tests? | Implemented argon2 passwords, HS256 JWT + `AuthUser`/role guard, `IdempotencyKey` + `request_hash`, `audit::record`, `DbWallet` with `SELECT ... FOR UPDATE` ledger ops, Track 1 routes, demo page at `/`, OpenAPI entries | **Fixed:** clippy `too_many_arguments` on `insert_entry`; added `jwt_secret` to `AppState` read from `JWT_SECRET` with a logged dev fallback so tests and local runs work without compose changes |
| 2026-12-18 | Talaat | P1 tests (review) | OpenCode, DeepSeek V4.1 Flash | For each test implemented in this session one by one explain the logic it tries to check and then ask my approval for it; Tests need to implement character limits for each field to prevent invalid memory access | Walked through tests one by one; added 12 length-limit tests and validation matching the schema: full_name 150, phone 20, email 150, password 128, identifier 150, top-up reference 100, Idempotency-Key 100, reason 1000 chars (`.chars().count()`, 400 before DB) | **Fixed:** first suite lacked field length checks — over-long values hit Postgres `VARCHAR` errors (500) or were accepted (201/200/401); now rejected with 400 BadRequest and no rows written |
| 2026-12-18 | Talaat | P1 tests (review) | OpenCode, DeepSeek V4.1 Flash | Is there a test that a login token doesn't work on a protected route? | Added `blocked_account_token_is_forbidden_on_protected_route` (RED: token issued before block got 200; GREEN: `AuthUser` extractor checks `accounts.is_blocked` and returns 403, works again after unblock) | **Fixed:** blocked accounts' already-issued JWTs were still accepted on protected routes because the extractor was stateless; now rejected with 403 while the pre-existing token tests with non-DB UUIDs keep passing |
| 2026-12-18 | Talaat | Merged PR review | OpenCode, DeepSeek V4.1 Flash | There was a pr merged to main. Review changes (They were done before your edits) | Reviewed PR #19 (AGENTS rule 9 + events doc: publish only after commit) and PR #20 (Track 3 State pattern + `PaymentTimeline`); no overlap/conflicts with Track 1 files; suggested a lifecycle-rank tiebreaker for `history()` | **Accepted:** transitions match §2.5 exactly (64-pair test coverage); flagged minor tie-ordering in `history()` for Track 3 owner |
| 2026-12-18 | Talaat | Tooling Q&A | OpenCode, DeepSeek V4.1 Flash | What is the use of the docker container here? / Should I start the docker container before I test? / Does the system use RSA-like encryption? | Explained compose services (only `postgres` needed for `cargo test`), how `#[sqlx::test]` creates and drops a temporary DB per test, and that crypto is symmetric/one-way only (Argon2, HS256 JWT, HMAC-SHA256, SHA-256) | **Accepted:** clarified test DB isolation and the no-RSA design; no code changes |
| 2026-12-18 | Talaat | Spec-gap review & fixes | OpenCode, DeepSeek V4.1 Flash | Review Track 1 TODO and specs against code/tests; execute the agreed spec-gap plan (FR-3 status, FR-25 audits, per-payment hold equality, credit guards, test tightening) | Added `status` to `/wallets/me`, auto audit rows in `DbWallet` for every ledger movement in the same tx, exact per-payment hold checks in release/capture, credit validation, tighter test assertions and a Unicode char-limit test | **Fixed:** FR-3 history missed `status`; wallet-service ledger movements wrote no audit row; release/capture could consume another payment's held funds; `credit` accepted non-credit types and missing `payment_id`/`refund_request_id`; loose 400-or-422 test assertions allowed either status |
