## What this PR does
<!-- One or two sentences. -->

**Track:** <!-- 1 / 2 / 3 / 4 -->
**TODO items closed:** <!-- copy the lines from your track file -->
**FRs / hard cases:** <!-- e.g. FR-16, hard case #4 -->

## Checklist (author)
- [ ] RED commit (`test: ... (red)`) comes before GREEN (`feat: ... (green)`)
- [ ] No test was changed to make code pass
- [ ] `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test` pass locally
- [ ] Only files in my track's folders changed (or I explain why below)
- [ ] No schema change (or a new agreed migration, explained below)
- [ ] Money uses `Decimal`, never floats
- [ ] Money movements / admin actions write an audit row in the same transaction
- [ ] My track file is updated: TODO ticked, update-log line, prompt-log rows
- [ ] New endpoints have `#[utoipa::path]`

## Anything the reviewer should know
<!-- Contract changes, new crates, things touched outside your folders, blockers. -->

---
## Reviewer (Shade)
- [ ] Commit order shows TDD (red → green → refactor)
- [ ] CI green
- [ ] Copied prompt-log rows into `docs/prompt-log.md`
- [ ] Updated `TODO.md` dashboard
