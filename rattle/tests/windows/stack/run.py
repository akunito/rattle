# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""run.py [--jobs N] FOLDER [KNOWN]: runs, on a Windows machine, the tests that build.py built into FOLDER, each in a process of its own,
in the folder stack/ as rattle.sh runs them, with an empty folder as its temporary one, and at most LIMIT seconds.

KNOWN (default: known.txt beside this file) lists what does not work on Windows yet. It has to stay true in both directions: what fails
and is not listed is an error, and what is listed and works is an error, so that whoever fixes it also deletes its line. The exit
status is 0 only if both hold. FOLDER/known_everywhere.txt has the lists of stack/rattle.sh. What they name may fail here too; whether they
are still true is for rattle.sh to say, so a line of theirs that works here is no error, and one that KNOWN repeats is.
"""
import argparse, concurrent.futures, json, os, subprocess, sys, tempfile
from pathlib import Path

# How a Windows process that Rattle built ends (../programs/differences.py): `ud2` for a panic, `int3` for a full stack or heap.
PANICKED, FULL = 0xC000001D, 0x80000003
PASSED = 50
# Only for a test that hangs. The baseline generator's code is slow here: the longest test, of http3, took 158 seconds.
LIMIT = 300
STACK = Path(__file__).resolve().parents[4] / "stack"
SAID = {PANICKED: "panicked", FULL: "ran out of room", 51: "returned an error", 0xC0000005: "read or wrote memory that isn't its own"}


def run_test(folder, name, line):
    """The test's path, and why it failed (or None)."""
    number, path, *rest = line.split(" ")
    expected, *text = rest or [""]
    if expected == "ignored":
        return path, None
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as scratch:
        environment = {**os.environ, "TMP": scratch, "TEMP": scratch, "TMPDIR": scratch}
        try:
            done = subprocess.run([str(folder / f"{name}_tests.exe"), number], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, timeout=LIMIT, env=environment, cwd=STACK)
        except subprocess.TimeoutExpired:
            return path, "timed out"
    status = done.returncode & 0xFFFFFFFF
    if expected == "panics" and status == PANICKED:
        wanted = bytes.fromhex(text[0]) if text else b""
        return path, None if wanted in done.stdout else "panicked with another message"
    if status == PASSED and expected != "panics":
        return path, None
    said = done.stdout.decode("utf-8", "replace").strip().splitlines()
    return path, f"{SAID.get(status, f'status {status:#x}')}{': ' + ' / '.join(said[:3])[:300] if said else ''}"


def known_lines(file):
    known = {}
    for line in file.read_text(encoding="utf-8").splitlines():
        if line and not line.startswith("#"):
            what, _, why = line.partition("|")
            known[what] = why
    return known


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("folder", type=Path)
    parser.add_argument("known", type=Path, nargs="?", default=Path(__file__).with_name("known.txt"))
    options = parser.parse_args()
    folder = options.folder.resolve()
    built = json.loads((folder / "built.json").read_text(encoding="utf-8"))
    known, everywhere = known_lines(options.known), known_lines(folder / "known_everywhere.txt")

    worked, failed = set(), {}
    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        for name, state in built.items():
            for what in ("library", "program", "tests"):
                if state.get(what) == "ok":
                    worked.add(f"{name} {what}")
                elif what in state and not state[what].startswith("not built"):
                    failed[f"{name} {what}"] = state[what]
            if state.get("tests") != "ok":
                continue
            lines = (folder / f"{name}.list").read_text(encoding="utf-8").splitlines()
            results = list(pool.map(lambda line: run_test(folder, name, line), lines))
            for path, why in results:
                worked.add(path) if why is None else failed.update({path: why})
            print(f"{name}: {sum(why is None for _, why in results)} of {len(results)} passed", flush=True)

    problems = [f"{what} fails and is not listed: {why}" for what, why in failed.items() if what not in known and what not in everywhere]
    problems += [f"{what} works now: delete its line ({known[what]})" for what in known if what in worked]
    problems += [f"{what} is listed, and there is no such thing" for what in known if what not in worked and what not in failed
                 and what.split("::")[0].split(" ")[0] in built]
    problems += [f"{what} is listed in stack/rattle.sh too: delete its line here" for what in known if what in everywhere]
    for problem in problems:
        print("ERROR:", problem)
    print(f"{len(worked)} worked, {len(failed)} failed, {len(problems)} problems")
    sys.exit(1 if problems else 0)


main()
