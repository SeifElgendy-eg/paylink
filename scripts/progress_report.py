#!/usr/bin/env python3
"""Team progress dashboard, built from the 4 track files (docs/progress/).

Nobody maintains this by hand: each person ticks their own track file, and
progress.yml prints this report on every merge to main (Actions tab -> Progress).
Run locally: python3 scripts/progress_report.py
"""

import glob
import re

HARD_CASE = re.compile(r"^- \[( |x)\] \*\*#(\d)\*\*\s*(.*)")
CHECKBOX = re.compile(r"^- \[( |x)\] ")


def section(text, title):
    match = re.search(rf"^## {re.escape(title)}.*?\n(.*?)(?=^## |\Z)", text, re.S | re.M)
    return match.group(1) if match else ""


def short(text, limit=70):
    text = re.sub(r"\s*\(`[^`]*`\)", "", text)  # drop "(`tests/...`)" file hints
    if len(text) > limit:
        text = text[:limit].rsplit(" ", 1)[0] + "…"
    if text.count("`") % 2:
        text = text.replace("`", "")
    return text


def bar(done, total, width=10):
    filled = round(width * done / total) if total else 0
    return "█" * filled + "░" * (width - filled)


def main():
    rows, hard_cases, blockers = [], {}, []
    for path in sorted(glob.glob("docs/progress/track-*.md")):
        text = open(path, encoding="utf-8").read()
        name = re.search(r"^# (.+)$", text, re.M).group(1)
        boxes = [CHECKBOX.match(l).group(1) for l in section(text, "TODO").splitlines() if CHECKBOX.match(l)]
        done, total = boxes.count("x"), len(boxes)
        pct = round(100 * done / total) if total else 0
        updates = [l[2:] for l in section(text, "Update log").splitlines()
                   if l.startswith("- ") and not l.startswith("- _")]
        latest = updates[0] if updates else "_no updates yet_"
        rows.append(f"| {name} | {bar(done, total)} {pct}% ({done}/{total}) | {latest} |")

        for line in section(text, "TODO").splitlines():
            m = HARD_CASE.match(line)
            if m:
                hard_cases[int(m.group(2))] = (m.group(1) == "x", short(m.group(3)), name.split(" — ")[0])

        for line in section(text, "Blocked by").splitlines():
            if line.startswith("- ") and not line.startswith("- _") and "nothing blocks" not in line.lower():
                blockers.append(f"- **{name.split(' — ')[0]}:** {line[2:]}")

    print("## 📊 PayLink team progress")
    print()
    print("| Track | Done | Latest update |")
    print("|---|---|---|")
    print("\n".join(rows))
    print()
    done_hc = sum(1 for ok, _, _ in hard_cases.values() if ok)
    print(f"### Hard cases: {done_hc}/8")
    print()
    for n in range(1, 9):
        ok, text, owner = hard_cases.get(n, (False, "_not listed in any track file_", "?"))
        print(f"- {'✅' if ok else '⬜'} **#{n}** {text} — {owner}")
    print()
    print("### Blocked")
    print()
    print("\n".join(blockers) if blockers else "_nothing blocked_")


if __name__ == "__main__":
    main()
