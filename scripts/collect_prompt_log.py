#!/usr/bin/env python3
"""Copy every track's prompt-log rows into docs/prompt-log.md (the graded log).

Each person logs prompts in their own track file to avoid merge conflicts.
Run this once (e.g. before the final report), commit the result:
    python3 scripts/collect_prompt_log.py
Rows already in docs/prompt-log.md are skipped, so it's safe to run again.
"""

import glob
import re

TARGET = "docs/prompt-log.md"


def table_rows(text):
    match = re.search(r"^## Prompt log.*?\n(.*?)(?=^## |\Z)", text, re.S | re.M)
    body = match.group(1) if match else ""
    rows = []
    for line in body.splitlines():
        line = line.strip()
        if not line.startswith("|") or re.match(r"^\|\s*:?-", line) or line.startswith("| Date"):
            continue
        rows.append(line)
    return rows


def normalise(row):
    return re.sub(r"\s+", " ", row).strip()


def main():
    log = open(TARGET, encoding="utf-8").read()
    existing = {normalise(l) for l in log.splitlines() if l.startswith("|")}
    new_rows = []
    for path in sorted(glob.glob("docs/progress/track-*.md")):
        for row in table_rows(open(path, encoding="utf-8").read()):
            if normalise(row) not in existing:
                new_rows.append(row)
                existing.add(normalise(row))

    if new_rows:
        with open(TARGET, "a", encoding="utf-8") as f:
            if not log.endswith("\n"):
                f.write("\n")
            f.write("\n".join(new_rows) + "\n")

    total = sum(1 for l in open(TARGET, encoding="utf-8") if l.startswith("|")) - 2  # header + separator
    fixed = sum(1 for l in open(TARGET, encoding="utf-8")
                if l.startswith("|") and re.search(r"\*\*(Fixed|Rejected)", l))
    print(f"Added {len(new_rows)} row(s). prompt-log now has {total} entries, {fixed} fixed/rejected (need 5+).")


if __name__ == "__main__":
    main()
