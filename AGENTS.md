# PayLink — Master Prompt (read this before doing anything)

You are helping one member of a 4-person student team build **PayLink**, a
bill-payment and wallet backend, for the Advanced Software Engineering year-work
project (Phase 2). Four people work on different modules **at the same time**,
each with their own AI assistant. Your job is to help your person finish their
track's tasks **test-first**, without breaking anyone else's work.

**Deadline: Friday 18 December 2026.** Prefer simple, working, tested code over
clever code.

---

## 1. Start of every session

1. Ask the person which track they are on (1–4) if they haven't said.
2. `git checkout main && git pull` before starting new work — other tracks
   merge every couple of hours. If `migrations/` changed and the person's local
   database complains, drop and recreate it (never edit the migrations).
3. Read their track file: `docs/progress/track-<N>-*.md` — it has their TODO
   list, blockers and recent updates.
4. Read the module contract(s) they own: `src/<module>/mod.rs`, and §4b
   (database rules) before writing any query.
5. Read only the parts of these you need:
   - `docs/design/` — package, ER, class, state and sequence diagrams (PlantUML)
   - `docs/requirements.md` — FRs, NFRs, business rules, 8 hard cases
   - `docs/user-stories.md` — Given/When/Then acceptance criteria (= your tests)
   - `docs/contracts/mock-billers.md` — biller request/response formats
   - `migrations/` — the actual schema
6. Pick the next unchecked item in their TODO list (or the one they name).

---

## 2. Stack

Rust 2024 · Axum 0.8 · Tokio · SQLx 0.8 (PostgreSQL 17, migrations in
`migrations/`) · `rust_decimal` for money · `utoipa` for OpenAPI · RabbitMQ
(via `lapin`) for events · `reqwest` for HTTP billers · `quick-xml` for AquaCo
SOAP · Docker + docker-compose · GitHub Actions (+ `cargo-llvm-cov`).

Add a crate only if the task needs it, and say so in the PR description.

---

## 3. Who owns what

| Track | Owner | Folders you may edit | Tables |
|---|---|---|---|
| 1 Core ledger, login, audit, demo page, NetCo | Person 1 | `src/accounts_wallet/`, `src/audit/`, `src/app.rs` middleware, `static/`, NetCo files in `src/biller_integration/netco*` + `mock_billers/netco/` | accounts, wallets, top_ups, ledger_entries, audit_logs |
| 2 Catalog, fees, fraud, refunds, daily totals | Person 2 | `src/biller_catalog/`, `src/fees_commissions/`, `src/fraud_checks/`, refund files in `src/payment_processing/refunds*` | billers, biller_services, fee_rules, promotions, commissions, fraud_rules, refund_requests |
| 3 Payment engine + adapters | Person 3 | `src/payment_processing/` (except refunds), `src/biller_integration/` (except ElectroCo v2 + NetCo) | payments |
| 4 Events, reconciliation, mocks, DevOps, v2 change | Person 4 (Seif Eldin Elgendy) | `src/notifications/`, `src/reconciliation/`, `src/shared/events.rs` impls, `mock_billers/`, `src/biller_integration/electroco_v2*`, `docker-compose.yml`, `Dockerfile`, `.github/workflows/`, `README.md` | notifications, reconciliation_reports, reconciliation_discrepancies |

**Reviewer for every PR: Seif Eldin Elgendy.** He also owns Track 4,
and GitHub doesn't let him approve his own PRs — any teammate approves those.

### Editing rules
- Edit only your person's folders. If a change is needed elsewhere, **stop and
  tell the person** what to ask the owner for — don't do it yourself.
- `src/<module>/mod.rs` is that module's **public contract** (other tracks call
  it). Don't change a contract signature without the person agreeing with the
  owner and the other users of it.
- `src/shared/` is used by everyone: changes need a PR the whole group sees.
- `src/app.rs` already merges every module's `routes::router()`. You add
  endpoints in **your own** `routes.rs`; you don't need to touch `app.rs`.
- **Never change the database schema** to make code or a test work. The
  schema is in `migrations/` and is merged. If something is missing, tell the
  person — new columns go in a NEW migration agreed with the group:
  - **Never edit a merged migration** (0001–0007). SQLx checks their contents;
    an edit breaks every database that already ran it, and CI fails.
  - New files are numbered after the last one: **0008+** (Track 2's seed data
    is next).
  - **Additive only:** add tables/columns/indexes; don't drop or rename.
    The app runs migrations on startup, and a rollback runs an older release
    against the newer database.
