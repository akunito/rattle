# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""The `#[test]` functions of a crate, run without Bazel.

Owns: the program that runs them, and the reading of a failure.
Never: which packages are tested (test_command), or examples in comments (doc_tests).
"""

import json
import re
import subprocess
import sys

from . import safe_files, terminal

# The program that runs the tests of one crate, by id: rattle/bazel/harness in one file. A test that
# returns gives 50 and not 0, so that one that ends the program early does not pass.
_TEST_CRATE = "rattle_coverage_tests"
_TEST_PROGRAM = """\
#![dialect(Rust)]

macro_rules! the_tests {
    ($callback:ident) => { builtin # with_%s };
}

macro_rules! run_requested {
    ($($id:literal => $test:path,)*) => {
        match requested() {
            $(Some($id) => Outcome::status($test()),)*
            _ => 52,
        }
    };
}

fn requested() -> Option<u64> {
    let argument = std::env::args().nth(1)?;
    u64::from_str_radix(&argument, 16).ok()
}

trait Outcome {
    fn status(self) -> u8;
}

impl Outcome for () {
    fn status(self) -> u8 {
        50
    }
}

impl Outcome for u8 {
    fn status(self) -> u8 {
        if self == 0 { 50 } else { 51 }
    }
}

fn main() -> u8%s
{%s
    the_tests!(run_requested)
}
"""
_TEST_PASSED, _TEST_ERROR, _TEST_ELSEWHERE = 50, 51, 52
_TEST_SECONDS = 60


def run_test(program, number, folder):
    """One test in its own process: (exit status or None for too long, its stdout, its stderr)."""
    try:
        done = subprocess.run([str(program), number], cwd=str(folder), stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=_TEST_SECONDS)
        status, out, err = done.returncode, done.stdout, done.stderr
    except subprocess.TimeoutExpired as e:
        status, out, err = None, e.stdout or b"", e.stderr or b""
    except OSError as e:
        safe_files.die("could not start %s: %s" % (program, e))
    return status, out.decode("utf-8", "replace"), err.decode("utf-8", "replace")


# Where the message of a panic starts, as rattle/bazel/run_tests.sh finds it.
_PANIC_LINE = re.compile(r"(?m)^(?:thread '.*' )?panicked(?:: | at .*:\n)")
_PANIC_ANYWHERE = re.compile(r"panicked(?:: | at .*:\n)")


def panic_message(err):
    """What a panic said, from the standard error of its program, or None: a crate that is not
    unconfined prints no message for `panic!` and `assert!`."""
    found = list(_PANIC_LINE.finditer(err))[-1:] or list(_PANIC_ANYWHERE.finditer(err))[:1]
    return err[found[0].end():] if found else None


def test_failure(end, status, err):
    """Why a test failed, or None: "end" is how it has to end, as `Build.list_tests` gives it."""
    if status is None:
        return "still ran after %d seconds" % _TEST_SECONDS
    word, _, message = end.partition(" ")
    if word != "panics":
        if status == _TEST_PASSED:
            return None
        if status == _TEST_ERROR:
            return "returned an error"
        if status in terminal._PANICKED or (status < 0 and panic_message(err) is not None):
            return "panicked"
        return "ended early (%s)" % terminal.exit_text(status)
    if status in (_TEST_PASSED, _TEST_ERROR):
        return "did not panic, and has `should_panic`"
    if status not in terminal._PANICKED:
        return "ended without a panic (%s)" % terminal.exit_text(status)
    message, said = bytes.fromhex(message).decode("utf-8", "replace"), panic_message(err)
    if message and message not in (said or ""):
        return "panicked, but %s %s" % (
            "printed no message; it has to have" if said is None else "its message does not have",
            json.dumps(message, ensure_ascii=False))
    return None


def run_crate_tests(job, crate, words):
    """Build and run the tests of one crate whose names have one of "words" in them (all without
    words): (how many it has, how many failed), or None when it does not compile."""
    listed = job.list_tests(crate)
    if not listed:
        return None if listed is None else (0, 0)
    chosen = [test for test in listed if not words or any(word in test[1] for word in words)]
    programs, failed, ignored = {}, [], 0
    if any(end != "ignored" for _, _, end in chosen):
        programs["tests"] = job.build_tests(crate)
        if programs["tests"] is None:
            return None
    print("\nrunning %d test%s of `%s`" % (len(chosen), "" if len(chosen) == 1 else "s", crate.name))
    for number, name, end in chosen:
        if end == "ignored":
            ignored += 1
            print("test %s ... ignored" % name)
            continue
        status, out, err = run_test(programs["tests"], number, job.project.folder)
        if status == _TEST_ELSEWHERE:  # it has an `io` clause
            if "io_tests" not in programs:
                sys.stdout.flush()
                programs["io_tests"] = job.build_tests(crate, "io_tests")
            if programs["io_tests"] is None:
                return None
            status, out, err = run_test(programs["io_tests"], number, job.project.folder)
        why = test_failure(end, status, err)
        print("test %s ... %s" % (name, "ok" if why is None else "FAILED"))
        if why is not None:
            failed.append((name, why, out, err))
    for name, why, out, err in failed:
        print("\n---- %s: %s ----" % (name, why))
        for text in filter(None, (out.rstrip(), err.rstrip())):
            print(text)
    print("\ntest result: %s. %d passed; %d failed; %d ignored; %d filtered out\n" % (
        "FAILED" if failed else "ok", len(chosen) - len(failed) - ignored, len(failed), ignored,
        len(listed) - len(chosen)))
    sys.stdout.flush()
    return len(listed), len(failed)
