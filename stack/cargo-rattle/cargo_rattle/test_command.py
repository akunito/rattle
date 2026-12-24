# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle test`: the targets of a Bazel module, or the tests of a package.

Owns: which tests run, and the summary.
Never: running one test function (unit_tests) or one example (doc_tests).
"""

import argparse
import subprocess
import sys
from pathlib import Path

from . import (
    bazel,
    building,
    doc_tests,
    index_records,
    projects,
    safe_files,
    source_text,
    terminal,
    workspace,
)


def _test_scope(args, root):
    """The start of the labels that the selected members' targets have, as a tuple, or None
    for every target of the module. In a workspace (the folder that you are in is its root
    or a member) only the selected members' folders are run, as `cargo test` runs only
    those packages."""
    here = Path.cwd().resolve()
    found = workspace.locate(here)
    if found is None:
        workspace.check_standalone_selection(here, args)
        return None
    scope = []
    for member in workspace.select_members(found[0], found[1], args):
        try:
            below = member.folder.relative_to(root).as_posix()
        except ValueError:
            safe_files.die("the member %s is not inside the Bazel module at %s" % (index_records.q(member.path), root))
        scope += ["//:", "//"] if below == "." else ["//%s:" % below, "//%s/" % below]
    return tuple(scope)


def _test_packages(args):
    """The folders of the packages whose `tests/` to run: the selected members of a workspace, or
    the package that you are in. A program's list of packages has no crates, and no tests here."""
    here = Path.cwd().resolve()
    found = workspace.locate(here)
    if found is not None:
        folders = [m.folder for m in workspace.select_members(found[0], found[1], args)]
    else:
        package = projects.package_root(here)
        folders = [package] if package else []
    kept = []
    for folder in folders:
        manifest = safe_files.read_json(folder / safe_files.MANIFEST)
        if type(manifest) is dict and "crates" in manifest and (folder / "tests").is_dir():
            kept.append(folder)
    return kept


def _attribute_line(text):
    """The number of the first line with a `#[test]` outside of comments and strings, or None."""
    in_block = False
    for number, line in enumerate(text.splitlines(), 1):
        code, in_block = source_text._code_without_strings(line, in_block)
        if bazel._TEST_ATTRIBUTE.match(code):
            return number
    return None


def integration_jobs(args):
    """[(Build, [the crates of `tests/` to run])] for each package that has some. Nothing is built."""
    jobs, found = [], []
    for folder in _test_packages(args):
        options = argparse.Namespace(manifest_path=str(folder / safe_files.MANIFEST), compiler=args.compiler,
                                     offline=False)
        tests = sorted((c for c in projects.load_project(options).crates.values() if c.group == "test"),
                       key=lambda c: c.shown)
        found += [t.shown for t in tests]
        chosen = [t for t in tests if (not args.test or t.shown in args.test)
                  and (not args.filter or args.filter in t.shown)]
        for test in chosen:  # they would be built and never run, which looks like a pass
            for file, _, text in doc_tests.module_files(test.root):
                line = _attribute_line(text)
                if line is not None:
                    safe_files.die("%s:%d has a `#[test]` function, and a file of `tests/` is run as a whole "
                                   "program: call the checks from its `main`, which panics when one fails "
                                   "(only Bazel's `rattle_test` runs `#[test]` functions)" % (file, line))
        if chosen:
            jobs.append((building.Build(options, "test"), chosen))
    for wanted in args.test:
        if wanted not in found:
            safe_files.die("no test named `%s` in tests/ (found: %s)" % (wanted, ", ".join(found) or "none"))
    return jobs


def run_integration_tests(jobs, args):
    """Build every program of `tests/` that was chosen, then run each in its package's folder. It
    passes when it ends with status 0. Exit 101 when one does not build, or fails."""
    terminal._safe_streams()
    built = []
    for job, tests in jobs:
        for program in building.build_crates(job, [t.name for t in tests]):
            built.append((job, program))
        job.finish()
    shown = [t.root.relative_to(t.package.folder if len(jobs) == 1 else job.root).as_posix()
             for job, tests in jobs for t in tests]
    if args.no_run:
        for name, (_, program) in zip(shown, built):
            print("  Executable %s (%s)" % (name, program))
        return
    print("\nrunning %d integration test%s" % (len(built), "" if len(built) == 1 else "s"))
    failures = []
    for name, (job, program) in zip(shown, built):
        problem = _run_integration_test(program, job.project.folder)
        print("test %s ... %s" % (name, "ok" if problem is None else "FAILED"))
        if problem is not None:
            failures.append((name, problem))
    for name, problem in failures:
        print("\n---- %s ----\n%s" % (name, problem.rstrip()))
    print("\ntest result: %s. %d passed; %d failed" % ("FAILED" if failures else "ok",
                                                      len(built) - len(failures), len(failures)))
    if failures:
        sys.exit(terminal.FAILED)


