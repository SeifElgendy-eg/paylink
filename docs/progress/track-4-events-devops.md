# Track 4 — Events, Reconciliation, Mock billers, DevOps, ElectroCo v2

**Owner:** Person 4 — _(name)_ · **Reviewer:** Shade
**Folders:** `src/notifications/`, `src/reconciliation/`, event impls, `mock_billers/`, `src/biller_integration/electroco_v2*`, `docker-compose.yml`, `Dockerfile`, `.github/workflows/`, `README.md`
**Tables:** notifications, reconciliation_reports, reconciliation_discrepancies
**FRs:** FR-22, FR-23, FR-26 · **NFRs:** NFR-2 (100 req/s), NFR-6 (≥70% coverage)
**Hard cases:** #5, #7, #8 · **Pattern:** Observer / event-driven

Only Person 4 edits this file.

---

## TODO

### Start now (Track 3's tests need these first)
- [x] Fill in `docs/contracts/mock-billers.md` with Track 3 (Track 3 sign-off pending)
- [x] ElectroCo mock (REST/JSON) with `?delay_ms=` and `?force_fail=true`
- [x] AquaCo mock (SOAP/XML) with fault switches
- [x] TopUpNet mock — accepts, then POSTs callback to `/callbacks/topupnet` (can send it twice)
- [x] Fake SMS/push provider with a `?down=true` (or env) switch — needed for hard case #5
- [x] docker-compose: app + Postgres 17 + RabbitMQ + 3 mock billers + SMS mock (one Dockerfile per runnable component)

### CI early
- [x] Postgres service in GitHub Actions, migrations run, `DATABASE_URL` set → DB tests run on every PR
- [x] `cargo-llvm-cov` domain coverage in CI: below 70% is flagged now
- [ ] Switch `ENFORCE_COVERAGE` to "true" in `ci.yml` once features land (before tagging `final`) so below 70% fails
- [x] Fix double CI runs on PRs + cargo cache (from Phase 1 backlog)

### Events — Observer (tests first)
- [x] `RabbitMqPublisher` (lapin) implementing `EventPublisher`; publish failure is logged, never returned
- [x] Notification subscriber: SMS + push on Completed and on Failed (FR-22)
- [x] Retry 3 times (`next_retry_at`, `FixedClock`), then UNDELIVERED (FR-23)
- [x] `GET /notifications`

### Reconciliation (tests first)
- [x] Parse a settlement file, match by payment reference (FR-26)
- [ ] Unknown payments resolved via Payment Processing's public API (never write `payments.status` directly) — recorded as discrepancies + TODO until Track 3's API exists
- [x] `POST /reconciliation/run`, `GET /reconciliation/reports`, `PATCH /reconciliation/discrepancies/{id}/resolve`

### Hard cases (write the test FIRST)
- [x] **#5** SMS provider down → payment still Completed, 3 retries, then UNDELIVERED
- [x] **#7** settlement file lists a payment PayLink marked Failed → discrepancy flagged
- [ ] **#8** add a new biller → only `src/biller_integration/` + config change (test + git-diff evidence)

### ElectroCo v2 change request
- [x] v2 tests first: renamed fields, pounds → piasters, request signing
- [ ] `electroco_v2` adapter; switch via `billers.adapter_key` only (adapter done; one factory line left for Track 3)
- [x] PR diff proving zero edits outside `biller_integration` + config

### Deploy & performance
- [x] Build images in CI, local deploy on `main` with health check + rollback (`cd.yml`; mock images auto-built from `mock_billers/*/Dockerfile`)
- [x] Add each mock + RabbitMQ to `docker-compose.yml` as they're built (CI/CD pick them up)
- [ ] Record the rollback for the demo: Actions → CD → Run workflow → tick "simulate bad release"
- [ ] Load test: 100 payments/sec for 60 s against the mocks (NFR-2), check balances after

