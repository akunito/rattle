#!/usr/bin/env python3
"""Check FORK-CHANGES.yaml against the real diff from upstream.

Every upstream file this fork edits or deletes must have an entry under
`files:` in FORK-CHANGES.yaml (one line of JSON each), and every entry must
name such a file. A rename counts as a
delete of the upstream name (the new name is a file the fork adds, which
needs no entry). Each entry needs a reason (`why`), and its `change` must match the
diff: `edited` for a changed file, `deleted` or `renamed to ...` for one
that is gone.

A file may have several rows, one reason each. A pull request that edits an
upstream file again adds a row of its own and leaves the rows that are there
alone: two pull requests that rewrite one row's `why` conflict, two that
each add a row do not. A row that repeats a reason an earlier row of the same file
gives (a `why` is split at "; ") is refused, and so are rows of one file
that disagree on `change`. --tidy leaves each reason where it was said
first; land-pr.sh runs it after a merge kept both sides' rows.

Usage: fork_changes.py UPSTREAM_REV (for example FETCH_HEAD after
`git fetch https://github.com/anthropics/rattle.git main`).
       fork_changes.py --tidy
"""
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LIST = "FORK-CHANGES.yaml"


def changed_files(upstream, cwd=ROOT):
    """Upstream paths the fork changed, each with M, T or D."""
    out = subprocess.run(
        ["git", "diff", "--name-status", "-z", "--no-renames", "--diff-filter=MDT", f"{upstream}...HEAD"],
        cwd=cwd, check=True, capture_output=True).stdout.decode()
    fields = [f for f in out.split("\0") if f]
    return {fields[i + 1]: fields[i] for i in range(0, len(fields), 2)}


def entries(text):
    """Every row under `files:` in file order: (line number from 0, path, change, why)."""
    out, inside = [], False
    for number, line in enumerate(text.splitlines()):
        if line and not line[0].isspace() and not line.startswith("#"):
            inside = line.rstrip() == "files:"
            continue
        if inside and line.strip().startswith("- {"):
            entry = json.loads(line.strip()[2:])
            out.append((number, entry["path"], entry.get("change", "").strip(), entry.get("why", "").strip()))
    return out


def rows(text):
    """The entries under `files:`: path -> (change, every reason joined by "; ")."""
    out = {}
    for _, path, change, why in entries(text):
        if path in out:
            before = out[path][1]
            why = "; ".join(x for x in (before, why) if x)
        out[path] = (change, why)
    return out


def parts(why):
    """The reasons in one `why`, in order: it is split at "; "."""
    return [part.strip() for part in why.split("; ") if part.strip()]


def said_before(text):
    """{line number: reasons of that row which an earlier row of the same file already gives}."""
    seen, out = {}, {}
    for number, path, _, why in entries(text):
        mine = seen.setdefault(path, set())
        again = [part for part in parts(why) if part in mine]
        if again:
            out[number] = again
        mine.update(parts(why))
    return out


def row_problems(text):
    """What is wrong among the rows themselves, whatever the diff says."""
    out = []
    again = said_before(text)
    change_of = {}
    for number, path, change, _ in entries(text):
        if number in again:
            out.append(f"{path} has a row (line {number + 1}) that repeats a reason an earlier row of it "
                       f"gives ({again[number][0][:60]!r}): say each reason once (fork_changes.py --tidy)")
        if change_of.setdefault(path, change) != change:
            out.append(f"{path} has rows that disagree on its change: {change_of[path]!r} and {change!r}")
    return out


def tidy(text):
    """The same text with each reason of a file said once: a repeated reason
    leaves the later row, and a row left with no reason goes."""
    again = said_before(text)
    out = []
    for number, line in enumerate(text.splitlines(keepends=True)):
        if number not in again:
            out.append(line)
            continue
        entry = json.loads(line.strip()[2:])
        left = [part for part in parts(entry.get("why", "")) if part not in again[number]]
        if left:
            entry["why"] = "; ".join(left)
            out.append("  - " + json.dumps(entry, ensure_ascii=False) + "\n")
    return "".join(out)


def problems(changed, listed):
    """Each way the list disagrees with the diff, as one message per problem."""
    out = []
    for path in sorted(changed.keys() - listed.keys()):
        out.append(f"{path} differs from upstream but has no row")
    for path in sorted(listed.keys() - changed.keys()):
        out.append(f"{path} has a row but no longer differs from upstream: remove the row")
    for path in sorted(changed.keys() & listed.keys()):
        change, why = listed[path]
        if not why:
            out.append(f"{path} has no reason in its why")
        gone = changed[path] == "D"
        if gone and not re.match(r"(deleted|renamed to)\b", change):
            out.append(f"{path} is gone from the fork, so its change must be 'deleted' or 'renamed to ...', not {change!r}")
        if not gone and change != "edited":
            out.append(f"{path} is changed, so its change must be 'edited', not {change!r}")
    return out


def main(argv):
    if len(argv) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    text = (ROOT / LIST).read_text(encoding="utf-8")
    if argv[0] == "--tidy":
        after = tidy(text)
        (ROOT / LIST).write_text(after, encoding="utf-8")
        print(f"fork-changes: removed {len(text.splitlines()) - len(after.splitlines())} rows that only repeated a reason")
        return 0
    changed = changed_files(argv[0])
    listed = rows(text)
    found = row_problems(text) + problems(changed, listed)
    for message in found:
        print(f"::error file={LIST}::{message}")
    print(f"fork-changes: {len(changed)} upstream files changed, {len(listed)} rows")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
