# Track 3 — Payment engine + Biller adapters (critical path)

**Owner:** Person 3 — Marwan · **Reviewer:** Seif Eldin Elgendy
**Folders:** `src/payment_processing/` (except refunds), `src/biller_integration/` (except ElectroCo v2 + NetCo)
**Table:** payments
**FRs:** FR-8..FR-15, FR-20 · **Hard cases:** #1, #2, #3, #6
**Patterns:** State (`PaymentStatus` transitions), Adapter + Factory (`BillerAdapter`, `BillerFactory`)

Only Person 3 edits this file.

---

## TODO

### Start now — pure unit tests, no DB needed
- [x] Every allowed transition returns true (Initiated→FundsHeld, Initiated→Rejected, FundsHeld→SentToBiller, SentToBiller→Completed/Failed/Unknown, Unknown→Completed/Failed, Failed→Refunded)
- [x] Forbidden ones return false — at least Unknown→Refunded, Completed→Failed, Rejected→anything, Refunded→anything
- [x] State pattern implementation behind `can_transition_to`
- [x] Timeline stamping: each transition sets its `*_at` column; history() returns them sorted
- [x] ElectroCo v1 adapter (REST/JSON) — parse success / refusal
- [x] AquaCo adapter (SOAP/XML) — parse success / refusal with error code
- [x] TopUpNet adapter (async: `Pending` on pay, `parse_callback`)
- [x] `BillerFactory::for_key` maps `adapter_key` → adapter
- [x] 10 s timeout → `BillerError::Timeout`

