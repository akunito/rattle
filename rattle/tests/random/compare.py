#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Builds random programs with a Rattle compiler and with rustc, runs both, and compares them.

    compare.py PACKAGE [--seed N] [--seeds COUNT] [--topic NAME]... [--target NAME] [--keep FOLDER]
    compare.py PACKAGE --program FILE [--target NAME]

PACKAGE is a folder with "rattle" (the compiler) and "std/" (the library, built), as stack/rattle.sh takes it.
The compiler first builds the generator, random_program, unless --generator names one. README.md says how a run
goes. With --program there is no pruning: FILE holds the cases, and both compilers have to accept them as they are.

The exit status is 0 if the programs agree, 1 if a case differs, and 2 if none differs but a comparison is missing.
"""

import argparse
import json
import re
import resource
import signal
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
LIBRARIES = ["core", "os", "access", "heap", "global", "alloc", "std"]
TOPICS = sorted(it.stem for it in (HERE / "src" / "topics").glob("*.rt"))
# Left out unless --topic names it: Rattle links a call of foreign code only into an image, which a C compiler makes
# of the output of `rattle imports`. `rattle build` makes none, so every case would break.
NEEDS_IMAGE = {"foreign"}
SECONDS_BUILDING = 100  # A constant can run forever. The whole program takes a few seconds.
SECONDS_RUNNING = 10
ROUNDS = 60
PROGRAMS_AT_ONCE = 4

# The crates of a program, the ones that others need first, and the modules of the generator's text that each holds.
CRATES = {"support": None, "foreign": "pub mod foreign", "parts": "pub mod part", "cases": ""}
MODULE = re.compile(r"^(?:pub )?mod (foreign|part|case)(\d+) ")
NAMED_IMPL = re.compile(r"\bpub (impl\b[^{}]* for )(\w+) as (\w+)")


class Failed(Exception):
    """There is no comparison."""


class Refused(Exception):
    """A compiler refuses a program. lines are those that its errors name."""

    def __init__(self, lines, text):
        super().__init__(text)
        self.lines = lines


class Broken(Exception):
    """A compiler ends without a program and without an error that names a line."""


class Text:
    """What the generator printed, whose lines keep their numbers when some of them are blanked."""

    def __init__(self, text):
        self.lines = text.split("\n")
        self.modules = []  # (case, kind, first line, line after the last)
        for index, line in enumerate(self.lines):
            found = MODULE.match(line)
            if found:
                if self.modules:
                    self.modules[-1][3] = index
                self.modules.append([int(found[2]), found[1], index, len(self.lines)])

    def cases(self):
        return [case for case, kind, first, _ in self.modules if kind == "case" and self.lines[first]]

    def blank(self, index):
        """Blanks a line, and those after it up to the end of what it opens. A line that only closes
        something, or begins a module, takes the whole case with it."""
        case, _, first, end = next(it for it in self.modules if it[2] <= index < it[3])
        depth = 0
        for last in range(index, end):
            depth += opened(self.lines[last])
            if depth <= 0:
                break
        if index == first or depth != 0:
            self.drop(case)
        else:
            self.lines[index:last + 1] = [""] * (last + 1 - index)

    def drop(self, case):
        for other, _, first, end in self.modules:
            if other == case:
                self.lines[first:end] = [""] * (end - first)

    def with_only(self, cases):
        """A copy without the other cases."""
        copy = Text("\n".join(self.lines))
        copy.modules = self.modules
        for case in set(self.cases()) - set(cases):
            copy.drop(case)
        return copy

    def only(self, case):
        """The lines of one case that are not blank."""
        return "\n".join(line for other, _, first, end in self.modules if other == case
                         for line in self.lines[first:end] if line.strip()) + "\n"

    def crate(self, name):
        """The source of a crate. A line has the same number there as here."""
        lines = [""] * len(self.lines)
        for _, _, first, end in self.modules:
            holds = [it for it in ("foreign", "parts") if self.lines[first].startswith(CRATES[it])]
            if (holds or ["cases"]) == [name]:
                lines[first:end] = self.lines[first:end]
        if name == "cases":
            for case, kind, first, _ in self.modules:
                if self.lines[first].startswith(CRATES["parts"]):
                    lines.append("use parts::part%d;" % case)
            arms = "".join("%d => case%d::run(), " % (it, it) for it in self.cases())
            lines.append("fn main() { match support::start() { %s_ => {} } support::finish(); }" % arms)
        return "\n".join(lines) + "\n"


def opened(line):
    """How many brackets a line opens and does not close. Brackets in quotes do not count."""
    line = re.sub(r'"(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\.)\'', "", line.partition("//")[0])
    return sum(line.count(it) for it in "([{") - sum(line.count(it) for it in ")]}")


def built(name, command):
    """The finished process of a build, which can't last forever."""
    try:
        return run(command, SECONDS_BUILDING)
    except subprocess.TimeoutExpired:
        raise Broken("%s: it still builds after %d seconds" % (name, SECONDS_BUILDING)) from None