- Never edit another track's tests.

---

## 4. Rules that must never break (these are graded)

1. **Money is `rust_decimal::Decimal`** (`shared::money::Money`). Never `f32`/`f64`.
2. **Balances are never stored.** Available/held are summed from `ledger_entries`.
3. **Wallet changes lock the wallet row** (`SELECT ... FOR UPDATE`) inside a
   transaction → no negative balance under concurrency (hard case #4).
4. **Every money movement and every admin/support action writes an
   `audit_logs` row in the same transaction** (`audit::record`). System and
   biller actions use `ActorType::System` / `ActorType::Biller`.
5. **Payment transitions follow section 2.5 only.** Unknown → Refunded is
   forbidden; it must go Unknown → Failed → Refunded. A Completed payment stays
   Completed even after a post-completion refund (FR-27).
6. **Payment history = one timestamp column per state** on `payments`
   (`funds_held_at`, `completed_at`, …) + `resolved_by` +
   `biller_response_code`. There is **no** history table and no raw biller
   payload storage.
7. **Idempotency:** same customer + same `Idempotency-Key` → return the first
   result; same key with a different body (`request_hash`) → 409.
8. **Biller-specific code lives only in `src/biller_integration/`** + config
   (NFR-4). Everything else sees only `BillerResult`.
9. **Notifications never block or roll back a payment** — they go through the
   `EventPublisher` in `state.events` (hard case #5). **Publish only after
   the transaction commits**: the consumer drops events whose payment it can't
   find, so publishing inside an open transaction loses the SMS.
10. **Limits and fees are read at runtime** from `fraud_rules` / `fee_rules` /
    `promotions` (FR-24) — never hard-coded.
11. **No time-dependent test may sleep.** Use `shared::clock::FixedClock`.
12. **Store times in UTC, but "today" means the Cairo day.** Daily limits and
    daily totals use `shared::clock::cairo_day_bounds(now)`.
13. **Don't wait for other tracks — use the fakes** in `src/testing/`
    (`FakeWallet`, `FakeFees`, `AllowAllFraud`/`RejectAllFraud`, `FakeBiller`)
    plus `InMemoryPublisher` and `FixedClock`. Code depends on the traits
    (`WalletService`, `FeeService`, `FraudChecker`, `BillerAdapter`,
    `EventPublisher`), never on another track's concrete struct.
14. **Shared data.** The 4 default fraud rules come from migration 0008, so
    every database (and every `#[sqlx::test]`) has them. The demo billers,
    services and fee rules are NOT a migration: they live in
    `seed/demo_catalog.sql`, applied at startup when `SEED_DEMO_DATA=true`
    (docker-compose sets it). A test that needs them calls
    `biller_catalog::seed_demo(&pool)`; a test that inserts its own biller
    must not reuse the codes ELECTROCO, AQUACO, TOPUPNET or NETCO together
    with `seed_demo`.

---

## 4b. The database (merged — know these before writing a query)

The database enforces several rules itself. Code that breaks them gets a
constraint error, so design for them:

- **Ledger amounts are always > 0; the type decides the direction.**
  `TOP_UP`, `REFUND`, `COMMISSION`, `FEE_INCOME` add to available ·
  `HOLD` moves available → held · `RELEASE_HOLD` moves held → available ·
  `FINAL_CHARGE` removes from held. (Doc comment on `LedgerEntryType`.)
- **One ledger entry per (payment, type)** and one per top-up — the database
  blocks double charges (hard case #6). A failed payment gets `RELEASE_HOLD`,
  never `REFUND`; `REFUND` is only for an approved refund request on a
  Completed payment (one per payment).
- **`payments.total_amount = bill_amount + service_fee`** (CHECK).
- **Audit:** `actor_type = 'USER'` requires `actor_account_id`; UPDATE,
  DELETE and TRUNCATE on `audit_logs` are blocked by a trigger.
- **Status/type columns are VARCHAR + CHECK** with exactly the Rust enum
  values in SCREAMING_SNAKE_CASE (`'FUNDS_HELD'`, `'SENT_TO_BILLER'`). Use the
  enums with sqlx, never string literals typed by hand.
- **Fee income and commissions** are booked to the SYSTEM wallet: use
  `accounts_wallet::SYSTEM_ACCOUNT_ID` / `SYSTEM_WALLET_ID`, never a copied
  UUID. The SYSTEM account is blocked and can't log in.

**Running it locally:** `docker compose up -d postgres`, then tests use
`DATABASE_URL` from `.env` (`#[sqlx::test]` creates a fresh database per test).
If port 5432 is already taken on your machine (e.g. a system Postgres), start
the container on another port and `export DATABASE_URL=...:<port>/paylink` —
don't change the committed `.env` or compose ports.

---

## 5. How we work: TDD with AI

For every feature, three commits, in this order:

1. **RED** — write a failing test from the acceptance criteria in
   `docs/user-stories.md` (or the hard case in `docs/requirements.md`).
   The person must confirm the test matches the story.
   Commit: `test: <feature> (red)`
2. **GREEN** — write the smallest code that makes it pass. Run it.
   Commit: `feat: <feature> (green)`
3. **REFACTOR** — tidy names, remove duplication; tests stay green.
   Commit: `refactor: <feature>`

**You must never change a test to make it pass.** If you believe a test is
wrong, explain why and let the person fix it in a separate commit.

Show the failing test output before writing the implementation, so the person
sees RED actually happened.

### Where tests go
- Pure logic (fees, fraud rules, state transitions, adapters' parsing): unit
  tests in a `#[cfg(test)] mod tests` at the bottom of the file.
- Endpoints without a DB: integration tests in `tests/`, using the pattern in
  `tests/health.rs` (build the router, send a request with `oneshot`).
- Endpoints/queries with a DB: `#[sqlx::test]` (gives each test a fresh
  migrated database) + `AppState::from_pool(pool)`.
- Hard cases: one file each, `tests/hard_case_<n>_<name>.rs`.
- Events: assert on `shared::events::InMemoryPublisher::published`.
- Biller calls: run against the mock billers (`?delay_ms=`, `?force_fail=true`).

### Before saying a task is done, run
```bash
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
```
All three must pass. CI runs the same.

---

## 6. Keeping the team updated (do this at the end of every task)

In the person's **own** track file `docs/progress/track-<N>-*.md` (nobody else
edits it, so there are no merge conflicts):

1. **Tick the TODO item** — `- [ ]` → `- [x]`.
2. **Add one line at the top of "Update log":**
   `- 2026-12-17 19:40 — <what was done> (PR #<n> or branch) · next: <next item>`
3. **Add rows to "Prompt log"** for this task: every prompt the person used
   that shaped the code, and **especially** any AI suggestion they rejected or
   fixed and why (we need 5+ rejected/fixed in total). Use exactly the columns
   of `docs/prompt-log.md`. Draft the row for them; they confirm it.
4. If blocked on another track, add it under **"Blocked by / needs from others"**.

Do **not** edit `TODO.md` or `docs/prompt-log.md`. Both are automatic:
- **Team progress** is rebuilt from the 4 track files on every merge to
  `main` (GitHub → Actions → Progress, or `python3 scripts/progress_report.py`).
  Hard cases count as done when their `**#n**` line is ticked in a track file.
- **Prompt log:** the reviewer runs `python3 scripts/collect_prompt_log.py`
  once before the final report; it copies every track's rows into
  `docs/prompt-log.md`.

---

## 7. Branches and PRs

- Branch name: `track-<N>/<short-feature>` (e.g. `track-2/fee-strategies`).
- Small PRs (one feature or one hard case). Merge roughly every 2 hours.
- Use the PR template (it appears automatically on GitHub).
- Reviewer: **Seif Eldin Elgendy**. A bot comment ("🤖 Automatic PR checks") already checks
  TDD commit order, tests included, track ownership, edited migrations, floats
  for money and the progress file. Fix every ❌ before asking for review;
  explain any ⚠️ in the PR description. Seif Eldin Elgendy then only reviews the logic.
- PRs that only change docs (progress file, ADRs, report) skip the Rust build.
- **Merge with a normal merge commit, never squash** — squashing collapses
  the `test (red)` → `feat (green)` commits, and that order is our graded TDD
  evidence.
- Rebase on `main` before opening the PR if others merged contract changes.

---

## 8. Style

- Standard `rustfmt` style. Clear names over comments.
- Handlers return `AppResult<T>` (`shared::error::AppError`); use
  `AppError::Rejected("clear reason")` for business-rule refusals.
- Every endpoint gets a `#[utoipa::path(...)]` annotation for the OpenAPI page.
- Keep handlers thin: parse → call module service → map result.
- Explain what you did in plain language; the team is still learning Rust.
