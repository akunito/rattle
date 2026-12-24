#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Negative controls for stack/: each plants one bug a real change could
make, in a copy of stack/, and requires that exactly the named test fails.

A control passes only when the crate still builds and the named test is
reported FAILED by the test runner. A build error, a different failing test
or no failure at all fails the control. The checkout is never touched.

The named test must fail because it saw a wrong answer. Where the code it tests
panics first, that is a crash and fails the control, as any broken code can die;
a control whose bug is of that kind says so with "!" in front of the test's
name. A "?" there marks a test that may also pass, where the broken code still
wins a race. A test that fails without a word fails the control too.

    stack/controls.py            # every control
    stack/controls.py http json  # only those crates' controls
    stack/controls.py --shard 2/3  # the second of three parts, which together are all
    stack/controls.py --list ws  # names the controls, one on each line, and runs none

A control rebuilds only the crates its change can reach. The clean crates
are built once, and each control takes them from there (test.sh explains how).

STACK_COMPILER is the compiler: "rustc" (as when it is not set), which test.sh
runs, or the folder of a package of the Rattle compiler, which rattle.sh runs.
rattle.sh has no clean build to start from yet, so it builds every crate again
for each control.

The controls of a crate are in a file of its own, stack/CRATE/controls.py, and
this file only runs them.

Several controls run side by side, each in a copy of its own: one for each
processor, at most 8, or as many as STACK_JOBS says. The report keeps the
order of the list.
"""
import ast
import concurrent.futures
import os
import posixpath
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import time
import typing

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


def marks_of(control):
    """{test: its marks} for the tests that a control may make fail: one name, or a tuple of names where the tests
    of two modules watch the same behavior. A test marked "?" may pass now and then, where the broken code still
    wins a race on a busy runner. One marked "!" dies in the code that it tests, because the bug is of that kind (a
    bound that is gone, for example); without the mark that does not count, as any broken code can die."""
    names = (control[4],) if isinstance(control[4], str) else control[4]
    return {name.lstrip("?!"): name[:len(name) - len(name.lstrip("?!"))] for name in names}


def tests_of(control):
    """The tests that a control may make fail."""
    return tuple(marks_of(control))


def must_fail(control):
    """The tests of a control that must fail every time; every control has one."""
    return [name for name, marks in marks_of(control).items() if "?" not in marks]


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
    """CONTROL without the live tests, for a machine that skips them. The other names keep their marks."""
    return control[:4] + (tuple(marks + name for name, marks in marks_of(control).items()
                                if name not in LIVE_CLIENT + LIVE_SERVER),)


class Failed(typing.NamedTuple):
    """A test that failed."""
    path: str  # with every module, as the test program prints it
    said: str  # what it printed, its panic among it

    def split(self):
        """(the module it is in, its name as a control writes it): the name starts after the last test module."""
        *modules, name = self.path.split("::")
        for at in reversed(range(len(modules))):
            if modules[at] == "tests" or modules[at].endswith("_tests"):
                return "::".join(modules[:at]), "::".join(modules[at + 1:] + [name])
        return "::".join(modules), name

    def last_words(self):
        said = self.said.strip().splitlines()[-40:]
        return "\n%s said:\n%s" % (self.split()[1], "\n".join(said) or "(nothing)")

    def died_at(self, stack):
        """FILE:LINE where the code it tests panicked, or None where the test itself noticed something wrong."""
        if re.search(r"^note: (test did not panic as expected|panic did not contain expected string)", self.said, re.M):
            return None
        panics = re.findall(r"^thread '([^']*)' (?:\(\d+\) )?panicked at (.+):(\d+):\d+:$", self.said, re.M)
        # Only its own thread: what a thread beside it did, the test noticed. (One test at a time runs in "main".)
        own = [(file, int(line)) for thread, file, line in panics if thread in (self.path, "main")]
        if not own or is_test_code(stack, *own[-1]):
            return None
        return "%s:%d" % own[-1]


def is_test_code(stack, file, line):
    """Whether LINE of FILE, as a panic names it, is code that only a test build has: a module under
    #[cfg(test)], in a file of its own or inline, or what follows a #[test]."""
    file = os.path.relpath(os.path.join(stack, file), stack)
    crate, *modules = file.removesuffix(".rs").split("/")
    if crate == ".." or not os.path.isfile(os.path.join(stack, file)):
        return False  # the standard library
    for folder, _, names in os.walk(os.path.join(stack, crate, "src")):
        for name in names:
            if name.endswith(".rs"):
                with open(os.path.join(folder, name), encoding="utf-8") as f:
                    if set(TEST_MODULE.findall(f.read())) & set(modules):
                        return True
    with open(os.path.join(stack, file), encoding="utf-8") as f:
        before = "".join(f.readlines()[:line])
    return re.search(TEST_ONLY + r"mod \w+ \{|^\s*#\[test\]$", before, re.M) is not None


TEST_ONLY = r"^\s*#\[cfg\((?:all\()?test\b.*\]\n(?:\s*(?:#|//).*\n)*\s*(?:pub(?:\(crate\))? )?"
TEST_MODULE = re.compile(TEST_ONLY + r"mod (\w+);", re.M)


