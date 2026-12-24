#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""What the planted bugs of stack/ found when the Rattle compiler built them,
beside what the run before found.

    planted_count.py PARTS SUM [BEFORE]

PARTS   the folder with the file of each part (stack/controls.py --count)
SUM     where the sum of the parts is written, for the next run to compare with
BEFORE  the sum that the run before wrote, if there is one

A control whose test does not pass with Rattle even without the bug is not
judged, and fails nothing (stack/controls.py). So nothing else would show that
more of them are left out than yesterday: this prints the numbers of both runs
and the names that came and went, as Markdown for the summary of the run, and
ends with 1 when more controls are not judged than in the run before.

When a part is missing the sum would be too small. Then it is not written,
nothing is compared, and the answer is 1.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

ROWS = (("caught", "caught"), ("not_caught", "not caught"), ("not_judged", "not judged"))


def total(parts: list[dict]) -> dict | None:
    """The sum of the parts, or None unless each part of the run is there once."""
    if not parts or sorted(p["part"] for p in parts) != list(range(1, parts[0]["parts"] + 1)) \
            or any(p["parts"] != parts[0]["parts"] for p in parts):
        return None
    return {"caught": sum(p["caught"] for p in parts), "not_caught": sum(p["not_caught"] for p in parts),
            "not_judged": sorted(name for p in parts for name in p["not_judged"])}


def number(found: dict, key: str) -> int:
    return len(found[key]) if key == "not_judged" else found[key]


def rose(now: dict, before: dict | None) -> bool:
    return before is not None and number(now, "not_judged") > number(before, "not_judged")


def named(title: str, names: list[str]) -> list[str]:
    return ["", f"{title} ({len(names)}):", "", *("    " + name for name in names)] if names else []


def summary(now: dict, before: dict | None) -> str:
    lines = ["### Planted bugs of stack/, built with Rattle", "",
             "| | this run | the run before |", "|---|---|---|"]
    lines += [f"| {words} | {number(now, key)} | {'' if before is None else number(before, key)} |" for key, words in ROWS]
    if before is None:
        lines += ["", "No run before this one left its numbers, so there is nothing to compare with."]
    else:
        lines += named("Not judged now, and not in that list in the run before", sorted(set(now["not_judged"]) - set(before["not_judged"])))
        lines += named("No longer in the list of those not judged", sorted(set(before["not_judged"]) - set(now["not_judged"])))
    if rose(now, before):
        lines += ["", "More controls are not judged than in the run before, so this run is red. A control is not judged "
                  "when `stack/rattle.sh` lists its test as one that does not pass with Rattle."]
    return "\n".join(lines) + "\n"


def main(argv: list[str]) -> int:
    if len(argv) not in (3, 4):
        sys.exit(__doc__)
    now = total([json.loads(path.read_text(encoding="utf-8")) for path in sorted(Path(argv[1]).glob("*.json"))])
    if now is None:
        print("### Planted bugs of stack/, built with Rattle\n\nNot every part left its numbers, so there is no sum of this run.")
        return 1
    before = Path(argv[3]) if len(argv) == 4 else None
    before = json.loads(before.read_text(encoding="utf-8")) if before is not None and before.is_file() else None
    Path(argv[2]).write_text(json.dumps(now, indent=1), encoding="utf-8")
    print(summary(now, before), end="")
    return 1 if rose(now, before) else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
