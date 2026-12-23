#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Which stack/ crates a pull request's negative controls cover, on how many runners, and which browser tests run.

A control plants a bug and needs the tests of one crate to catch it, so a
change can only break the controls of the crates it changes and of the crates
built on them (test.sh's CRATES lists each crate's dependencies).

So a pull request runs the controls of the changed crates and every crate that
depends on them, on one runner for every PER_PART of them (at least one).
A crate's own controls are in stack/CRATE/controls.py, which nothing is built
from: a change there adds that crate alone. When test.sh differs from BASE only
in its rows, the crates of those rows and their dependents join in. Any other
change to a shared file in stack/, such as stack/controls.py, which runs the
controls, runs everything, and so does every run on main. cargo-rattle/ and stack/README.md are read by no control.

The browser tests (stack_browser.py) follow the same rule: one runs when the
change reaches its own crate or a crate that it builds. They are found by what
they say, not listed, so a new one cannot be forgotten.

    git diff --name-only --no-renames BASE HEAD | stack_scope.py [--all] [--base BASE]
prints four lines for $GITHUB_OUTPUT:
    stack_crates=NAMES     space separated; empty means every crate
    stack_controls=true    false when no control is in scope (the tests still run)
    stack_parts=[1,2,...]  the matrix
    stack_browser=TESTS    space separated, below stack/; empty means none
"""
import importlib.util
import math
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# A part of 300 controls takes about 3 minutes, inside the job's timeout (#748).
PER_PART = 300
# Files outside stack/ that decide how the controls run: changing one runs them all.
RUNS_ALL = {".github/workflows/antt.yml", ".github/scripts/stack_scope.py", ".github/scripts/stack_browser.py"}
# In stack/, but no crate builds or reads them, so no control can notice them.
NO_CONTROL = ("stack/cargo-rattle/", "stack/README.md")
# What a test says when it opens Chrome: with stack/chrome.py, or with a finder of its own.
OPENS_BROWSER = re.compile(r"^from chrome import|^import chrome\b|\bbrowser\(\)", re.M)
# The controls of one crate. Its folder is the group.
OWN_CONTROLS = re.compile(r"stack/([\w-]+)/controls\.py")
CRATES_BLOCK = re.compile(r"^CRATES=\(\n(.*?)^\)", re.M | re.S)


def crates(test_sh):
    """{folder: {folders it depends on}} from test.sh's CRATES."""
    block = CRATES_BLOCK.search(test_sh)[1]
    rows = re.findall(r'^\s*"([\w-]+):(\w+):([\w,]*)"', block, re.M)
    folder_of = {name: folder for folder, name, _ in rows}
    return {folder: {folder_of[d] for d in deps.split(",") if d} for folder, _, deps in rows}


def counts(controls):
    """{crate folder: number of controls} from controls.py's CONTROLS rows."""
    out = {}
    for control in controls:
        out[control[0]] = out.get(control[0], 0) + 1
    return out


