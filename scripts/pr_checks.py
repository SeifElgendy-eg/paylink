#!/usr/bin/env python3
"""Automatic first-pass review of a PR, posted as a comment by pr-checks.yml.

Checks the mechanical parts of the reviewer checklist (AGENTS.md) so the
reviewer only has to read the logic:
  - TDD order: a `test:` commit comes before the first `feat:` commit
  - tests: code changes come with test changes
  - ownership: files changed belong to the branch's track (track-N/...)
  - schema: no edits to existing migrations; new migrations flagged
  - money: no f32/f64 added in src/
  - progress: the track's progress file was updated

Usage: pr_checks.py <base-ref> <head-ref> <branch-name>
Writes the Markdown report to stdout. Exit code 1 only for hard failures
(edited migration, floats); everything else is a warning.
"""

import re
import subprocess
import sys

PASS, WARN, FAIL = "✅", "⚠️", "❌"

# What each track may change (AGENTS.md §3). Regexes matched against paths.
COMMON = [r"^tests/", r"^docs/report/", r"^docs/adr/"]
TRACK_PATHS = {
    "1": [r"^src/accounts_wallet/", r"^src/audit/", r"^src/app\.rs$", r"^static/",
          r"^src/biller_integration/netco", r"^mock_billers/netco/",
          r"^docs/progress/track-1"],
    "2": [r"^src/biller_catalog/", r"^src/fees_commissions/", r"^src/fraud_checks/",
          r"^src/payment_processing/refunds", r"^docs/progress/track-2"],
    "3": [r"^src/payment_processing/(?!refunds)", r"^src/biller_integration/(?!electroco_v2|netco)",
          r"^docs/progress/track-3"],
    "4": [r"^src/notifications/", r"^src/reconciliation/", r"^src/shared/events\.rs$",
          r"^mock_billers/", r"^src/biller_integration/electroco_v2", r"^docker-compose\.yml$",
          r"^Dockerfile$", r"^\.github/", r"^README\.md$", r"^scripts/", r"^\.env$",
          r"^docs/progress/track-4"],
}
SHARED = [r"^src/shared/", r"^src/lib\.rs$", r"^src/main\.rs$", r"^src/testing/",
          r"^AGENTS\.md$", r"^CLAUDE\.md$", r"^Cargo\.toml$", r"^Cargo\.lock$"]
CONTRACTS = r"^src/[a-z_]+/mod\.rs$"
TEST_MARKERS = re.compile(r"#\[(tokio::|sqlx::)?test")
FLOAT = re.compile(r"\bf(32|64)\b")


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def matches(path, patterns):
    return any(re.search(p, path) for p in patterns)


def main():
    base, head, branch = sys.argv[1], sys.argv[2], sys.argv[3]
    rows, hard_fail = [], False

    def add(status, check, detail):
        nonlocal hard_fail
        rows.append(f"| {status} | {check} | {detail} |")
        if status == FAIL:
            hard_fail = True

    changed = [line.split("\t") for line in git("diff", "--name-status", f"{base}...{head}").splitlines()]
    files = {parts[-1]: parts[0][0] for parts in changed}  # path -> A/M/D/R
    code_files = [f for f in files if f.startswith("src/")]
    track = (re.match(r"^track-(\d)/", branch) or [None, None])[1]

    # --- TDD order
    subjects = git("log", "--reverse", "--format=%s", f"{base}..{head}").splitlines()
    first_test = next((i for i, s in enumerate(subjects) if s.lower().startswith("test")), None)
    first_feat = next((i for i, s in enumerate(subjects) if s.lower().startswith("feat")), None)
    if first_feat is None:
        add(PASS if not code_files else WARN, "TDD commit order",
            "no `feat:` commit" + ("" if not code_files else " — code changed without `test: … (red)` / `feat: … (green)` commits"))
    elif first_test is not None and first_test < first_feat:
        add(PASS, "TDD commit order", f"`{subjects[first_test]}` before `{subjects[first_feat]}`")
    else:
        add(WARN, "TDD commit order", f"`{subjects[first_feat]}` has no `test:` commit before it")

    # --- Tests included
    added_lines = git("diff", "-U0", f"{base}...{head}", "--", "src", "tests")
    has_tests = any(f.startswith("tests/") for f in files) or bool(TEST_MARKERS.search(added_lines))
    if code_files and not has_tests:
        add(WARN, "Tests", "code changed but no tests added or changed")
    else:
        add(PASS, "Tests", "tests included" if code_files else "no code changes")

    # --- Ownership
    if track:
        allowed = TRACK_PATHS[track] + COMMON
        shared = sorted(f for f in files if matches(f, SHARED) and not matches(f, allowed))
        outside = sorted(f for f in files
                         if not matches(f, allowed) and not matches(f, SHARED)
                         and not f.startswith("migrations/"))
        if outside:
            add(WARN, f"Track {track} ownership", "outside this track: " + ", ".join(f"`{f}`" for f in outside))
        else:
            add(PASS, f"Track {track} ownership", "only this track's files")
        if shared:
            add(WARN, "Shared files", "group should know: " + ", ".join(f"`{f}`" for f in shared))
    else:
        add(WARN, "Track", f"branch `{branch}` isn't `track-N/...` — ownership not checked")

    contracts = sorted(f for f in files if re.search(CONTRACTS, f) and files[f] == "M")
    if contracts:
        add(WARN, "Public contracts changed", ", ".join(f"`{f}`" for f in contracts)
            + " — other tracks call these; check signatures")

    # --- Schema
    edited = sorted(f for f, s in files.items() if f.startswith("migrations/") and f.endswith(".sql") and s in "MDR")
    new = sorted(f for f, s in files.items() if f.startswith("migrations/") and f.endswith(".sql") and s == "A")
    if edited:
        add(FAIL, "Migrations", "existing migration edited/removed: " + ", ".join(f"`{f}`" for f in edited)
            + " — add a NEW migration instead")
    elif new:
        add(WARN, "Migrations", "new migration(s): " + ", ".join(f"`{f}`" for f in new) + " — schema change, group must agree")
    else:
        add(PASS, "Migrations", "no schema change")

    # --- Money as floats
    float_lines = [l[1:].strip() for l in git("diff", "-U0", f"{base}...{head}", "--", "src").splitlines()
                   if l.startswith("+") and not l.startswith("+++") and FLOAT.search(l)
                   and not l[1:].lstrip().startswith("//")]
    if float_lines:
        add(FAIL, "Money types", "f32/f64 added in src/ — money must be `Decimal`: `" + float_lines[0][:80] + "`")
    else:
        add(PASS, "Money types", "no floats added")

    # --- Progress file
    if track:
        updated = any(f.startswith(f"docs/progress/track-{track}") for f in files)
        add(PASS if updated else WARN, "Progress file",
            "updated" if updated else f"`docs/progress/track-{track}-*.md` not updated (tick TODO, update log, prompt log)")

    print("### 🤖 Automatic PR checks")
    print()
    print("| | Check | Result |")
    print("|---|---|---|")
    print("\n".join(rows))
    print()
    print("_❌ = must fix · ⚠️ = reviewer should look · Still review the logic yourself._")
    sys.exit(1 if hard_fail else 0)


if __name__ == "__main__":
    main()
