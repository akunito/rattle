#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Negative controls for stack/: each plants one bug a real change could
make, in a copy of stack/, and requires that exactly the named test fails.

A control passes only when the crate still builds and the named test is
reported FAILED by the test runner. A build error, a different failing test
or no failure at all fails the control. The checkout is never touched.

    stack/controls.py            # every control
    stack/controls.py http json  # only those crates' controls
    stack/controls.py --shard 2/3  # the second of three parts, which together are all
    stack/controls.py --list ws  # names the controls, one on each line, and runs none
    stack/controls.py --count FILE  # also writes what the run found into FILE, as JSON

A control rebuilds only the crates its change can reach. The clean crates
are built once, and each control takes them from there (test.sh explains how).

STACK_COMPILER is the compiler: "rustc" (as when it is not set), which test.sh
runs, or the folder of a package of the Rattle compiler, which rattle.sh runs.
rattle.sh has no clean build to start from yet, so it builds every crate again
for each control. A control whose test does not pass with Rattle even without
the bug (rattle.sh lists those tests, each with its reason) cannot be judged
there: it is reported as "skip" and counted apart, and it fails nothing.

The controls of a crate are in a file of its own, stack/CRATE/controls.py, and
this file only runs them.

Several controls run side by side, each in a copy of its own: one for each
processor, at most 8, or as many as STACK_JOBS says. The report keeps the
order of the list.
"""
import ast
import concurrent.futures
import glob
import json
import os
import posixpath
import queue
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

STACK = os.path.dirname(os.path.abspath(__file__))


def literal(node, names, where):
    """The value of a text, of a tuple or list of values, of a `+` of two, or of a name given above it."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    if isinstance(node, (ast.Tuple, ast.List)):
        values = [literal(item, names, where) for item in node.elts]
        return tuple(values) if isinstance(node, ast.Tuple) else values
    if isinstance(node, ast.Name) and node.id in names:
        return names[node.id]
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        left, right = literal(node.left, names, where), literal(node.right, names, where)
        if type(left) is type(right):
            return left + right
    raise ValueError(f"{where}:{node.lineno}: a file of controls holds only texts, tuples, lists, + and names given above")


def controls_in(source, crate):
    """({name: value}, the controls) that the text of stack/CRATE/controls.py gives. It is read, never run, so a
    crate's file cannot change how the controls run. A path there starts in the crate's folder; here in stack/."""
    where = f"stack/{crate}/controls.py"
    names = {}
    for at, node in enumerate(ast.parse(source, where).body):
        if at == 0 and isinstance(node, ast.Expr) and isinstance(node.value, ast.Constant):
            continue  # what the file says about itself
        if not (isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name)):
            raise ValueError(f"{where}:{node.lineno}: a file of controls holds only NAME = VALUE")
        if node.targets[0].id in names:
            raise ValueError(f"{where}:{node.lineno}: {node.targets[0].id} is given twice")
        names[node.targets[0].id] = literal(node.value, names, where)
    rows = names.pop("CONTROLS", None)
    if not isinstance(rows, list):
        raise ValueError(f"{where}: no list CONTROLS")
    controls = []
    for row in rows:
        tests = row[3:] if isinstance(row, tuple) and len(row) == 4 else ()
        named = tests[0] if tests and isinstance(tests[0], tuple) else tests
        if not named or not all(isinstance(text, str) for text in row[:3] + named):
            raise ValueError(f"{where}: not (file, text, replacement, test or tuple of tests): {row!r:.200}")
        path = posixpath.normpath(posixpath.join(crate, row[0]))
        if path.startswith(("../", "/")) or "/" not in path:
            raise ValueError(f"{where}: {row[0]} is not a file of a crate in stack/")
        controls.append((crate, path) + row[1:])
    return names, controls


def load(stack):
    """({crate: its constants}, every control): from the file controls.py in each crate's folder."""
    constants, controls = {}, []
    for crate in sorted(os.listdir(stack)):
        path = os.path.join(stack, crate, "controls.py")
        if os.path.isfile(path):
            with open(path, encoding="utf-8") as f:
                constants[crate], rows = controls_in(f.read(), crate)
            controls += rows
    return constants, controls


# (crate folder, file, exact text, replacement, the test that must fail or a tuple of them)
CONSTANTS, CONTROLS = load(STACK)
# The tests of tls that talk to a real `openssl`: tls's file says what they are.
LIVE_CLIENT = CONSTANTS.get("tls", {}).get("LIVE_CLIENT", ())
LIVE_SERVER = CONSTANTS.get("tls", {}).get("LIVE_SERVER", ())


def tests_of(control):
    """The tests that a control may make fail: one name, or a tuple of names where
    the tests of two modules watch the same behavior."""
    names = (control[4],) if isinstance(control[4], str) else control[4]
    return tuple(name.removeprefix("?") for name in names)


