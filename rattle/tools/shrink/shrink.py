#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Makes a program that fails smaller, for as long as it fails in the same way.

    shrink.py FILE [--says TEXT] [--output FILE] [--seconds N] -- COMMAND...

COMMAND gets the program's path in place of {}, or at its end. The path has FILE's name in a folder of its own, and
FILE itself is never changed. A smaller program fails in the same way if the command ends with the same status and
its output has error lines ("error: ..." or a panic) if the first run had, and no others, places aside. With --says
the output needs TEXT instead: for a message that itself changes as the program gets smaller. What fails for
another reason is not accepted. The result goes to --output, or to standard output.

The exit status is 0 if there is a result, and 2 if the command doesn't fail on FILE, or not as --says says.
"""

import argparse
import functools
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

# A token with the space before it: a comment, a string, a character, a lifetime, a word or number, or one sign.
TOKEN = re.compile(r"""\s*(?://[^\n]*|r(\#*)"[\s\S]*?"\1|"(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\\n]|\\[^\n]+?)'|'?\w+|\S)|\s+\Z""")
ERROR = re.compile(r"^(?:error\b.*|.*\bpanicked at\b.*)$", re.M)
PLACE = re.compile(r"\S*:\d+:\d+")
SECONDS_A_RUN = 600


class Refused(Exception):
    """There is nothing to make smaller."""


def tokens(text):
    return [it[0] for it in TOKEN.finditer(text)]


@functools.cache
def opened(text):
    """How many brackets a text opens and does not close. Those in strings and comments do not count."""
    signs = [it.strip() for it in tokens(text)]
    return sum(it in ("(", "[", "{") for it in signs) - sum(it in (")", "]", "}") for it in signs)


class Failure:
    """How a command fails on a text."""

    def __init__(self, command, name, says):
        self.command = command if "{}" in " ".join(command) else [*command, "{}"]
        self.name = name
        self.says = says
        self.runs = 0
        self.known = {}

    def run(self, text):
        self.runs += 1
        with tempfile.TemporaryDirectory() as folder:
            file = Path(folder) / self.name
            file.write_text(text, encoding="utf-8")
            command = [it.replace("{}", str(file)) for it in self.command]
            try:
                done = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                      stderr=subprocess.STDOUT, timeout=SECONDS_A_RUN)
            except subprocess.TimeoutExpired:
                return "runs on", "", set()
            output = done.stdout.decode(errors="replace").replace(folder, "")
            return done.returncode, output, {PLACE.sub("PLACE", it) for it in ERROR.findall(output)}

    def expect(self, text):
        """Notes how the first program fails."""
        self.status, output, self.errors = self.run(text)
        if self.status == 0:
            raise Refused("the command doesn't fail on this program")
        if self.says is not None and self.says not in output:
            raise Refused("the output doesn't have the text of --says:\n" + output[-2000:])

    def same(self, text):
        if text not in self.known:
            status, output, errors = self.run(text)
            if self.says is not None:
                alike = self.says in output
            else:
                alike = errors <= self.errors and bool(errors) == bool(self.errors)
            self.known[text] = status == self.status and alike
        return self.known[text]


def region(units, first):
    """The end of what a unit opens, or None if it opens nothing that closes."""
    depth = 0
    for last in range(first, len(units)):
        depth += opened(units[last])
        if depth <= 0:
            return last + 1 if last > first else None
    return None


def smaller(units, holds):
    """Leaves out what it can: first regions of brackets, whole, or their content, or only the brackets;
    then runs of units, long ones first."""
    index = 0
    while index < len(units):
        end = region(units, index)
        tries = [] if end is None else [
            units[:index] + units[end:],
            units[:index + 1] + units[end - 1:],
            units[:index] + units[index + 1:end - 1] + units[end:],
        ]
        left = next((it for it in tries if len(it) < len(units) and holds(it)), None)
        if left is None:
            index += 1
        else:
            units = left
    size = len(units) // 2
    while size:
        index = 0
        while index < len(units):
            left = units[:index] + units[index + size:]
            if holds(left):
                units = left
            else:
                index += size
        size //= 2
    return units


def shrink(text, failure, seconds):
    """The smallest text that it finds in that time."""
    failure.expect(text)
    end = time.monotonic() + seconds
    best = text

    # A program whose brackets all close mostly fails at its brackets without one of them: that needs no run.
    closed = opened(text) == 0

    def holds(units):
        nonlocal best
        text = "".join(units)
        if closed and sum(map(opened, units)) != 0:
            return False
        if time.monotonic() > end or not failure.same(text):
            return False
        best = text
        return True

    # Whole lines for as long as that helps, and only then single tokens, which are many: what a line needs is often
    # gone only after a later line that uses it.
    before = None
    while before != best:
        before = best
        lines = best.splitlines(keepends=True)
        while (fewer := smaller(lines, holds)) != lines:
            lines = fewer
        smaller(tokens(best), holds)
    return best, time.monotonic() > end


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    parser = argparse.ArgumentParser(description=__doc__.partition("\n")[0])
    parser.add_argument("file", type=Path)
    parser.add_argument("--says")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--seconds", type=int, default=3600)
    cut = argv.index("--") if "--" in argv else len(argv)
    args, command = parser.parse_args(argv[:cut]), argv[cut + 1:]
    if not command:
        parser.error("no command after --")
    failure = Failure(command, args.file.name, args.says)
    text = args.file.read_text(encoding="utf-8")
    try:
        found, late = shrink(text, failure, args.seconds)
    except (Refused, OSError) as e:
        print("shrink: %s" % e, file=sys.stderr)
        return 2
    print("shrink: from %d to %d lines in %d runs%s" % (
        len(text.splitlines()), len(found.splitlines()), failure.runs,
        ", and the time is up" if late else ""), file=sys.stderr)
    if args.output:
        args.output.write_text(found, encoding="utf-8")
    else:
        sys.stdout.write(found)
    return 0


if __name__ == "__main__":
    sys.exit(main())
