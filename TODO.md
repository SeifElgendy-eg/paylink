# PayLink Phase 2 — Team Dashboard

**Deadline:** Friday 18 December 2026 · **Reviewer:** Seif Eldin Elgendy · **Rules for AI + humans:** [`AGENTS.md`](AGENTS.md)

**Live progress is automatic:** GitHub → Actions → **Progress** (rebuilt from
the 4 track files on every merge), or run `python3 scripts/progress_report.py`.
This file is the overview of what's needed; nobody has to keep it in sync.

| Track | Owner | Detailed TODO + updates | Status |
|---|---|---|---|
| 1 Skeleton, wallet, login, audit, demo page, NetCo | _(name)_ | [track-1](docs/progress/track-1-core-ledger.md) | 🟡 skeleton done |
| 2 Catalog, fees, fraud, refunds, daily totals | _(name)_ | [track-2](docs/progress/track-2-catalog-fees-fraud.md) | ⚪ not started |
| 3 Payment engine + adapters | _(name)_ | [track-3](docs/progress/track-3-payment-engine.md) | ⚪ not started |
| 4 Events, reconciliation, mocks, DevOps, v2 | _(name)_ | [track-4](docs/progress/track-4-events-devops.md) | ⚪ not started |

⚪ not started · 🟡 in progress · 🟢 done · 🔴 blocked

---

## Step 0 — before feature work
- [x] Design diagrams updated for gaps 2–4 (`docs/design/`)
- [x] Repo skeleton, module contracts, master prompt
- [x] Test fakes (`src/testing/`) + Cairo-day helper + report/ADR/demo templates
- [x] DB migrations pushed to `migrations/` + Postgres in compose
- [ ] Seed data migration: billers, services, fee + fraud rules (Track 2)
- [ ] Mock biller contracts agreed (`docs/contracts/mock-billers.md`)
- [x] CI runs DB tests

## 8 hard cases (one automated test each)
- [ ] #1 Duplicate payment request — Track 3
- [ ] #2 Biller timeout → Unknown — Track 3
- [ ] #3 Biller rejection → Failed → Refunded — Track 3
- [ ] #4 Concurrent payments, no negative balance — Track 1
- [ ] #5 Notification outage — Track 4
- [ ] #6 Duplicate async callback — Track 3
- [ ] #7 Reconciliation mismatch — Track 4
- [ ] #8 New biller touches only integration + config — Track 4

## 5 design patterns (code + report notes)
- [ ] Strategy — fees (Track 2)
- [ ] Chain of Responsibility — fraud (Track 2)
- [ ] State — payment lifecycle (Track 3)
- [ ] Adapter + Factory — billers (Track 3)
- [ ] Observer — events (Track 4)

## Endpoints (target 25, minimum 20)
- [ ] Track 1: 6 · [ ] Track 2: 11 · [ ] Track 3: 4 · [ ] Track 4: 4 (+ health, OpenAPI)

## Non-code deliverables
- [ ] ADR-1 architecture style (T1) · [ ] ADR-2 communication (T4) · [ ] ADR-3 data ownership (T3)
- [ ] 1-page quality analysis (T1)
- [ ] TDD evidence: red → green → refactor commits for ≥ 3 features (everyone)
- [ ] ElectroCo v2 change-request diff (T4)
- [ ] 1-page deployment comparison (T4)
- [ ] 5+ new prompt-log entries incl. 5+ rejected/fixed (everyone → reviewer merges)
- [ ] 2-command README (T4)
- [ ] Final report ≤ 15 pages (T1 assembles)
- [ ] 8-minute demo video (T4 leads)
- [ ] Git tag `final`