def run(command, seconds, folder=None):
    try:
        return subprocess.run(command, capture_output=True, timeout=seconds, stdin=subprocess.DEVNULL, cwd=folder)
    except OSError as e:
        raise Failed("%s: %s" % (command[0], e)) from None


class Rustc:
    """Panics of the arithmetic are on, as they are in Rattle's Rust dialect."""

    name = "rustc"
    flags = ["--edition", "2024", "--cap-lints", "allow", "-C", "panic=abort", "-C", "overflow-checks=on",
             "--error-format", "json"]

    def __init__(self, folder):
        self.folder = folder / self.name
        self.folder.mkdir()
        self.program = self.folder / "cases"

    def source(self, crate, text):
        """A line that ends in "// twin: ..." has another spelling for rustc. In that spelling the name of an
        impl is a type of its own, which a generic impl wraps around its parameter."""
        text = re.sub(r"^.*// twin: ", "", text, flags=re.M)
        return NAMED_IMPL.sub(lambda it: it[1] + it[3] + ("<T>" if it[2] == "T" else ""), text)

    def build(self, sources):
        externs = []
        for crate, text in sources.items():
            file, library = (self.folder / (it % crate) for it in ("%s.rs", "lib%s.rlib"))
            below, externs = externs, [*externs, "--extern", "%s=%s" % (crate, library)]
            if crate == "support" and library.exists():
                continue
            file.write_text(self.source(crate, text), encoding="utf-8")
            kind = "bin" if crate == "cases" else "rlib"
            done = built(self.name, ["rustc", *self.flags, "--crate-type", kind, "--crate-name", crate, *below, "-L",
                                     str(self.folder), "--out-dir", str(self.folder), str(file)])
            if done.returncode != 0:
                self.refuse(file, done)

    def refuse(self, file, done):
        lines, texts = set(), []
        for line in done.stderr.decode(errors="replace").splitlines():
            error = json.loads(line) if line.startswith("{") else {}
            if error.get("level") != "error":
                continue
            texts.append("error: " + error["message"])
            for span in error["spans"]:
                blamed = span["is_primary"]
                while span["expansion"]:  # to the line that uses the macro
                    span = span["expansion"]["span"]
                if blamed and span["file_name"] == str(file):
                    lines.add(span["line_start"] - 1)
        if not lines:
            raise Broken("%s: %s" % (self.name, "\n".join(texts) or done.stderr.decode(errors="replace")[-2000:]))
        raise Refused(lines, "\n".join(texts))


def building(package, target, name, program, flags=()):
    """The command of a build with Rattle's library, which the program's own crates still have to follow."""
    command = [str(package / "rattle"), "build", "--unproved", *flags, *(["--target", target] if target else []),
               "--crate-name", name, "--output", str(program), "--library-crates", ",".join(LIBRARIES)]
    return command + ["%s=%s" % (it, package / "std" / (it + ".rti")) for it in LIBRARIES]


def build_generator(folder, package, target):
    program = folder / "random_program"
    crate = "random_program=%s" % ",".join([str(HERE / "src" / "main.rt"), *LIBRARIES])
    done = built("rattle", [*building(package, target, "random_program", program), crate])
    if done.returncode != 0:
        raise Failed("the generator does not build: " + done.stderr.decode(errors="replace")[-2000:])
    return program