### Payment flow (tests first, DB)
- [x] FR-8 `POST /payments/inquiry` — amount, fee, total
- [x] FR-9/12 `POST /payments` — fraud chain → hold → send → complete/fail; publishes `PaymentEvent`
- [x] FR-10 idempotency: same key returns first result; same key + different body → 409
- [x] FR-13 Unknown re-query at 1 / 5 / 15 min (`next_requery_at`, `FixedClock`), then wait for reconciliation
- [x] FR-14 `POST /callbacks/topupnet` — duplicates ignored and logged
- [x] FR-20 `GET /payments/{ref}` — status, timeline, resolved_by, biller code, ledger rows, audit rows; unknown ref → 404
- [x] Completion: capture hold, fee income, agent commission (Track 2's `agent_commission`), audit

### Hard cases (write the test FIRST)
- [x] **#1** duplicate payment request → one charge, same response (`tests/hard_case_1_duplicate_request.rs`)
- [x] **#2** ElectroCo answers in 12 s → Unknown, money stays held, "processing" notification (`tests/hard_case_2_biller_timeout.rs`)
- [x] **#3** AquaCo refuses → Failed → Refunded, hold released, SMS with clear reason (`tests/hard_case_3_biller_refusal.rs`)
- [x] **#6** TopUpNet calls back "success" twice → completes once, second ignored + logged (`tests/hard_case_6_duplicate_callback.rs`)

### Docs
- [x] Pattern notes: State (`docs/patterns/state.md`)
- [x] Pattern notes: Adapter + Factory (`docs/patterns/adapter-factory.md`)
- [x] ADR-3: data ownership (`docs/adr/0003-data-ownership.md`)

---

## Blocked by / needs from others
- Mock billers + `docs/contracts/mock-billers.md` from Track 4 (agree the contract in the first hour).
- Nothing blocks you: depend on the traits (`WalletService`, `FeeService`, `FraudChecker`, `BillerAdapter`, `EventPublisher`) and test with `FakeWallet`, `FakeFees`, `AllowAllFraud`/`RejectAllFraud`, `FakeBiller`, `InMemoryPublisher`, `FixedClock`.

## Update log (newest first)
- 2026-12-19 00:30 — POST /callbacks/topupnet route (FR-14, duplicate ignored) + 30 s background re-query loop that asks each payment's own biller (FR-13) (branch track-3/callback-requery) · next: review & merge
- 2026-12-18 17:05 — Completed payment engine (FR-8, FR-9/10/12, FR-13, FR-14, FR-20), `GET /payments/{reference}` route, hard cases #1/#2/#3/#6 integration tests, ADR-0003, and State + Adapter/Factory pattern notes (`track-3/payment-endpoints`) · Track 3 ready for review
- 2026-12-18 15:47 — Implemented ElectroCo v1, AquaCo (SOAP/XML), TopUpNet adapters, 10 s timeout, and `BillerFactory::for_key` with TDD (`track-3/biller-adapters`) · next: payment flow endpoints (FR-8..FR-14, FR-20)
- 2026-12-18 14:41 — Implemented PaymentStatus State pattern + PaymentTimeline stamping/history with TDD (`track-3/payment-states`) · next: ElectroCo/AquaCo/TopUpNet biller adapters

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 2026-12-18 | Marwan | Implementation | Gemini | Shared Track 3 TODO and `src/payment_processing/mod.rs` and asked to start `track-3/payment-states` using strict TDD (RED tests first, then State pattern implementation). | Wrote 4 unit tests covering all 64 state pairs (9 allowed, 55 forbidden including `Unknown -> Refunded`), then implemented the State pattern in `src/payment_processing/state.rs` behind `PaymentStatus::can_transition_to`. | **Fixed:** Initially placed `#[cfg(test)] mod tests` at the top of `mod.rs`; moved it to the bottom to follow standard Rust style and team conventions before committing RED and GREEN. |
| 2026-12-18 | Marwan | Implementation | Gemini | Asked to implement the next Track 3 item (`PaymentTimeline` stamping and sorted `history()`) test-first, explaining the what/why before the GREEN implementation. | Added 2 failing unit tests for `stamp()` and out-of-order `history()`, then implemented `PaymentTimeline` with `Option<DateTime<Utc>>` fields and chronological sorting via `sort_by_key`. | **Accepted:** All 6 unit tests pass with `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`, matching the single-row `*_at` column design. |
| 2026-12-18 | Marwan | Implementation | Gemini | Shared `docs/contracts/mock-billers.md` and `src/biller_integration/` files to implement the ElectroCo v1 REST/JSON adapter and 10 s timeout test-first. | Created `src/biller_integration/electroco_v1.rs` with 6 unit tests (inquiry, pay, quote/result parsing, and timeout) and `BillerAdapter` implementation. | **Fixed:** AI used `reqwest::RequestBuilder::json()`, which failed to compile because the `json` feature isn't enabled in `Cargo.toml`; replaced with manual `CONTENT_TYPE: application/json` header and serialized bytes (matching `electroco_v2.rs`). |
| 2026-12-18 | Marwan | Implementation | Gemini | Asked to implement the AquaCo SOAP/XML adapter with `quick-xml` test-first according to the mock biller contract. | Created `src/biller_integration/aquaco.rs` with 4 unit tests for `soap:`/`aq:` envelopes, `InquiryResponse`, `PayResponse`, `soap:Fault`, and `StatusResponse`. | **Fixed:** AI compared `quick-xml` tag names and text events as `&[u8]`, causing `PartialEq` type errors; updated `xml_tag` and `has_tag` to compare directly against `&str` for the installed `quick-xml` version. |
| 2026-12-18 | Marwan | Implementation | Gemini | Asked to implement the TopUpNet async REST + callback adapter test-first. | Created `src/biller_integration/topupnet.rs` with 4 unit tests covering `POST /topups` (`202 ACCEPTED` → `Pending`), `parse_callback` (`success`/`failed`), and `GET /topups/{ref}`. | **Accepted:** All 4 tests passed with `cargo fmt`, `clippy`, and `cargo test`, matching the TopUpNet contract. |
| 2026-12-18 | Marwan | Implementation | Gemini | Asked to implement `BillerFactory::for_key` test-first in `src/biller_integration/mod.rs`. | Added 2 unit tests for known and unknown `adapter_key` values and mapped `"electroco_v1"`, `"electroco_v2"`, `"aquaco"`, and `"topupnet"` to `Arc<dyn BillerAdapter>`. | **Accepted:** Full test suite, `cargo fmt`, and `clippy -D warnings` passed. |
| 2026-12-18 | Marwan | Implementation | Gemini | Shared `app.rs`, `payments` DDL, and module trait contracts to implement FR-8 inquiry, FR-10 request hash, FR-13 re-query schedule, and FR-9/10/12 `execute_payment` test-first in `src/payment_processing/service.rs`. | Built `inquire_payment`, `compute_request_hash`, `next_requery_at`, and `execute_payment` (two-transaction flow with idempotency, fraud check, hold/capture/release, fee/commission credits, and post-commit event publishing) with 9 unit/`#[sqlx::test]` tests. | **Fixed:** Fixed 6 Clippy lints (`&mut *tx` → `&mut tx`, redundant `&` in `format!`) and updated test helper `seeded_service_id` to insert a test `billers` + `biller_services` row since migrations don't seed catalog data. |
| 2026-12-18 | Marwan | Implementation | Gemini | Asked to implement FR-14 TopUpNet callback, FR-13 `requery_due_payments`, FR-20 `get_payment_by_reference` + `GET /payments/{reference}`, and integration tests for hard cases #1, #2, #3, #6. | Added `handle_topupnet_callback`, `requery_due_payments`, `get_payment_by_reference`, the Axum route in `src/payment_processing/routes.rs`, and 4 integration test files under `tests/`. | **Accepted:** Full test suite (`cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`) passed. |
| 2026-12-18 | Marwan | Documentation | Gemini | Shared `docs/adr/0000-template.md` and asked to write ADR-0003 (data ownership), State and Adapter+Factory pattern notes, and update the Track 3 progress/prompt log. | Drafted `docs/adr/0003-data-ownership.md`, `docs/patterns/state.md`, `docs/patterns/adapter-factory.md`, and updated the Track 3 progress file. | **Accepted:** Matches template, cites NFR-5 and hard cases, and reflects final code paths. |