### Docs
- [ ] Pattern notes: Observer
- [ ] ADR-2: communication style (event-driven) — copy `docs/adr/0000-template.md` → `0002-communication.md`
- [ ] 1-page deployment comparison (local vs. 2 cloud options: cost, scaling, risk)
- [ ] 2-command `README.md`
- [ ] 8-minute demo video (lead) — follow `docs/report/demo-video-script.md`; final `final` tag

---

## Blocked by / needs from others
- **(a) Track 1 — login:** the `X-Account-Id` header is a stand-in until Track 1's login middleware. `GET /notifications` (`src/notifications/routes.rs`) and the reconciliation endpoints (`src/reconciliation/routes.rs`) must switch to it before `final` (both marked `shortcut:`).
- **(b) Track 1 — audit:** once `audit::record` is implemented, `reconciliation::run` should write an audit row (FR-26: critical discrepancies "logged in AuditLog"), and `support_resolves_a_discrepancy_once_and_it_is_audited` in `tests/reconciliation.rs` gets un-ignored.
- **(c) Track 3 — events:** `AppState` has no `EventPublisher` yet. Whoever wires payments must add `Arc<dyn EventPublisher>` (`RabbitMqPublisher::new(AMQP_URL)`) and publish Completed / Failed / Refunded / Unknown through it, with `bill_amount` / `service_fee` / `total_amount` filled in.
- **(d) Track 3 + Track 2 — ElectroCo v2 switch:** `BillerFactory::for_key` needs an `"electroco_v2" => ElectroCoV2::from_env().map(|a| Arc::new(a) as Arc<dyn BillerAdapter>)` arm (Track 3), and the seed must set ElectroCo's `adapter_key = 'electroco_v2'` (Track 2).
- Track 3: a public "resolve Unknown payment" function (Unknown → Completed / Failed, `resolved_by = RECONCILIATION`) for the `TODO(Track 3)` in `src/reconciliation/mod.rs`.
- Track 3: review and tick their sign-off box in `docs/contracts/mock-billers.md`.