def must_fail(control):
    """The tests of a control that must fail every time. A name written "?name" may
    pass now and then, where the broken code still wins a race on a busy runner;
    at least one name of a control has no "?"."""
    names = (control[4],) if isinstance(control[4], str) else control[4]
    return [name for name in names if not name.startswith("?")]


def as_named(control, failed):
    """True when every test that must fail did, and none failed that is not named."""
    must = must_fail(control)
    return bool(must) and set(must) <= set(failed) <= set(tests_of(control))


def openssl_is_usable():
    """Whether the live tests run here: the rule of `usable` in tls/src/connection_openssl.rs, where a CI that
    cannot run them fails."""
    if os.environ.get("CI") is not None:
        return True
    try:
        version = subprocess.run(["openssl", "version"], capture_output=True, text=True).stdout
    except OSError:
        return False
    return version.startswith(("OpenSSL 3.", "OpenSSL 4."))


def without_live(control):
    """CONTROL without the live tests, for a machine that skips them. The other names keep their "?"."""
    names = (control[4],) if isinstance(control[4], str) else control[4]
    return control[:4] + (tuple(name for name in names if name.removeprefix("?") not in LIVE_CLIENT + LIVE_SERVER),)


# How a test is named in its crate: (its module, where each module has its own tests; the name that a control gives it).
TEST = r"(\w+::)?(?:\w+_)?tests::(\w+(?:::\w+)*)"
# The same for a live OpenSSL test, which is in a module of its own.
LIVE = r"(\w+_openssl::)(\w+)"


def failures(log, tests):
    """The (module, test) pairs that LOG reports as failed. The live OpenSSL tests are in modules of their own
    and count only where TESTS names them."""
    failed = re.findall(r"^%s --- FAILED$" % TEST, log, re.M)
    live = re.findall(r"^%s --- FAILED$" % LIVE, log, re.M)
    if any(name in tests for name in LIVE_CLIENT + LIVE_SERVER):
        return failed + [(module, name) for module, name in live if name in LIVE_CLIENT + LIVE_SERVER]
    return failed + [(module, name) for module, name in live if name in tests]


# What one program of a control's tests may hold in memory, and how long the
# tests may take. A bug can take a limit away, and then a test fills the memory:
# a CI machine has 16 GB for four controls, and when that is gone the machine
# stops answering and its log is lost, so nobody learns which bug it was.
MOST_MEMORY = 3 << 30
MOST_SECONDS = 600


class TooMuchMemory(Exception):
    pass


def largest_in(group):
    """The most memory that one process of a process group holds, in bytes."""
    listed = subprocess.run(["ps", "-axo", "pgid=,rss="], capture_output=True, text=True).stdout
    rows = [line.split() for line in listed.splitlines()]
    return max([int(rss) * 1024 for pgid, rss in rows if int(pgid) == group], default=0)


def output_of(command, env, most_memory=MOST_MEMORY, most_seconds=MOST_SECONDS):
    """What a command prints. It is stopped, with every program it started,
    when one of them takes too much memory or the whole takes too long."""
    started = time.monotonic()
    process = subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               text=True, start_new_session=True)
    try:
        while True:
            try:
                out, err = process.communicate(timeout=0.25)
                return out + err
            except subprocess.TimeoutExpired:
                if largest_in(process.pid) > most_memory:
                    raise TooMuchMemory() from None
                if time.monotonic() - started > most_seconds:
                    raise
    finally:
        if process.returncode is None:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.communicate()


class Rustc:
    """Builds and tests with rustc, by test.sh."""

    def command(self, work, crate):
        return [os.path.join(work, "test.sh"), crate]

    def prepare(self, work):
        """What a copy of stack/ needs beside it."""

    def build_clean(self, work, clean):
        """Builds the clean libraries into the folder CLEAN; what went wrong, or None."""
        build = subprocess.run([os.path.join(work, "test.sh")], capture_output=True, text=True,
                               env=dict(os.environ, STACK_OUT=clean, STACK_BUILD_ONLY="1"))
        return build.stdout + build.stderr if build.returncode else None

    def log(self, said):
        """What the script said, in the words of test.sh."""
        return said

    def left_out(self, out, names):
        """Those of the tests NAMES that do not pass with this compiler without a bug either: none, since
        test.sh fails for every test that does not pass."""
        return []