def load_controls(path):
    """The list CONTROLS of stack/controls.py, which gathers it from the files of the crates."""
    spec = importlib.util.spec_from_file_location("stack_controls", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.CONTROLS


def changed_crates(old, new):
    """The crates whose rows differ between two texts of test.sh; None when anything else in it does."""
    if CRATES_BLOCK.sub("", old, count=1) != CRATES_BLOCK.sub("", new, count=1):
        return None
    lines = [{line.strip() for line in CRATES_BLOCK.search(text)[1].splitlines()} for text in (old, new)]
    differ = lines[0] ^ lines[1]
    rows = [re.fullmatch(r'"([\w-]+):\w+:[\w,]*"', line) for line in differ if line and not line.startswith("#")]
    return {row[1] for row in rows} if all(rows) else None


def compare(base, files):
    """What the shared files changed since the commit `base`: {file: crates, or None for everything}."""
    name = "stack/test.sh"
    if name not in files:
        return {}
    try:
        old = subprocess.run(["git", "show", f"{base}:{name}"], cwd=ROOT, capture_output=True, check=True).stdout
        return {name: changed_crates(old.decode("utf-8"), (ROOT / name).read_text(encoding="utf-8"))}
    except Exception as e:  # a text that cannot be read or compared: run everything
        print(f"stack_scope.py: {name} cannot be compared with {base}: {e}", file=sys.stderr)
        return {name: None}


def scope(files, graph, shared=None):
    """The folders whose controls a change can break, or None for every crate.
    `shared` is what compare() found; without it a shared file runs everything."""
    shared = shared or {}
    changed, own = set(), set()
    for f in files:
        if f in RUNS_ALL:
            return None
        if not f.startswith("stack/") or f.startswith(NO_CONTROL):
            continue
        if shared.get(f) is not None:
            changed.update(shared[f])
            continue
        parts = f.split("/")
        if len(parts) < 3 or parts[1] not in graph:
            return None  # a shared file
        # Nothing is built from a crate's controls, so what is built on the crate does not change with them.
        (own if OWN_CONTROLS.fullmatch(f) else changed).add(parts[1])
    reach = set(changed)
    grew = True
    while grew:
        grew = False
        for folder, deps in graph.items():
            if folder not in reach and deps & reach:
                reach.add(folder)
                grew = True
    return reach | own


def parts(controls, per_part=PER_PART):
    """The matrix for this many controls: one part for every PER_PART, at least one."""
    return list(range(1, max(1, math.ceil(controls / per_part)) + 1))


def plan(files, graph, per_crate, everything=False, per_part=PER_PART, shared=None):
    """(crate names for controls.py, whether controls run, the parts matrix)."""
    reach = None if everything else scope(files, graph, shared)
    if reach is None:
        return [], True, parts(sum(per_crate.values()), per_part)
    wanted = sorted(f for f in reach if per_crate.get(f))
    if not wanted:
        return [], False, [1]
    return wanted, True, parts(sum(per_crate[f] for f in wanted), per_part)


def browser_tests(stack, graph):
    """{test, below stack/: the crates it runs}: its own, and each crate that a script beside it names."""
    out = {}
    for path in sorted(stack.rglob("test*.py")):
        if not OPENS_BROWSER.search(path.read_text(encoding="utf-8")):
            continue
        name = path.relative_to(stack).as_posix()
        # (not the crate's controls: they quote its code, and a word there may be a crate's name)
        beside = "\n".join(f.read_text(encoding="utf-8") for f in path.parent.glob("*.py") if f.name != "controls.py")
        out[name] = {name.split("/")[0]} | {word for word in re.findall(r"[\"']([\w-]+)[\"']", beside) if word in graph}
    return out


def browser_plan(files, graph, tests, everything=False, shared=None):
    """The browser tests that a change can break. None reads the controls or what runs them."""
    files = [f for f in files if f != "stack/controls.py" and not OWN_CONTROLS.fullmatch(f)]
    reach = None if everything else scope(files, graph, shared)
    return [name for name, uses in tests.items() if reach is None or uses & reach]


def main(argv):
    graph = crates((ROOT / "stack/test.sh").read_text(encoding="utf-8"))
    per_crate = counts(load_controls(ROOT / "stack/controls.py"))
    files = sys.stdin.read().split()
    shared = compare(argv[argv.index("--base") + 1], files) if "--base" in argv else None
    everything = "--all" in argv[1:]
    names, run, parts = plan(files, graph, per_crate, everything, shared=shared)
    browser = browser_plan(files, graph, browser_tests(ROOT / "stack", graph), everything, shared)
    print(f"stack_crates={' '.join(names)}")
    print(f"stack_controls={'true' if run else 'false'}")
    print(f"stack_parts=[{','.join(map(str, parts))}]")
    print(f"stack_browser={' '.join(browser)}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
