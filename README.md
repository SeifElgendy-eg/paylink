# PayLink

Bill-payment and wallet backend — Rust (Axum, Tokio, SQLx, PostgreSQL 17, rust_decimal).

```bash
docker compose up --build
curl http://localhost:8080/health
```

Checks (same as CI): `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`

## Working on this repo (team)

- **Start here:** [`AGENTS.md`](AGENTS.md) — the master prompt. Every AI tool
  reads it automatically (Claude Code via `CLAUDE.md`, Copilot via
  `.github/copilot-instructions.md`, Cursor via `.cursorrules`, Codex directly).
  If your tool doesn't, paste it in at the start of the session.
- **Team dashboard:** [`TODO.md`](TODO.md)
- **Your track's TODO + update log:** `docs/progress/track-<N>-*.md`
- **Design:** `docs/design/` · **Requirements:** `docs/requirements.md`, `docs/user-stories.md`
- **Biller contracts:** `docs/contracts/mock-billers.md`

## Code layout

```
src/
  app.rs                 router: merges every module's routes (no need to edit)
  shared/                money, errors, config, clock, events (everyone)
  accounts_wallet/  audit/                          Track 1
  biller_catalog/  fees_commissions/  fraud_checks/ Track 2
  payment_processing/  biller_integration/          Track 3
  notifications/  reconciliation/                   Track 4
tests/                   integration + hard-case tests
migrations/              SQLx migrations
```

Each module: `mod.rs` = public contract other modules use, `routes.rs` = its endpoints.