class Rattle:
    def __init__(self, folder, package, target, flags):
        self.name = " ".join(["rattle", *flags])
        self.folder = folder / self.name.replace(" ", "")
        self.folder.mkdir()
        self.program = self.folder / "cases"
        self.command = building(package, target, "cases", self.program, flags)

    def build(self, sources):
        command = [*self.command]
        below = ["core", "alloc", "std"]
        for crate, text in sources.items():
            file = self.folder / (crate + ".rs")
            file.write_text(text, encoding="utf-8")
            command.append("%s=%s" % (crate, ",".join([str(file), *below])))
            below.append(crate)
        done = built(self.name, command)
        if done.returncode == 0:
            return
        text = done.stderr.decode(errors="replace")
        lines = set()
        for error in re.split(r"^(?=error[:\[])", text, flags=re.M)[1:]:
            place = re.search(r"^ *--> (.+?):(\d+):\d+$", error, re.M)
            if place and Path(place[1]).parent == self.folder and Path(place[1]).stem != "support":
                lines.add(int(place[2]) - 1)
        if done.returncode != 1 or not lines:
            raise Broken("%s: status %d\n%s" % (self.name, done.returncode, text[-2000:]))
        raise Refused(lines, "\n".join(re.findall(r"^error[:\[].*", text, re.M)))


def outcome(program, case):
    """What running a case shows: how it ends, and its output."""
    with tempfile.TemporaryDirectory() as folder:
        try:
            done = run([str(program), str(case)], SECONDS_RUNNING, folder)
        except subprocess.TimeoutExpired:
            return "runs on", b""
    end = "status %d" % done.returncode
    if done.returncode < 0:
        if b"has overflowed its stack" in done.stderr:
            return "runs on", b""  # as far as the stack goes, which no language says
        # Rattle's arithmetic traps without a word, and rustc's panics.
        trapped = -done.returncode in (signal.SIGILL, signal.SIGTRAP)
        end = "panics" if trapped or b"panicked" in done.stderr else "signal %d" % -done.returncode
    return end, done.stdout


