# Track 1 — Skeleton, Wallet, Login, Audit, Demo page, NetCo

**Owner:** Person 1 — _(name)_ · **Reviewer:** Shade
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
- [ ] JWT + role middleware (extractor that gives handlers `account_id` + `role`)
- [ ] Idempotency-Key middleware / extractor (with `request_hash`)
- [ ] Test helpers: `test_app(pool)`, `create_account(role, level)`, `top_up(account, amount)`, `login_token(account)`

### Accounts & login (tests first)
- [ ] FR-1 register: creates account (BASIC) + EGP wallet 0.00/0.00; duplicate phone/email rejected — `POST /auth/register`
- [ ] Login returns JWT; wrong password 401 — `POST /auth/login`
- [ ] FR-2 verify upgrade, idempotent — `PATCH /accounts/{id}/verify`
- [ ] FR-21 support block/unblock + audit — `PATCH /support/accounts/{id}/block`

### Wallet (tests first)
- [ ] FR-5 balances summed from ledger (no stored balance)
- [ ] FR-3 balance + history — `GET /wallets/me`
- [ ] FR-4 top-up (card / agent cash), zero/negative rejected — `POST /wallets/top-up`
- [ ] `WalletService` impl: `hold`, `release_hold`, `capture`, `credit`
- [ ] Seed SYSTEM account + PayLink revenue wallet

### Audit
- [ ] `audit::record` writes inside caller's transaction (FR-25 / NFR-5)
- [ ] Test: no update/delete path exists for audit_logs

### Hard case
- [ ] **#4** two parallel payments, balance covers one → one held, other rejected, never negative (`tests/hard_case_4_concurrent_payments.rs`)

### Extras
- [ ] Demo web page (`static/index.html`): login, balance, top up, pay a bill
- [ ] NetCo (batch CSV) adapter + mock, test first
- [ ] Help Track 3 with hard case tests #1 and #4

### Docs
- [ ] ADR-1: architecture style (modular monolith) — copy `docs/adr/0000-template.md` → `0001-architecture-style.md`
- [ ] 1-page quality analysis
- [ ] Assemble final report (≤ 15 pages) — follow `docs/report/final-report-outline.md`

---

## Blocked by / needs from others
- _(none yet)_

## Update log (newest first)
- 2026-12-17 22:25 — PR #3 review fixes 2 (by Shade): no double charges (unique (payment_id, type), unique top_up_id in ledger), total = bill + fee, USER audit rows need an actor, indexes for audit lookup and notification retries; tests use `SYSTEM_*_ID` consts · next: JWT + role middleware
- 2026-12-17 22:10 — PR #3 review fixes (by Shade): ledger/top-up amounts > 0 with sign rule by type, payment amounts >= 0, biller service min <= max, promotion end > start, unique fraud chain_order, `SYSTEM_ACCOUNT_ID`/`SYSTEM_WALLET_ID` consts, compose APP_PORT fix · next: JWT + role middleware
- 2026-12-17 22:06 — Step 0 database (by Shade): full PostgreSQL 17 schema as 7 SQLx migrations, SYSTEM account + revenue wallet seed, Postgres in docker-compose + CI, `tests/database_schema.rs` (branch `step-0/database`) · next: JWT + role middleware
- 2026-12-17 — Added test fakes, Cairo-day helper, ADR/pattern/report/demo templates. · next: migrations + JWT middleware
- 2026-12-17 — Repo prepared: skeleton, shared kernel, module stubs, master prompt (`AGENTS.md`). · next: migrations + JWT middleware

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 2026-12-17 | Shade | Step 0 database | Claude Code, Claude Opus 5.5 | Build the full PostgreSQL 17 schema from the ER diagram as SQLx migrations (UUID keys, NUMERIC money, CHECKs matching the Rust enums, no stored balance, one timestamp per payment state, append-only audit trigger, indexes), TDD the constraints with `#[sqlx::test]` | 7 migrations + 8 schema tests (red then green), Postgres in compose and CI | Accepted: matches ER diagram and migrations/README checklist; tests green on a fresh DB |
| 2026-12-17 | Shade | Step 0 database | Claude Code, Claude Opus 5.5 | How should the SYSTEM account be marked when AccountRole has no SYSTEM value? | Suggested fixed UUID with role ADMIN, blocked, unusable password | Fixed: changed to role CUSTOMER so the system account can never carry admin rights, even if a login bug let someone in |
| 2026-12-17 | Shade | Step 0 database | Claude Code, Claude Opus 5.5 | fraud_rules.rule_type values differ between ER diagram (BLOCKED/SINGLE_LIMIT) and class diagram (BLOCKED_ACCOUNT/SINGLE_PAYMENT_LIMIT) | AI stopped and asked instead of guessing | Accepted class-diagram names, since Track 2 will turn that enum into Rust |
| 2026-12-17 | Shade | Step 0 database | Claude Code, Claude Opus 5.5 | Run Postgres on host port 5432 | Port taken by a local system Postgres; AI proposed host port 5433 for local runs only | Accepted: committed config stays at 5432; local runs export DATABASE_URL with 5433 |
| 2026-12-17 | Shade | Step 0 database (review) | Claude Code, Claude Opus 5.5 | Review fixes for PR #3: positive ledger amounts with direction from type, non-negative payment amounts, min <= max, end > start, unique chain_order, SYSTEM id consts, compose APP_PORT | 6 new schema tests (red), then constraints in the unmerged migrations (green) | Fixed: first version allowed negative/zero ledger amounts and left the sign rule implicit; reviewer required one explicit rule |
| 2026-12-17 | Shade | Step 0 database (review 2) | Claude Code, Claude Opus 5.5 | Review fixes for PR #3: block double charges in the ledger, total = bill + fee, USER audit rows need an actor, audit/notification indexes, tests use the Rust SYSTEM id consts | 4 new tests (red), migration constraints (green), test refactor + TRUNCATE check | Fixed: earlier schema let the same payment be charged twice and let a USER audit row have no actor; reviewer required DB-level guards |
