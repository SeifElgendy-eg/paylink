# PayLink

Bill-payment and wallet backend — Rust (Axum, Tokio, SQLx, PostgreSQL 17, RabbitMQ, rust_decimal).

## Run it (2 commands)

```bash
docker compose up --build -d
curl http://localhost:8080/health
```

Needs Docker with the Compose plugin. First build takes a few minutes (Rust).
`{"status":"Healthy"}` = up.

### What starts

| Service | Port | What it is |
|---|---|---|
| app | 8080 | PayLink API · OpenAPI: `GET /api-docs/openapi.json` |
| postgres | 5432 | Database (tables created on app start) |
| rabbitmq | 5672 · 15672 | Event broker · web UI at http://localhost:15672 (guest/guest) |
| electroco-mock | 9001 | Mock biller, REST/JSON (v1 + v2) |
| aquaco-mock | 9002 | Mock biller, SOAP/XML |
| topupnet-mock | 9003 | Mock biller, async callback |
| sms-mock | 9004 | Mock SMS/push provider |

Mock fault switches (`?delay_ms=`, `?force_fail=true`, …): `docs/contracts/mock-billers.md`.

Stop: `docker compose down` (add `-v` to wipe the database).

## Checks (same as CI)

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

Database tests need `DATABASE_URL` (see `.env`); RabbitMQ tests need `AMQP_URL` and skip without it.

## CI/CD

- **CI** (`.github/workflows/ci.yml`): fmt, clippy, tests with coverage, image build, compose smoke test. Docs-only PRs skip the Rust jobs.
- **CD** (`.github/workflows/cd.yml`): after CI passes on `main`, deploys the new image, checks `/health`, then promotes it to `:stable` or rolls back.
- **PR bot**, **progress dashboard**, **diagram render**: `pr-checks.yml`, `progress.yml`, `diagrams.yml`.

## Working on this repo (team)

- **Start here:** [`AGENTS.md`](AGENTS.md) — the master prompt. Every AI tool
  reads it automatically (Claude Code via `CLAUDE.md`, Copilot via
  `.github/copilot-instructions.md`, Cursor via `.cursorrules`, Codex directly).
- **Team progress:** GitHub → Actions → **Progress** (or `python3 scripts/progress_report.py`)
- **Your track's TODO + update log:** `docs/progress/track-<N>-*.md`
- **Design:** `docs/design/` · **Decisions:** `docs/adr/` · **Requirements:** `docs/requirements.md`, `docs/user-stories.md`
- **Biller contracts:** `docs/contracts/mock-billers.md`

## Code layout

```
src/
  app.rs                 router + AppState (db, events) + OpenAPI
  shared/                money, errors, config, clock, events (everyone)
  testing/               in-memory fakes for tests
  accounts_wallet/  audit/                          Track 1
  biller_catalog/  fees_commissions/  fraud_checks/ Track 2
  payment_processing/  biller_integration/          Track 3
  notifications/  reconciliation/                   Track 4
mock_billers/            4 standalone mock services (Track 4)
tests/                   integration + hard-case tests
migrations/              SQLx migrations (run on app start)
```

Each module: `mod.rs` = public contract other modules use, `routes.rs` = its endpoints.