def breaking(text, compiler):
    """The one case at which a compiler breaks, and what it says of it."""
    cases, why = text.cases(), None
    while len(cases) > 1 or not why:
        half = cases[:(len(cases) + 1) // 2]
        try:
            compiler.build(sources(text.with_only(half)))
        except Broken as e:
            cases, why = half, str(e)
            continue
        except Refused:
            pass
        if len(cases) == 1:
            raise Failed("%s breaks at the whole program, and at no case alone" % compiler.name)
        cases, why = cases[len(half):], None
    return cases[0], why


def prune(text, compiler, broken):
    """Blanks the lines that a compiler refuses, until it accepts the rest. Says whether it accepted at once.
    The cases at which it breaks go too, and into the list `broken`."""
    refused, begun = 0, len(broken)
    while refused < ROUNDS:
        if not text.cases():
            return True
        try:
            compiler.build(sources(text))
            return refused == 0 and len(broken) == begun
        except Broken:
            case, why = breaking(text, compiler)
            broken.append((case, compiler.name, "it breaks: %s" % why, text.only(case)))
            text.drop(case)
        except Refused as e:
            refused += 1
            for index in e.lines:
                if index >= len(text.lines):
                    raise Failed("%s refuses the main function: %s" % (compiler.name, e)) from None
                if text.lines[index]:
                    text.blank(index)
    raise Failed("%s still refuses the program after %d rounds" % (compiler.name, ROUNDS))


def sources(text):
    # A .rs file is in the Rust dialect without a word about it.
    support = (HERE / "support.rt").read_text(encoding="utf-8").replace("#![dialect(Rust)]", "")
    return {it: support if it == "support" else text.crate(it) for it in CRATES}


def difference(expected, found):
    """In one line, how two outcomes differ. An end that only one of them has comes first."""
    if expected[1] != found[1] and expected[0] == found[0]:
        a, b = expected[1].split(b"\n"), found[1].split(b"\n")
        line = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        texts = [(it[line] if line < len(it) else b"(no line)").decode(errors="replace") for it in (a, b)]
        return "line %d of the output is %r with rustc and %r" % (line + 1, *texts)
    return "it ends as %r with rustc, and as %r" % (expected[0], found[0])


def compare(text, compilers):
    """The cases whose programs differ, each with the name of the compiler, how, and its text. And how many
    could be judged. The compilers have built the program."""

    def judge(case):
        expected = outcome(compilers[0].program, case)
        if expected[0] == "runs on" or outcome(compilers[0].program, case) != expected:
            return None  # the program has no fixed output
        for compiler in compilers[1:]:
            found = outcome(compiler.program, case)
            if found != expected:
                return case, compiler.name, difference(expected, found), text.only(case)
        return case, None, None, None

    with ThreadPoolExecutor(PROGRAMS_AT_ONCE) as pool:
        judged = [it for it in pool.map(judge, text.cases()) if it]
    return [it for it in judged if it[1]], len(judged)


def compilers(folder, args):
    return [Rustc(folder), *(Rattle(folder, args.package.resolve(), args.target, it) for it in ([], ["-O3"]))]


def compare_seed(generator, topic, seed, args):
    done = run([str(generator), str(seed), topic], SECONDS_RUNNING)
    if done.returncode != 0:
        raise Failed(done.stderr.decode(errors="replace"))
    text, broken = Text(done.stdout.decode()), []
    lines = sum(1 for it in text.lines if it.strip())
    with tempfile.TemporaryDirectory() as folder:
        both = compilers(Path(folder), args)
        # What one of them refuses can be what the others needed, so all have to accept the same text.
        while not all(prune(text, it, broken) for it in both):
            pass
        found, judged = compare(text, both) if text.cases() else ([], 0)
    found = [it for it in broken if it[1] != Rustc.name] + found
    if not found and not judged:
        raise Failed("no case is left")
    left = sum(1 for it in text.lines if it.strip())
    print("%s, seed %d: %d of %d lines and %d cases left, %d compared, %d differ"
          % (topic, seed, left, lines, len(text.cases()), judged, len(found)), flush=True)
    for case, compiler, how, only in found:
        print("  case %d, %s: %s" % (case, compiler, how), flush=True)
        if args.keep:
            args.keep.mkdir(parents=True, exist_ok=True)
            (args.keep / ("%s-%d-%d.rs" % (topic, seed, case))).write_text(only, encoding="utf-8")
    return len(found)


def compare_file(args):
    text = Text(args.program.read_text(encoding="utf-8"))
    with tempfile.TemporaryDirectory() as folder:
        both = compilers(Path(folder), args)
        both[0].build(sources(text))
        try:
            for compiler in both[1:]:
                compiler.build(sources(text))
        except Broken as e:
            print("error: %s breaks: %s" % (compiler.name, e))
            return 1
        found, judged = compare(text, both)
    for _, compiler, how, _ in found:
        print("error: %s: %s" % (compiler, how))
    if not judged:
        raise Failed("no case has a fixed output")
    return 1 if found else 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.partition("\n")[0])
    parser.add_argument("package", type=Path)
    parser.add_argument("--generator", type=Path)
    parser.add_argument("--program", type=Path)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--seeds", type=int, default=1)
    parser.add_argument("--topic", action="append", choices=TOPICS)
    parser.add_argument("--target")
    parser.add_argument("--keep", type=Path)
    args = parser.parse_args(argv)
    # Many cases end in a panic. Where the system hands each dump to a program, as Ubuntu does, that program soon takes
    # longer than a case may. Linux starts none at a limit of one byte, but does at zero.
    resource.setrlimit(resource.RLIMIT_CORE, (1, resource.getrlimit(resource.RLIMIT_CORE)[1]))
    if args.program:
        return compare_file(args)
    differ = missing = 0
    with tempfile.TemporaryDirectory() as folder:
        generator = args.generator or build_generator(Path(folder), args.package.resolve(), args.target)
        for topic in args.topic or [it for it in TOPICS if it not in NEEDS_IMAGE]:
            for seed in range(args.seed, args.seed + args.seeds):
                try:
                    differ += compare_seed(generator, topic, seed, args)
                except Failed as e:
                    print("%s, seed %d: no comparison: %s" % (topic, seed, e), flush=True)
                    missing += 1
    return 1 if differ else 2 if missing else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (Failed, Refused, Broken) as e:
        print("compare: %s" % e, file=sys.stderr)
        sys.exit(2)