class Rattle:
    """Builds and tests with the Rattle compiler of a package, by rattle.sh."""

    def __init__(self, package):
        self.package = package

    def command(self, work, crate):
        return [os.path.join(work, "rattle.sh"), self.package, crate]

    def prepare(self, work):
        harness = os.path.join("rattle", "bazel", "harness")
        shutil.copytree(os.path.join(os.path.dirname(STACK), harness), os.path.join(os.path.dirname(work), harness))

    def build_clean(self, work, clean):
        return None

    def log(self, said):
        # rattle.sh names a test with its crate in front, and says nothing of one that is listed there as failing.
        said = re.sub(r"^ERROR: \w+::(\S+) fails and is not listed\b.*$", r"\1 --- FAILED", said, flags=re.M)
        return re.sub(r"^rattle\.sh: everything is as listed\b", "test result: ok", said, flags=re.M)

    def left_out(self, out, names):
        """Those of the tests NAMES that rattle.sh did not write down as passed in its folder OUT: a test that
        is listed there as failing, one that is not in the build with Rattle, or one of a crate whose tests are
        listed as not building. rattle.sh fails for every other test that does not pass."""
        passed = set()
        for results in glob.glob(os.path.join(out, "log", "*.results")):
            with open(results, encoding="utf-8") as f:
                for found in re.findall(r"^ok \w+::(?:%s|%s)$" % (TEST, LIVE), f.read(), re.M):
                    passed.add(found[1] or found[3])
        return [name for name in names if name not in passed]


def compiler_of(setting):
    """The compiler that STACK_COMPILER names, or None when it is neither rustc nor a package."""
    if setting in ("", "rustc"):
        return Rustc()
    package = os.path.abspath(setting)
    if os.access(os.path.join(package, "rattle"), os.X_OK) and os.path.isfile(os.path.join(package, "std", "std.rti")):
        return Rattle(package)
    return None


class NotJudged(str):
    """Why a control could not be judged with this compiler. It is neither caught nor a failure."""


def run(control, work, clean, compiler=Rustc()):
    crate, path, old, new = control[:4]
    tests = tests_of(control)
    source = os.path.join(work, path)
    with open(source) as f:
        text = f.read()
    if text.count(old) != 1:
        return "errored: the text to change is not in %s exactly once" % path
    with open(source, "w") as f:
        f.write(text.replace(old, new))
    out = os.path.join(work, ".out")
    shutil.rmtree(out, ignore_errors=True)
    try:
        for last in (False, True):
            try:
                log = compiler.log(output_of(
                    compiler.command(work, crate),
                    dict(os.environ, STACK_OUT=out, STACK_REUSE=clean, STACK_DIRTY=path.split("/")[0])))
                break
            except TooMuchMemory:
                return "errored: a program of the tests took more than %d GB of memory" % (MOST_MEMORY >> 30)
            except subprocess.TimeoutExpired:
                # One more try, for a busy runner; then it counts as a failure, and the other controls still run.
                if last:
                    return "errored: the tests took more than %d seconds, twice" % MOST_SECONDS
    finally:
        with open(source, "w") as f:
            f.write(text)
    reported = failures(log, tests)
    if not reported and "test result:" not in log:
        return "errored: did not build\n" + log[-2000:]
    # Where each module has its own tests, those of the changed module count:
    # what is built on it may fail too. A named test counts wherever it
    # lives (a change in lib.rs can be caught by a module's tests).
    own = os.path.splitext(os.path.basename(path))[0] + "::"
    failed = [name for module, name in reported if module in ("", own) or name in tests]
    if set(failed) <= set(tests):
        # A test that fails with this compiler whatever the code is cannot show the bug.
        left = compiler.left_out(out, [name for name in must_fail(control) if name not in failed])
        if left:
            return NotJudged("not judged: %s does not pass with this compiler without the bug either" % ", ".join(left))
    if not reported:
        return "undetected: every test passed"
    if not as_named(control, failed):
        return "errored: wanted only %s to fail, got %s%s" % (", ".join(tests), failed, why(log, set(failed) - set(tests)))
    return None


def why(log, names):
    """What each of the tests NAMES said when it failed, so that one that fails
    only now and then can be understood from the log of the run it failed in."""
    said = re.findall(r"^---- (?:\w+::)?(?:\w+_)?tests::(\w+(?:::\w+)*) stdout ----\n(.*?)(?=^---- |^failures:$|\Z)", log, re.M | re.S)
    return "".join("\n%s said:\n%s" % (name, text.strip()[:2000]) for name, text in said if name in names)


IGNORED = {
    # The last two have their control in what every other system builds.
    "darwin": {"an_answer_sent_before_the_body_was_read_still_counts", "a_window_that_cannot_open_is_an_error",
               "a_picture_that_cannot_be_taken_is_an_error", "an_offscreen_app_that_cannot_open_is_an_error"},
    # Tests of code that only macOS builds, and of shells that Linux may lack.
    "linux": {"webview::a_window_off_the_main_thread_is_refused_and_its_answers_are_dropped",
              "webview::a_picture_with_no_pixels_or_too_many_is_refused",
              "webview::a_window_has_a_finite_size_and_place",
              "platform::without_a_reason_in_info_plist_nothing_is_asked", "zsh_is_asked_for_the_right_words"},
}