## Update log (newest first)
- 2026-12-18 17:30 — Review fixes: notifications dedupe repeated events, one-row-per-transaction retries that also pick up PENDING rows, `on_event` → `Result` with nack/requeue (cap 3 redeliveries); reconciliation rejects duplicate refs, other billers' payments, re-runs (409), long refs/source_file, negative or sub-piaster amounts; v2 adapter refuses amount ≤ 0 / overflow / missing meter, `with_timeout`; compose-smoke checks mock health; contract doc filled in; `PaymentEvent` carries amounts (branch `track-4/review-fixes`) · next: hard case #8
- 2026-12-18 15:30 — `RabbitMqPublisher` (lapin, fanout `paylink.payment_events`, lazy connect + reconnect, send in background, failures logged), `consume()`, notification workers (consumer + 30 s retry loop) started from `main.rs` when `AMQP_URL` is set; CI gets a RabbitMQ service (branch `track-4/rabbitmq-publisher`) · next: hard case #8
- 2026-12-18 14:30 — Reconciliation: settlement CSV parser, matching (amount variance, missing, Failed-but-settled, Unknown, ghost refs), reports + discrepancies stored, `POST /reconciliation/run`, `GET /reconciliation/reports`, audited `PATCH …/resolve`; hard case #7 test (branch `track-4/reconciliation`) · next: RabbitMQ publisher
- 2026-12-18 13:30 — Notifications: `NotificationSubscriber` (SMS + push on COMPLETED / FAILED / REFUNDED / UNKNOWN), 3 retries via `next_retry_at` + `FixedClock` then UNDELIVERED, `GET /notifications`, hard case #5 test (branch `track-4/notifications`) · next: reconciliation
- 2026-12-18 12:45 — ElectroCo v2 adapter (`src/biller_integration/electroco_v2.rs`): meter_number→meterId etc., Decimal pounds→integer piasters (refuses fractions), HMAC-SHA256 signature, 10 s timeout; diff = biller_integration + Cargo deps only (branch `track-4/electroco-v2`) · next: notifications
- 2026-12-18 12:00 — Compose: 4 mocks + rabbitmq:3-management (healthcheck); app depends_on them and gets ELECTROCO_URL / AQUACO_URL / TOPUPNET_URL / SMS_URL / AMQP_URL; CI and CD build mock images as `paylink-mock-<name>:local` (branch `track-4/compose-services`) · next: ElectroCo v2 adapter
- 2026-12-18 11:30 — Mock billers: electroco (v1+v2, 9001), aquaco (SOAP, 9002), topupnet (202 + callback, 9003), sms (9004); each its own crate + Dockerfile, tests first; CI now runs the mocks' fmt/clippy/tests (branch `track-4/mock-billers`) · next: compose services
- 2026-12-18 10:30 — Mock biller contracts filled in: ElectroCo v1/v2, AquaCo SOAP, TopUpNet callback, SMS provider, settlement CSV, BillerResult mapping (branch `track-4/mock-contracts`) · next: mock billers
- 2026-12-17 22:20 — CI/CD done by Shade + Claude (branch `track-4/ci-cd`): single CI runs + cache, coverage report vs 70%, image build + compose smoke test, CD with health check + automatic rollback, app runs migrations on startup. · next: mock billers

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 2026-12-17 | Shade | DevOps | Claude (Claude Opus 5.5) | **Context:** Course needs a GitHub Actions pipeline that builds, lints, tests, reports coverage, builds images and deploys locally with health check + rollback.<br>**Task:** Set up CI/CD for the Rust/Axum app. | Single-run CI with cache, cargo-llvm-cov coverage (flag below 70%, switch to enforce later), image build + compose smoke test; CD on main pushes to GHCR, deploys, checks /health, promotes to :stable or rolls back; app runs migrations at startup. | **Fixed:** First design ran migrations normally, which would make a rollback fail (old release refuses a DB migrated by a newer one). Added `set_ignore_missing(true)` so the rolled-back version still starts. |
| 2026-12-18 | Shade | Design | Claude (Claude Opus 5.5) | **Context:** Track 3's adapters and Track 4's mocks need one agreed wire format.<br>**Task:** Fill in `docs/contracts/mock-billers.md` with exact bodies for ElectroCo v1/v2, AquaCo SOAP, TopUpNet callback, SMS provider and settlement CSV, mapped to `BillerResult`. | Request/response examples per endpoint, a v1→v2 rename table, HMAC-SHA256 over the raw body, SOAP fault with `AQ-102`, TopUpNet `202` + callback, a reply→`BillerOutcome` table. | **Fixed:** the contract template had no status query for AquaCo and TopUpNet, but `BillerAdapter::query_status` needs one for every biller, so `SOAPAction: Status` and `GET /topups/{reference}` were added. |
| 2026-12-18 | Shade | Implementation | Claude (Claude Opus 5.5) | **Context:** Track 3 needs runnable mocks matching `docs/contracts/mock-billers.md`.<br>**Task:** One tiny standalone Axum crate per mock (electroco, aquaco, topupnet, sms) with a Dockerfile, tests first for each contract + `delay_ms` / `force_fail` / `duplicate_callback` / `down`. | Four crates with in-memory state; red→green commit pair per mock (35 tests); ElectroCo v2 checks HMAC-SHA256 over the raw body; AquaCo answers SOAP faults with HTTP 500; TopUpNet calls back after 100 ms. | **Fixed:** the first TopUpNet `delay_ms` test really slept; changed to `#[tokio::test(start_paused = true)]` like the others so no test waits on the wall clock (AGENTS rule 11 spirit). |
| 2026-12-18 | Shade | DevOps | Claude (Claude Opus 5.5) | **Context:** mocks are separate crates.<br>**Task:** make sure CI runs their tests. | Added a CI step looping over `mock_billers/*/Cargo.toml` (fmt, clippy, test) with a shared `target/mocks` dir. | **Fixed:** root `cargo test` silently skips nested crates, so without this step the mock tests would never run in CI. Rejected making the root a Cargo workspace: the app Dockerfile only copies `src/`, so a workspace would break the image build. |
| 2026-12-18 | Shade | DevOps | Claude (Claude Opus 5.5) | **Context:** mocks exist; the app needs them plus RabbitMQ in the stack.<br>**Task:** Add the 4 mocks + `rabbitmq:3-management` (healthcheck) to `docker-compose.yml`, app `depends_on` them, pass `ELECTROCO_URL`, `AQUACO_URL`, `TOPUPNET_URL`, `SMS_URL`, `AMQP_URL`; leave the app's image / `APP_PORT` / `DATABASE_URL` lines alone. | Five new services, app env + depends_on; mock images tagged `paylink-mock-<name>:local` in compose, CI and CD. | **Fixed:** CD starts the stack with `--no-build` but never built mock images, so with the new `depends_on` every deploy would fail pulling them; added a "Build mock images" step to `cd.yml` and aligned CI's tag (`:ci` → `:local`). |
| 2026-12-18 | Shade | Implementation | Claude (Claude Opus 5.5) | **Context:** ElectroCo v2 change request: renamed fields, amounts in piasters, signed requests; NFR-4 says only `src/biller_integration/` + config may change.<br>**Task:** `electroco_v2.rs` implementing `BillerAdapter`; unit-test mapping, piaster conversion (Decimal) and signature first. | Pure functions (`to_piasters`, `from_piasters`, `sign`, `pay_body`, `parse_result`, `parse_quote`) tested with openssl HMAC vectors, plus an in-process fake ElectroCo that checks the signature over HTTP; 10 s client timeout → `BillerError::Timeout`. | **Rejected:** reqwest's default features (native TLS needs OpenSSL headers the `rust:slim` image lacks, and billers are plain HTTP in compose) → `default-features = false`. **Rejected:** rounding a fraction of a piaster; `to_piasters` refuses it so the amount sent is exactly the one the customer approved. **Rejected:** a default `dev-secret` when `ELECTROCO_V2_SECRET` is missing; `from_env()` returns `None` so a misconfigured deploy can't sign with a known key. |
| 2026-12-18 | Shade | Implementation | Claude (Claude Opus 5.5) | **Context:** FR-22/23 + hard case #5; Observer pattern on `PaymentEvent`.<br>**Task:** `NotificationSubscriber` implementing `EventSubscriber`: on COMPLETED / FAILED / REFUNDED / UNKNOWN write a notifications row and send SMS + push through an `SmsClient` trait (fake in tests); retry 3 times using `next_retry_at` and `FixedClock`, then UNDELIVERED; `GET /notifications`; hard case #5 test. | Subscriber inserts one row per channel and tries once; `retry_due()` picks due FAILED rows with `FOR UPDATE SKIP LOCKED`; `after_failure()` decides FAILED+1 min vs UNDELIVERED; errors are logged, never returned; `HttpSmsClient` for the real provider. | **Fixed:** the red test expected the SMS row before the PUSH row, but `ORDER BY channel` is alphabetical (PUSH < SMS); fixed the expected order in a separate `test:` commit, same assertions. |
| 2026-12-18 | Shade | Implementation | Claude (Claude Opus 5.5) | **Task:** `GET /notifications` for the logged-in customer. | No login exists yet (Track 1), so the handler reads the customer id from an `X-Account-Id` header. | **Accepted with a flag:** a `shortcut:` comment and a blocker line say this lets anyone read anyone's notifications; it must be replaced by Track 1's auth extractor before `final`. |
| 2026-12-18 | Shade | Implementation | Claude (Claude Opus 5.5) | **Context:** FR-26 + hard case #7.<br>**Task:** Parse a settlement CSV, match by payment reference, write reconciliation_reports + reconciliation_discrepancies; resolving an UNKNOWN payment must go through Payment Processing's public API (if missing, record the discrepancy and leave a TODO); endpoints run / reports / resolve; hard case #7 test. | Pure `parse_settlement` + `reconcile` (unit-tested against the FR-26 story amounts), `run` stores report + discrepancies in one transaction, support-only endpoints, `resolve` audits in the same transaction. | **Fixed:** `audit::record` (Track 1) is still `todo!()`; kept the audit call (rule 4) and marked only the resolve-audit test `#[ignore]` with a reason instead of skipping the audit or writing `audit_logs` ourselves. **Rejected:** writing `payments.status` for UNKNOWN payments; they stay discrepancies with a `TODO(Track 3)`. |
| 2026-12-18 | Shade | Implementation | Claude (Claude Opus 5.5) | **Context:** Observer over RabbitMQ; rule 9 (notifications never block or roll back a payment).<br>**Task:** `RabbitMqPublisher` (lapin) implementing `EventPublisher`; a publish failure is logged, never returned. Wire subscribers to consume. | Fanout exchange + one durable queue per subscriber; publisher connects lazily, reconnects after an error and sends in a spawned task; `consume()` acks after `on_event`; `spawn_workers` runs the consumer (reconnect loop) and `retry_due` every 30 s; `main.rs` starts them when `AMQP_URL` is set; end-to-end tests against a real broker (CI service). | **Fixed:** awaiting the broker inside `publish` would make a payment wait up to the 5 s connect timeout when RabbitMQ is unreachable, which breaks rule 9; the send now runs in a background task. **Rejected:** lapin's default `rustls` feature (extra TLS build for a plain `amqp://` link inside compose). |
| 2026-12-17 | Shade | Testing | Claude (Claude Opus 5.5) | **Context:** notifications red test (PR #13).<br>**Task:** test that a Completed event writes one SMS and one push row. | The AI's red test asserted `rows[0] = SMS, rows[1] = PUSH` while its own query used `ORDER BY channel`. | **Fixed:** alphabetical order puts PUSH before SMS, so the AI's expectation was wrong, not the code; corrected in a separate `test:` commit with the same assertions (no test was bent to pass the implementation). |
| 2026-12-18 | Shade | Review fixes | Claude (Claude Opus 5.5) | **Context:** review of #9–#15.<br>**Task:** notifications must not duplicate on a repeated event; retries one row per transaction and recover PENDING rows; `on_event` returns `Result` with nack/requeue + cap; test queues auto-delete. | Insert-if-absent on (payment, channel, message) under a per-payment advisory lock; `send_one` locks/sends/updates one row per transaction; new rows get `next_retry_at = now + 1 min`; consumer nacks with requeue and acks + logs after 3 redeliveries (in-memory count). | **Fixed:** the AI's new RabbitMQ tests counted every event on the fanout exchange, so parallel tests saw each other's events (5 and 16 calls instead of 2 and 4); fixed in a separate `test:` commit so each test only counts its own `payment_id`. |
| 2026-12-18 | Shade | Review fixes | Claude (Claude Opus 5.5) | **Task:** reconciliation: a reference listed twice is a discrepancy; match only the file's biller; same (biller, date, source_file) → 409; reject refs > 100, source_file > 255, negative or > 2-decimal amounts with a 400 naming the line. | One `DUPLICATE` finding per repeated reference; `s.biller_id = $2` around the whole match; advisory lock + existence check → 409; parser checks lengths and amounts. | **Accepted.** Re-run detection is a check under a lock, not a unique index, because adding an index is a schema change the group must agree on. |
| 2026-12-18 | Shade | Review fixes | Claude (Claude Opus 5.5) | **Task:** ElectroCo v2 (only `src/biller_integration/`): refuse amount ≤ 0, `checked_mul`, error on missing `meter_number`, `with_timeout` + a never-answering-server test; contract: refused inquiry = `BadResponse("<code> <message>")`. | All in `electroco_v2.rs`; a TCP listener that accepts and never replies proves `BillerError::Timeout` at 50 ms. | **Fixed:** writing the new contract row showed the AI's adapter returned `"ElectroCo HTTP 422: {body}"` for a refused inquiry, which contradicted it; added a red/green pair so the adapter matches the contract. |
| 2026-12-18 | Shade | Review fixes | Claude (Claude Opus 5.5) | **Task:** add `bill_amount`, `service_fee`, `total_amount` to `PaymentEvent` and show them in the SMS/push (FR-22). | Shared struct changed (no publisher exists yet, so nothing else breaks); every message now shows the total, Completed shows bill + fee = total. | **Accepted.** |
