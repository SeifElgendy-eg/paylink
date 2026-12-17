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
- [ ] Database migrations pushed to `migrations/` (from whoever built the DB) + Postgres in docker-compose
- [ ] Gap migration if the DB is missing new-ER columns (see `migrations/README.md`)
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
- 2026-12-17 — Added test fakes, Cairo-day helper, ADR/pattern/report/demo templates. · next: migrations + JWT middleware
- 2026-12-17 — Repo prepared: skeleton, shared kernel, module stubs, master prompt (`AGENTS.md`). · next: migrations + JWT middleware

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