def report(verdicts, part=1, parts=1):
    """Prints each (control, what run() said of it) as it comes, and the sum. What it found: how many were
    caught, how many were not, and the name of each one that could not be judged, which is neither."""
    caught = bad = 0
    skipped = []
    for control, problem in verdicts:
        mark = "ok  " if problem is None else "skip" if isinstance(problem, NotJudged) else "FAIL"
        name = "%s: %s -> %s" % (control[1], control[3].strip() or "(deleted)", ", ".join(tests_of(control)))
        print("%s %s" % (mark, name), flush=True)
        caught += mark == "ok  "
        bad += mark == "FAIL"
        if mark == "skip":
            skipped.append(name)
        if problem is not None:
            print("     " + problem)
    print("controls: %d of %d caught%s%s" % (caught, caught + bad, ", %d not judged" % len(skipped) if skipped else "",
                                             " (part %d of %d)" % (part, parts) if parts > 1 else ""))
    return {"part": part, "parts": parts, "caught": caught, "not_caught": bad, "not_judged": skipped}


def shard(controls, part, parts):
    """Part PART (counted from 1) of PARTS: every PARTS-th control, so that the
    parts are about equally slow, and each control is in exactly one of them."""
    return controls[part - 1::parts]


def main():
    args = sys.argv[1:]
    part, parts = 1, 1
    count = None
    if "--count" in args:
        at = args.index("--count")
        count = "".join(args[at + 1:at + 2])
        if not count:
            print("controls.py: --count wants the file to write", file=sys.stderr)
            return 2
        del args[at:at + 2]
    listing = "--list" in args
    if listing:
        args.remove("--list")
    if "--shard" in args:
        # A bad value stops the run: a part that is never run must not pass.
        at = args.index("--shard")
        found = re.fullmatch(r"([1-9][0-9]*)/([1-9][0-9]*)", "".join(args[at + 1:at + 2]))
        if not found or int(found[1]) > int(found[2]):
            print("controls.py: --shard wants PART/PARTS, as in 2/3", file=sys.stderr)
            return 2
        part, parts = int(found[1]), int(found[2])
        del args[at:at + 2]
    crates = {control[0] for control in CONTROLS}
    for crate in args:
        if crate not in crates:
            print(f"controls.py: unknown crate {crate!r}", file=sys.stderr)
            return 2
    wanted = set(args)
    controls = [c for c in CONTROLS if not wanted or c[0] in wanted]
    if listing:
        for control in controls:
            print(control)
        return 0
    compiler = compiler_of(os.environ.get("STACK_COMPILER", ""))
    if compiler is None:
        print("controls.py: STACK_COMPILER is rustc, or a folder with rattle and std/ in it", file=sys.stderr)
        return 2
    # (tests ignored on this system: see each test's cfg_attr; a control still runs
    # where only a "?name" is ignored, as its other tests watch it)
    controls = [c for c in controls if not IGNORED.get(sys.platform, set()).intersection(must_fail(c))]
    if not openssl_is_usable():
        live = [c for c in controls if set(tests_of(c)) & set(LIVE_CLIENT + LIVE_SERVER)]
        if live:
            print("controls.py: no OpenSSL 3 or 4 on the path: %d controls run without the live tests" % len(live))
        controls = [without_live(c) if c in live else c for c in controls]
    controls = shard(controls, part, parts)
    # (more than 8 at once could slow down the tests that watch a clock)
    jobs = int(os.environ.get("STACK_JOBS") or min(os.cpu_count() or 1, 8))
    copies = queue.SimpleQueue()

    def in_a_copy(control):
        work = copies.get()
        try:
            return run(control, work, clean, compiler)
        finally:
            copies.put(work)

    with tempfile.TemporaryDirectory() as tmp, concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        for job in range(jobs):
            work = os.path.join(tmp, str(job), "stack")
            shutil.copytree(STACK, work, ignore=shutil.ignore_patterns(".out"))
            compiler.prepare(work)
            copies.put(work)
        # The clean libraries, built once from the first copy.
        clean = os.path.join(tmp, "clean")
        problem = compiler.build_clean(work, clean)
        if problem is not None:
            print("controls.py: the clean code does not build\n" + problem[-2000:], file=sys.stderr)
            return 1
        found = report(zip(controls, pool.map(in_a_copy, controls)), part, parts)
    if count:
        with open(count, "w") as f:
            json.dump(found, f, indent=1)
    return 1 if found["not_caught"] else 0


if __name__ == "__main__":
    sys.exit(main())
