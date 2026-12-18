# Track 2 — Catalog, Fees, Fraud, Refunds, Daily totals

**Owner:** Person 2 — _(name)_ · **Reviewer:** Shade
**Folders:** `src/biller_catalog/`, `src/fees_commissions/`, `src/fraud_checks/`, `src/payment_processing/refunds*`
**Tables:** billers, biller_services, fee_rules, promotions, commissions, fraud_rules, refund_requests
**FRs:** FR-6, FR-7, FR-16, FR-17, FR-18, FR-19, FR-24, FR-27, FR-28
**Patterns:** Strategy (`FeeCalculator`), Chain of Responsibility (`FraudRuleChain`)

Only Person 2 edits this file.

---

## TODO

### First — shared test data everyone's tests use
- [x] Seed migration: ElectroCo (electricity, `electroco_v1`), AquaCo (water, `aquaco`), TopUpNet (mobile, `topupnet`), NetCo (internet, `netco`) + their services and required fields, fee rules (section 5), the 4 fraud rules with default limits. Push early — Tracks 1, 3, 4 depend on it.

### Start now — pure unit tests, no DB needed
- [x] Fixed fee 2.50 (electricity, water)
- [x] Percentage 1.5%, min 1.00 (mobile top-up) — test 50 EGP → 1.00, 1,000 EGP → 15.00
- [x] Tiered 2.00 up to 200 / 4.00 above (internet) — test exactly 200.00 and 200.01
- [x] Promotion 0.00 inside start/end, normal fee outside (use `FixedClock`)
- [x] Rule: blocked account (incl. `blocked_until` in the future)
- [x] Rule: velocity >5 in 60 s → reject + block 10 min
- [x] Rule: single payment 5.00 .. 10,000.00 — test 4.99, 5.00, 10,000.00, 10,000.01
- [x] Rule: daily 5,000 basic / 30,000 verified — test exactly at the limit
- [x] `FraudRuleChain::run` stops at first rejection, runs in `chain_order` (it already implements `FraudChecker`)
- [x] Agent commission = 40% of fee (FR-17)

### Database + endpoints (tests first)
- [x] `find_service` + `FeeService::quote` reading current rules from DB
- [x] Fraud chain loaded from `fraud_rules` rows
- [x] FR-7 `GET /billers` (services + required fields)
- [ ] FR-6 `POST /admin/billers`, `PATCH /admin/billers/{id}` (+ audit)
- [ ] FR-6 `POST /admin/services`, `PATCH /admin/services/{id}` (+ audit)
- [ ] FR-24 `PUT /admin/fee-rules/{id}` — test: next inquiry uses new fee, no restart
- [ ] FR-16 `POST /admin/promotions`
- [ ] FR-24 `PUT /admin/fraud-rules` — test: new limit applies immediately
- [ ] FR-28 `GET /admin/reports/daily-totals` (payments, fees, commissions, failures per biller)

### Refunds — FR-27
- [ ] `POST /payments/{id}/refund-requests` — only Completed payments; one per payment
- [ ] `PATCH /support/refund-requests/{id}` approve → compensating ledger credit + audit + notification; payment stays Completed
- [ ] Reject → no ledger entry, audit + notification with reason

### Docs
- [ ] Pattern notes: Strategy — use `docs/report/pattern-note-template.md`
- [ ] Pattern notes: Chain of Responsibility

---

## Blocked by / needs from others
- Endpoints need Track 1's JWT middleware + test helpers (pure-logic tests don't).
- Refund approval needs `WalletService::credit` (Track 1) and `EventPublisher` (Track 4) — test with `FakeWallet` + `InMemoryPublisher` until they merge.

## Update log (newest first)
- 2026-12-18 23:42 — added supplied CP-2 RED tests and a zero-commission ledger-entry guard (branch `track-2/fee-strategies`) · next: FR-6 admin biller/service endpoints
- 2026-12-18 23:31 — added fee-strategy constructors and focused unit tests; DB-backed promotion timing and commission calculation were already implemented (branch `track-2/fee-strategies`) · next: FR-6 admin biller/service endpoints
- 2026-12-18 19:55 — fee strategies, fraud chain (from `fraud_rules`), `find_service`, `GET /billers`, migration 0008 (default fraud rules) + demo catalog seed (`SEED_DEMO_DATA`); done by Shade with Claude while Person 2 is away (branch `track-2/fees-fraud-catalog`) · next: admin endpoints, refunds, daily totals

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 2026-12-18 | Person 2 | Implementation | Copilot SDK in VS Code | "Implement the supplied CP-2 fee strategy and agent commission RED tests; skip zero-value commission ledger entries." | Added the supplied unit tests and `should_record_commission_ledger_entry`; existing fee strategies and rounded 40% commission calculation already met the assertions. | **Accepted:** added only the missing positive-amount ledger guard; zero commission must not violate the ledger amount constraint. |
| 2026-12-18 | Person 2 | Implementation | Copilot SDK in VS Code | "Implement fee strategies test-first using the supplied CP-2 unit tests, then refactor." | Added focused tests and constructor APIs; stored-rule construction now uses those APIs. `DbFeeService` already applies promotions using its injected clock and rounds agent commission. The supplied promotion and commission assertions calculate locally rather than exercising those production paths. | **Fixed:** preserved the supplied assertions; added the missing `new` constructors exposed by RED and noted which requested behaviors were already implemented. |
| 2026-12-18 | Shade | Design | Claude Code (Opus 5.5) | "Seed the shared billers as Track 2's migration (AGENTS rule 14)" | Claude found many tests already insert a biller with code ELECTROCO, so a catalog migration would break them; proposed: fraud rules in migration 0008, billers/services/fees in `seed/demo_catalog.sql` applied at startup with `SEED_DEMO_DATA=true` | Fixed — rule 14 changed to match; tests call `seed_demo` when they need the catalog |
| 2026-12-18 | Shade | Test | Claude Code (Opus 5.5) | "Write the red tests for fees and fraud from section 5 and FR-16..19" | Boundary tests (200.00 vs 200.01, 4.99/10000.01, exactly at the daily limit, 6th payment in window) + DB tests for promotions and live rule edits (FR-24) | Accepted |
| 2026-12-18 | Shade | Implement | Claude Code (Opus 5.5) | "Make them green" | A stored rule missing a value now returns an error instead of silently charging 0.00 | Accepted — a missing value must not become a free payment |