def _run_integration_test(program, folder):
    """None when the program ends with status 0, else what it did and what it printed."""
    try:
        ran = subprocess.run([str(program)], cwd=folder, stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                             encoding="utf-8", errors="replace", timeout=bazel._TEST_RUN_SECONDS,
                             check=False)
    except subprocess.TimeoutExpired:
        return "the test ran for more than %d seconds" % bazel._TEST_RUN_SECONDS
    except OSError as e:
        return "the test could not be started: %s" % e
    if ran.returncode == 0:
        return None
    return "the test %s (%s)\n%s" % ("panicked" if ran.returncode in terminal._PANICKED else "ended",
                                     terminal.exit_text(ran.returncode), terminal._output_of(ran))


def cmd_test(args):
    """`cargo rattle test [FILTER] [--target LABEL] [--test NAME] [--no-run] [--doc]
    [-- BAZEL-ARGS]`."""
    if args.doc:
        return doc_tests.run_doc_command(args)
    jobs = [] if args.target else integration_jobs(args)  # refuse before anything runs
    root = None if args.test else bazel.bazel_module_root(Path.cwd().resolve())
    if root is None and jobs:
        run_integration_tests(jobs, args)
        if not args.test and not args.no_doc and not args.no_run:
            doc_tests.run_doc_command(args, only_if_package=True)
        return
    if root is None and args.test:
        safe_files.die("no test in tests/ matches %r" % args.filter)
    if root is None:
        safe_files.die("no MODULE.bazel in %s or above it: run this inside a Bazel module with Rattle "
                       "crates (the stack/ crates run with stack/rattle.sh instead)" % Path.cwd())
    scope = _test_scope(args, root)
    targets = list(args.target) or [
        label for label in bazel.find_test_targets(root)
        if scope is None or label.startswith(scope)]
    if args.filter:
        targets = [label for label in targets if args.filter in label]
    if not targets and jobs:
        run_integration_tests(jobs, args)
        if not args.no_doc and not args.no_run:
            doc_tests.run_doc_command(args, only_if_package=True)
        return
    if not targets:
        safe_files.die("no test target%s in %s; a crate has one when its BUILD.bazel calls `rattle_test`"
                       % (" matches %r" % args.filter if args.filter else "", root))
    extra = list(args.rest)
    if args.no_run:
        print("cargo rattle: building %d test target%s, not running them"
              % (len(targets), "" if len(targets) == 1 else "s"))
        status, _ = bazel.run_bazel(["build"] + extra + ["--"] + targets, root)
        if status != 0:
            sys.exit(terminal.FAILED)
        print("cargo rattle: built %d test target%s"
              % (len(targets), "" if len(targets) == 1 else "s"))
        if jobs:
            run_integration_tests(jobs, args)
        return
    print("cargo rattle: running %d test target%s: %s"
          % (len(targets), "" if len(targets) == 1 else "s", " ".join(targets)))
    status, _ = bazel.run_bazel(["test"] + extra + ["--"] + targets, root)
    passed = failed = ignored = 0
    missing = []
    if status in (0, 3):  # 3 is Bazel's status for a test that failed
        info_status, logs = bazel.run_bazel(["info", "bazel-testlogs"], root, capture=True)
        testlogs = logs.strip() if info_status == 0 else ""
        for label in targets:
            path = bazel.test_log_path(testlogs, label) if testlogs else None
            counts = bazel.read_test_log(path) if path else None
            if counts is None:
                missing.append(label)
            else:
                passed, failed, ignored = (passed + counts[0], failed + counts[1],
                                           ignored + counts[2])
    ok = status == 0
    print("\ntest result: %s. %d passed; %d failed; %d ignored; %d test target%s"
          % ("ok" if ok else "FAILED", passed, failed, ignored, len(targets),
             "" if len(targets) == 1 else "s"))
    if missing:
        print("cargo rattle: no test counts from %s (no test.log with a summary line)"
              % ", ".join(missing))
    if not ok:
        if status != 3:
            print("cargo rattle: bazel exited with status %d before the tests finished" % status,
                  file=sys.stderr)
        sys.exit(terminal.FAILED)
    if jobs:
        run_integration_tests(jobs, args)
    if not args.target and not args.no_doc:
        doc_tests.run_doc_command(args, only_if_package=True)
