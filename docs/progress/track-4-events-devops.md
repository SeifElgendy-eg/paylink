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
- [ ] Fill in `docs/contracts/mock-billers.md` with Track 3
- [ ] ElectroCo mock (REST/JSON) with `?delay_ms=` and `?force_fail=true`
- [ ] AquaCo mock (SOAP/XML) with fault switches
- [ ] TopUpNet mock — accepts, then POSTs callback to `/callbacks/topupnet` (can send it twice)
- [ ] Fake SMS/push provider with a `?down=true` (or env) switch — needed for hard case #5
- [ ] docker-compose: app + Postgres 17 + RabbitMQ + 3 mock billers + SMS mock (one Dockerfile per runnable component)

### CI early
- [ ] Postgres service in GitHub Actions, migrations run, `DATABASE_URL` set → DB tests run on every PR
- [ ] `cargo-llvm-cov` with ≥70% domain coverage, fails the build below that
- [ ] Fix double CI runs on PRs + cargo cache (from Phase 1 backlog)

### Events — Observer (tests first)
- [ ] `RabbitMqPublisher` (lapin) implementing `EventPublisher`; publish failure is logged, never returned
- [ ] Notification subscriber: SMS + push on Completed and on Failed (FR-22)
- [ ] Retry 3 times (`next_retry_at`, `FixedClock`), then UNDELIVERED (FR-23)
- [ ] `GET /notifications`

### Reconciliation (tests first)
- [ ] Parse a settlement file, match by payment reference (FR-26)
- [ ] Unknown payments resolved via Payment Processing's public API (never write `payments.status` directly)
- [ ] `POST /reconciliation/run`, `GET /reconciliation/reports`, `PATCH /reconciliation/discrepancies/{id}/resolve`

### Hard cases (write the test FIRST)
- [ ] **#5** SMS provider down → payment still Completed, 3 retries, then UNDELIVERED
- [ ] **#7** settlement file lists a payment PayLink marked Failed → discrepancy flagged
- [ ] **#8** add a new biller → only `src/biller_integration/` + config change (test + git-diff evidence)

### ElectroCo v2 change request
- [ ] v2 tests first: renamed fields, pounds → piasters, request signing
- [ ] `electroco_v2` adapter; switch via `billers.adapter_key` only
- [ ] PR diff proving zero edits outside `biller_integration` + config

### Deploy & performance
- [ ] Build images in CI, local deploy on `main` with health check + rollback
- [ ] Load test: 100 payments/sec for 60 s against the mocks (NFR-2), check balances after

### Docs
- [ ] Pattern notes: Observer
- [ ] ADR-2: communication style (event-driven) — copy `docs/adr/0000-template.md` → `0002-communication.md`
- [ ] 1-page deployment comparison (local vs. 2 cloud options: cost, scaling, risk)
- [ ] 2-command `README.md`
- [ ] 8-minute demo video (lead) — follow `docs/report/demo-video-script.md`; final `final` tag

---

## Blocked by / needs from others
- Migrations from whoever built the DB (Step 0) for the CI Postgres job.

## Update log (newest first)
- _(add a line after every task)_

## Prompt log (reviewer copies these into `docs/prompt-log.md` on merge)

| Date | Author | Stage | Tool and model | Prompt | Summary of answer | Verdict (accepted, fixed, rejected) and why |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
