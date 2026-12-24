# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Running Bazel, and reading the logs of its tests.

Owns: every start of `bazel`, and the names of the test targets.
Never: packages built without Bazel (building).
"""

import os
import re
import subprocess
import sys
from pathlib import Path

from . import safe_files, system_programs

# test: run a crate's tests, the way `cargo test` does. Rattle's one way to run
# them is the Bazel rule `rattle_test` (rattle/bazel/rules.bzl), so this finds
# the `rattle_test` targets of the Bazel module that you are in and hands them to
# `bazel test`. It adds no way to run a test, and no way to prove one.

_RATTLE_TEST_KIND = "_crate_test"  # the rule that `rattle_test` declares
_PASSED_LINE = re.compile(r"(\d+) passed, (\d+) failed")  # rattle/bazel/run_tests.sh
_IGNORED_LINE = re.compile(r"ignored ")


def run_bazel(args, cwd, capture=False):
    """Run Bazel (the program in $BAZEL, else `bazel`); return (status, stdout).

    Output goes to the terminal unless `capture` is set. Bazelisk installed as `bazel` is the
    way that rattle/README.md asks for."""
    named = os.environ.get("BAZEL") or "bazel"
    if os.path.dirname(named):
        program = os.path.abspath(named)  # from this folder, as a shell takes it, not from `cwd`
    else:
        program = system_programs.program_on_path(named)
    try:
        if program is None:
            raise FileNotFoundError(named)
        done = subprocess.run([program] + list(args), cwd=str(cwd), check=False,
                              stdout=subprocess.PIPE if capture else None,
                              stderr=subprocess.PIPE if capture else None,
                              text=True, encoding="utf-8", errors="replace")
    except FileNotFoundError:
        safe_files.die("%s is not installed; `cargo rattle test` runs Bazel (see rattle/README.md)" % named)
    if capture and done.returncode != 0:
        sys.stderr.write(done.stderr or "")
    return done.returncode, done.stdout or ""


def bazel_module_root(start):
    """The nearest folder at or above `start` that has a MODULE.bazel, or None."""
    for folder in [start] + list(start.parents):
        if (folder / "MODULE.bazel").is_file():
            return folder
    return None


def find_test_targets(root):
    """The labels of the `rattle_test` targets of a module, as `bazel test //...` would pick
    them: those tagged `manual` are left out."""
    query = 'kind("%s", //...) except attr(tags, "manual", //...)' % _RATTLE_TEST_KIND
    status, out = run_bazel(["query", "--output=label", query], root, capture=True)
    if status != 0:
        safe_files.die("`bazel query` failed (status %d), so the tests could not be listed" % status)
    return sorted(line.strip() for line in out.splitlines() if line.strip())


def test_log_path(testlogs, label):
    """Where Bazel keeps the log of a test target, or None for a label it cannot place."""
    if not label.startswith(("//", "@")) or ":" not in label:
        return None
    repository, _, rest = label.partition("//")
    package, _, name = rest.partition(":")
    folder = Path(testlogs)
    if repository:
        folder = folder / "external" / repository.lstrip("@")
    return folder / package / name / "test.log"


def read_test_log(path):
    """(passed, failed, ignored) from a log of rattle/bazel/run_tests.sh, or None if the log
    has no summary line (the target did not run, or did not finish)."""
    try:
        lines = Path(path).read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return None
    counts = None
    ignored = 0
    for line in lines:
        found = _PASSED_LINE.fullmatch(line.strip())
        if found:
            counts = (int(found.group(1)), int(found.group(2)))
        elif _IGNORED_LINE.match(line):
            ignored += 1
    return None if counts is None else counts + (ignored,)


_TEST_RUN_SECONDS = 600
_TEST_ATTRIBUTE = re.compile(r"\s*#\[\s*test\s*\]")
