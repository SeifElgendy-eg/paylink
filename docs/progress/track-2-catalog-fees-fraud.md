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
- [ ] Seed migration: ElectroCo (electricity, `electroco_v1`), AquaCo (water, `aquaco`), TopUpNet (mobile, `topupnet`), NetCo (internet, `netco`) + their services and required fields, fee rules (section 5), the 4 fraud rules with default limits. Push early — Tracks 1, 3, 4 depend on it.

### Start now — pure unit tests, no DB needed
- [ ] Fixed fee 2.50 (electricity, water)
- [ ] Percentage 1.5%, min 1.00 (mobile top-up) — test 50 EGP → 1.00, 1,000 EGP → 15.00
- [ ] Tiered 2.00 up to 200 / 4.00 above (internet) — test exactly 200.00 and 200.01
- [ ] Promotion 0.00 inside start/end, normal fee outside (use `FixedClock`)
- [ ] Rule: blocked account (incl. `blocked_until` in the future)
- [ ] Rule: velocity >5 in 60 s → reject + block 10 min
- [ ] Rule: single payment 5.00 .. 10,000.00 — test 4.99, 5.00, 10,000.00, 10,000.01
- [ ] Rule: daily 5,000 basic / 30,000 verified — test exactly at the limit
- [ ] `FraudRuleChain::run` stops at first rejection, runs in `chain_order` (it already implements `FraudChecker`)
- [ ] Agent commission = 40% of fee (FR-17)

### Database + endpoints (tests first)
- [ ] `find_service` + `FeeService::quote` reading current rules from DB
- [ ] Fraud chain loaded from `fraud_rules` rows
- [ ] FR-7 `GET /billers` (services + required fields)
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
- _(add a line after every task)_

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