def failures(log):
    """Every test that LOG reports as failed."""
    said = dict(re.findall(r"^---- (\S+) stdout ----\n(.*?)(?=^---- \S+ stdout ----$|^failures:$|\Z)", log, re.M | re.S))
    return [Failed(path, said.get(path, "")) for path in re.findall(r"^(\S+)(?: - should panic)? --- FAILED$", log, re.M)]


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


# Ends the process group $1 when its input ends before a line came. The system closes that input when this program
# ends, whatever ended it, so a run that is killed leaves no test program behind.
GUARD = 'read -r ended || kill -KILL "-$1"'


def output_of(command, env, most_memory=MOST_MEMORY, most_seconds=MOST_SECONDS):
    """What a command prints. It is stopped, with every program it started,
    when one of them takes too much memory, the whole takes too long, or this program ends."""
    started = time.monotonic()
    process = subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               text=True, start_new_session=True)
    # (a session of its own, so that what kills this program's group leaves the guard)
    guard = subprocess.Popen(["sh", "-c", GUARD, "sh", str(process.pid)], stdin=subprocess.PIPE,
                             stderr=subprocess.DEVNULL, text=True, start_new_session=True)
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
        ended = process.returncode is not None
        guard.communicate("ended\n" if ended else "")
        if not ended:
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
        # It says that a test panicked, not where: with Rattle a crash cannot be told from a wrong answer yet.
        said = re.sub(r"^ERROR: \w+::(\S+) fails and is not listed: (.*)$",
                      r"\1 --- FAILED\n---- \1 stdout ----\n\2\nfailures:", said, flags=re.M)
        return re.sub(r"^rattle\.sh: everything is as listed\b", "test result: ok", said, flags=re.M)


def compiler_of(setting):
    """The compiler that STACK_COMPILER names, or None when it is neither rustc nor a package."""
    if setting in ("", "rustc"):
        return Rustc()
    package = os.path.abspath(setting)
    if os.access(os.path.join(package, "rattle"), os.X_OK) and os.path.isfile(os.path.join(package, "std", "std.rti")):
        return Rattle(package)
    return None


class Verdict(typing.NamedTuple):
    caught: bool
    said: str  # how it was caught where that needs a word, or what went wrong


def verdict(control, log, stack):
    """What LOG, of the tests with the bug of CONTROL in the sources in STACK, says of it."""
    failed = failures(log)
    if not failed:
        return Verdict(False, "undetected: every test passed" if "test result:" in log
                       else "errored: did not build\n" + log[-2000:])
    # The tests of the changed module, those of the crate as a whole and the named ones count. What is built on the
    # module may fail too: that is said, and is no failure.
    marks = marks_of(control)
    own = os.path.splitext(os.path.basename(control[1]))[0]
    counted, beside = [], []
    for test in failed:
        module, name = test.split()
        (counted if name in marks or module.split("::")[-1] in ("", own) else beside).append(test)
    others = "%d in other modules failed too" % len(beside) if beside else ""
    names = [test.split()[1] for test in counted]
    wrong, crashed = [], False
    if not as_named(control, names):
        wrong.append("wanted only %s to fail, got %s" % (", ".join(marks), names))
    for test, name in zip(counted, names):
        place = test.died_at(stack)
        crashed = crashed or place is not None
        if not test.said.strip():
            wrong.append("%s does not say why it failed" % name)
        elif place and "!" not in marks.get(name, "!"):
            wrong.append("crash: %s, where %s died before it could see a wrong answer" % (place, name))
        elif not place and marks.get(name) == "!":
            wrong.append('%s is marked "!" and did not die in the code it tests' % name)
    if wrong:
        return Verdict(False, "errored: " + "; ".join(wrong + [others] * bool(others))
                       + "".join(test.last_words() for test in counted or beside))
    return Verdict(True, ", ".join(["crash"] * crashed + [others] * bool(others)))


def run(control, work, clean, compiler=Rustc()):
    crate, path, old, new = control[:4]
    source = os.path.join(work, path)
    with open(source) as f:
        text = f.read()
    if text.count(old) != 1:
        return Verdict(False, "errored: the text to change is not in %s exactly once" % path)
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
                return verdict(control, log, work)
            except TooMuchMemory:
                return Verdict(False, "errored: a program of the tests took more than %d GB of memory" % (MOST_MEMORY >> 30))
            except subprocess.TimeoutExpired:
                # One more try, for a busy runner; then it counts as a failure, and the other controls still run.
                if last:
                    return Verdict(False, "errored: the tests took more than %d seconds, twice" % MOST_SECONDS)
    finally:
        with open(source, "w") as f:
            f.write(text)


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


def shard(controls, part, parts):
    """Part PART (counted from 1) of PARTS: every PARTS-th control, so that the
    parts are about equally slow, and each control is in exactly one of them."""
    return controls[part - 1::parts]


def main():
    args = sys.argv[1:]
    part, parts = 1, 1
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

    bad = 0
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
        for control, (caught, said) in zip(controls, pool.map(in_a_copy, controls)):
            print("%s %s: %s -> %s%s" % ("ok  " if caught else "FAIL", control[1], control[3].strip() or "(deleted)",
                                         ", ".join(tests_of(control)), " (%s)" % said if caught and said else ""), flush=True)
            if not caught:
                bad += 1
                print("     " + said)
    print("controls: %d of %d caught%s" % (len(controls) - bad, len(controls),
                                           " (part %d of %d)" % (part, parts) if parts > 1 else ""))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
