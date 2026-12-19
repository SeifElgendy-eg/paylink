# Track 2 — Catalog, Fees, Fraud, Refunds, Daily totals

**Owner:** Person 2 — Tameer Saeed · **Reviewer:** Seif Eldin Elgendy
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
- [x] FR-6 `POST /admin/billers`, `PATCH /admin/billers/{id}` (+ audit)
- [x] FR-6 `POST /admin/services`, `PATCH /admin/services/{id}` (+ audit)
- [x] FR-24 `PUT /admin/fee-rules/{id}` — test: next inquiry uses new fee, no restart
- [x] FR-16 `POST /admin/promotions`
- [x] FR-24 `PUT /admin/fraud-rules` — test: new limit applies immediately
- [x] FR-28 `GET /admin/reports/daily-totals` (payments, fees, commissions, failures per biller)

### Refunds — FR-27
- [x] `POST /payments/{reference}/refund-requests` — only Completed payments; one per payment
- [x] `PATCH /support/refund-requests/{id}` approve → compensating ledger credit + audit + notification; payment stays Completed
- [ ] Reject → no ledger entry, audit + notification with reason — done except the notification (needs Track 4, see Blocked by)

### Docs
- [x] Pattern notes: Strategy — use `docs/report/pattern-note-template.md`
- [x] Pattern notes: Chain of Responsibility

---

## Blocked by / needs from others
- Refund rejection SMS (Track 4): `PaymentEvent` only carries a payment status, and a rejected refund leaves the payment COMPLETED, so there is no event that can carry the rejection reason. Needs a refund-decision event or a `message_for` case for it.
- Endpoints need Track 1's JWT middleware + test helpers (pure-logic tests don't).
- Refund approval needs `WalletService::credit` (Track 1) and `EventPublisher` (Track 4) — test with `FakeWallet` + `InMemoryPublisher` until they merge.

## Update log (newest first)
- 2026-12-19 02:40 — FR-16 `POST /admin/promotions`, FR-28 `GET /admin/reports/daily-totals` (Cairo day, completed-only money), FR-27 refund request + support approve/reject (REFUND ledger credit, payment stays COMPLETED, audited, SMS on approval) (branch `track-2/refunds-totals-promotions`) · next: refund-rejection SMS once Track 4 adds an event for it
- 2026-12-19 01:10 — FR-6 admin billers/services and FR-24 fee-rule + fraud-rule endpoints, each audited in the same transaction; OpenAPI entries for them and for the payment endpoints (branch `track-2/admin-endpoints`) · next: FR-16 promotions endpoint, refunds, daily totals
- 2026-12-18 23:50 — Strategy and Chain of Responsibility pattern notes (`docs/report/`) · next: admin endpoints, refunds, daily totals
- 2026-12-18 19:55 — fee strategies, fraud chain (from `fraud_rules`), `find_service`, `GET /billers`, migration 0008 (default fraud rules) + demo catalog seed (`SEED_DEMO_DATA`); done by Seif Eldin Elgendy with Claude while Person 2 is away (branch `track-2/fees-fraud-catalog`) · next: admin endpoints, refunds, daily totals

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 2026-12-18 | Seif Eldin Elgendy | Design | Claude Code (Opus 5.5) | "Seed the shared billers as Track 2's migration (AGENTS rule 14)" | Claude found many tests already insert a biller with code ELECTROCO, so a catalog migration would break them; proposed: fraud rules in migration 0008, billers/services/fees in `seed/demo_catalog.sql` applied at startup with `SEED_DEMO_DATA=true` | Fixed — rule 14 changed to match; tests call `seed_demo` when they need the catalog |
| 2026-12-18 | Seif Eldin Elgendy | Test | Claude Code (Opus 5.5) | "Write the red tests for fees and fraud from section 5 and FR-16..19" | Boundary tests (200.00 vs 200.01, 4.99/10000.01, exactly at the daily limit, 6th payment in window) + DB tests for promotions and live rule edits (FR-24) | Accepted |
| 2026-12-18 | Seif Eldin Elgendy | Implement | Claude Code (Opus 5.5) | "Make them green" | A stored rule missing a value now returns an error instead of silently charging 0.00 | Accepted — a missing value must not become a free payment |
| 2026-12-19 | Seif Eldin Elgendy | Implement | Claude Code (Opus 5.5) | "Add the FR-6/FR-24 admin endpoints, audited, test-first" | PATCH/PUT bodies keep any field left out; fraud rules are checked as if enabled, so a disabled rule can't be saved without its limits and break the chain when switched back on | Accepted |
| 2026-12-19 | Seif Eldin Elgendy | Test | Claude Code (Opus 5.5) | "Write red tests for FR-16 promotions endpoint, FR-28 daily totals and FR-27 refunds from the user stories" | Daily totals test puts payments on both sides of Cairo midnight (one is 25 Nov in Cairo but 24 Nov in UTC); refund tests check balance, payment still COMPLETED, one REFUND row, audit row, 409 on second approval, 404 for someone else's payment, 403 for a customer approving | Accepted |
| 2026-12-19 | Seif Eldin Elgendy | Implement | Claude Code (Opus 5.5) | "Make the daily totals green" | First version returned `"0"` for billers with no payments: Postgres sends a zero sum without its 2 decimals, even with a NUMERIC(12,2) cast | Fixed — the totals are rescaled to 2 decimals in Rust so every amount reads like `"0.00"` |
| 2026-12-19 | Seif Eldin Elgendy | Design | Claude Code (Opus 5.5) | "Send the customer a notification when a refund is approved or rejected" | Publishing a COMPLETED event was considered, but it would re-send the 'payment completed' text (or be dropped as a duplicate). Chosen: on approval publish a REFUNDED event (notification only; the payment row stays COMPLETED) whose SMS says the total is back in the wallet; no event for a rejection | Fixed — rejection SMS is left for Track 4 and listed under Blocked by |
| 2026-12-19 | Seif Eldin Elgendy | Implement | Claude Code (Opus 5.5) | "Customer requests a refund for a payment" | Refund request on another customer's payment answers 404, not 403, so references of other people's payments can't be probed | Accepted |
