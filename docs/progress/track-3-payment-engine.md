# Track 3 — Payment engine + Biller adapters (critical path)

**Owner:** Person 3 — _(name)_ · **Reviewer:** Shade
**Folders:** `src/payment_processing/` (except refunds), `src/biller_integration/` (except ElectroCo v2 + NetCo)
**Table:** payments
**FRs:** FR-8..FR-15, FR-20 · **Hard cases:** #1, #2, #3, #6
**Patterns:** State (`PaymentStatus` transitions), Adapter + Factory (`BillerAdapter`, `BillerFactory`)

Only Person 3 edits this file.

---

## TODO

### Start now — pure unit tests, no DB needed
- [ ] Every allowed transition returns true (Initiated→FundsHeld, Initiated→Rejected, FundsHeld→SentToBiller, SentToBiller→Completed/Failed/Unknown, Unknown→Completed/Failed, Failed→Refunded)
- [ ] Forbidden ones return false — at least Unknown→Refunded, Completed→Failed, Rejected→anything, Refunded→anything
- [ ] State pattern implementation behind `can_transition_to`
- [ ] Timeline stamping: each transition sets its `*_at` column; history() returns them sorted
- [ ] ElectroCo v1 adapter (REST/JSON) — parse success / refusal
- [ ] AquaCo adapter (SOAP/XML) — parse success / refusal with error code
- [ ] TopUpNet adapter (async: `Pending` on pay, `parse_callback`)
- [ ] `BillerFactory::for_key` maps `adapter_key` → adapter
- [ ] 10 s timeout → `BillerError::Timeout`

### Payment flow (tests first, DB)
- [ ] FR-8 `POST /payments/inquiry` — amount, fee, total
- [ ] FR-9/12 `POST /payments` — fraud chain → hold → send → complete/fail; publishes `PaymentEvent`
- [ ] FR-10 idempotency: same key returns first result; same key + different body → 409
- [ ] FR-13 Unknown re-query at 1 / 5 / 15 min (`next_requery_at`, `FixedClock`), then wait for reconciliation
- [ ] FR-14 `POST /callbacks/topupnet` — duplicates ignored and logged
- [ ] FR-20 `GET /payments/{ref}` — status, timeline, resolved_by, biller code, ledger rows, audit rows; unknown ref → 404
- [ ] Completion: capture hold, fee income, agent commission (Track 2's `agent_commission`), audit

### Hard cases (write the test FIRST)
- [ ] **#1** duplicate payment request → one charge, same response (`tests/hard_case_1_duplicate_request.rs`)
- [ ] **#2** ElectroCo answers in 12 s → Unknown, money stays held, "processing" notification
- [ ] **#3** AquaCo refuses → Failed → Refunded, hold released, SMS with clear reason
- [ ] **#6** TopUpNet calls back "success" twice → completes once, second ignored + logged

### Docs
- [ ] Pattern notes: State
- [ ] Pattern notes: Adapter + Factory
- [ ] ADR-3: data ownership — copy `docs/adr/0000-template.md` → `0003-data-ownership.md`

---

## Blocked by / needs from others
- Mock billers + `docs/contracts/mock-billers.md` from Track 4 (agree the contract in the first hour).
- _Nothing else blocks you: depend on the traits (`WalletService`, `FeeService`, `FraudChecker`, `BillerAdapter`, `EventPublisher`) and test with `FakeWallet`, `FakeFees`, `AllowAllFraud`/`RejectAllFraud`, `FakeBiller`, `InMemoryPublisher`, `FixedClock`._

## Update log (newest first)
- _(add a line after every task)_

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
