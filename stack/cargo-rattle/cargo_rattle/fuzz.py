# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle fuzz`: runs a fuzz target on many inputs, and keeps the ones that crash.

Owns: the loop, the corpus and the crash files.
Never: how an input is changed (fuzz_inputs), or how lines are counted (coverage).
"""

import hashlib
import random
import subprocess
import sys
import time
from pathlib import Path

from . import compilers, coverage, fuzz_inputs, package_programs, projects, safe_files, terminal

# fuzz: `cargo fuzz`, for a package's `fuzz/fuzz_targets/`. Each `NAME.rt` (or `.rs`) is a whole
# program, as `cargo fuzz`'s targets are, that reads ONE input from the file named by its first
# argument (`std::env::args().nth(1)`, then `std::fs::read`), so that any input can be replayed by
# hand. It is built once against the package's libraries (as a doc test is) and then run once for
# each generated input. The compiler has no coverage counters (row `tool-coverage`), so `run` builds
# the target and the package's crates from the copy with marks that `coverage` makes (`Coverage`), and
# an input joins the corpus when it runs a statement that no input ran before, or ends the program
# with a new status. Without marks (--no-coverage, or a copy that does not build) it is black box: an
# input joins when the pair (how the program ended, hash of its standard output) is new. A crash is
# a panic (_PANICKED), a signal, a Windows exception, or a run over --timeout. The layout and names are `cargo fuzz`'s
# (its book, "Tutorial": `fuzz/fuzz_targets/NAME.rs`, `fuzz/artifacts/NAME/crash-HASH`; the hash
# here is SHA-1, as libFuzzer's).

_FUZZ_TARGETS = ("fuzz", "fuzz_targets")
_FUZZ_MAX_LEN = 4096  # libFuzzer's default for -max_len
_FUZZ_TIMEOUT = 10  # seconds for one run (libFuzzer's default of 1200 is too long for a loop)
_FUZZ_MOST_CORPUS = 2000  # no new corpus input after this many: output that echoes the input
_FUZZ_WORK = ("target", "rattle-fuzz")  # where the programs and the input file go
_FUZZ_WINDOWS_EXCEPTION = 0xC0000000  # an NTSTATUS error code: the process died of an exception


def fuzz_targets(package):
    """[(name, file)] of `fuzz/fuzz_targets/NAME.rt` (and `.rs`), by name."""
    folder = package.joinpath(*_FUZZ_TARGETS)
    if not projects.source_files(folder, package):
        return []
    found = {}
    for entry in sorted(folder.iterdir()):
        if entry.is_file() and entry.suffix in (".rt", ".rs"):
            if entry.stem in found:
                safe_files.die("two fuzz targets are named `%s`: %s and %s" % (entry.stem, found[entry.stem],
                                                                               entry))
            found[entry.stem] = entry
    return sorted(found.items())


def fuzz_kind(status):
    """"ok", "panic", "signal" (also a Windows exception), or "exit" for any other status.
    Only the first is quiet, and "exit" is not a crash: a program may end with a status of its
    own, say to refuse an input."""
    if status == 0:
        return "ok"
    if status in terminal._PANICKED:
        return "panic"
    if status < 0 or status >= _FUZZ_WINDOWS_EXCEPTION:
        return "signal"
    return "exit"


def fuzz_crash_key(kind, status):
    """What has to stay the same when a crash is shrunk: a panic is one thing, a timeout is one
    thing, and a signal is the signal. None for a run that is not a crash."""
    if kind in ("panic", "timeout"):
        return kind
    if kind == "signal":
        return "signal %d" % status
    return None


def fuzz_run_input(program, folder, data, seconds):
    """Run `program` on `data` (written to a file that is its first argument).
    Returns (kind, status, digest of stdout, tail of stderr); kind is "timeout" over `seconds`."""
    path = folder / "input"
    safe_files.write_own(path, folder, data)
    try:
        done = subprocess.run([str(program), str(path)], cwd=folder, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=seconds,
                              check=False)
    except subprocess.TimeoutExpired:
        return "timeout", 0, "", ""
    return (fuzz_kind(done.returncode), done.returncode,
            hashlib.sha1(done.stdout or b"").hexdigest(),
            (done.stderr or b"")[-2000:].decode("utf-8", "replace"))


def fuzz_loop(execute, seeds, rng, max_len, runs=None, until=None, clock=time.monotonic,
              say=print, keep=lambda data: None, marks=None):
    """Run every seed once, then mutated inputs until `runs` executions, the time `until` (on
    `clock`), or a crash. `execute(data)` returns (kind, status, digest, stderr). New inputs (a new
    status, or a mark that no run had; without `marks` a new pair of status and digest) are passed
    to `keep`. `marks()` returns the set of the marks that the last run had. Returns (crash, runs)
    where crash is None or (data, kind, status, stderr)."""
    corpus, seen, reached, count = [], set(), set(), 0
    queue = list(seeds) or [b""]

    def run(data):
        nonlocal count
        count += 1
        kind, status, digest, text = execute(data)
        if fuzz_crash_key(kind, status):
            return (data, kind, status, text)
        ending, ran, shown = (status, digest), set(), ""
        if marks is not None:
            ending, ran = status, marks()
            shown = "\tcov: %d" % len(reached | ran)
        if (ending not in seen or ran - reached) and len(corpus) < _FUZZ_MOST_CORPUS:
            seen.add(ending)
            reached.update(ran)
            corpus.append(data)
            keep(data)
            say("#%d\tNEW%s\tcorp: %d\tlen: %d" % (count, shown, len(corpus), len(data)))
        elif count & (count - 1) == 0:
            say("#%d\tpulse%s\tcorp: %d" % (count, shown, len(corpus)))
        return None

    for data in queue:
        found = run(data[:max_len])
        if found:
            return found, count
    while (runs is None or count < runs) and (until is None or clock() < until):
        base = corpus[rng.randrange(len(corpus))] if corpus else b""
        found = run(fuzz_inputs.fuzz_mutate(base, corpus, rng, max_len))
        if found:
            return found, count
    return None, count


def _fuzz_package():
    package = projects.package_root(Path.cwd().resolve())
    if package is None:
        safe_files.die("no %s in %s or above it: fuzz targets belong to a package" % (safe_files.MANIFEST, Path.cwd()))
    return package


def _fuzz_target(package, name):
    targets = fuzz_targets(package)
    for found, file in targets:
        if found == name:
            return file
    safe_files.die("no fuzz target named `%s` in %s (found: %s)"
                   % (name, package, ", ".join(n for n, _ in targets) or "none"))


def _fuzz_build(package, name, file, args, marked=False):
    """Build the target; returns the program's path, and with `marked` its marks, or None for them
    when there are none or when the marked copy does not build."""
    crates = {n: (root, deps) for n, root, deps in package_programs.doc_crates(package)}
    compiler = compilers.compiler_for_programs(args.compiler, " to build the fuzz target `%s`" % name)
    unknown = sorted({d for _, _, deps in package_programs.doc_crates(package) for d in deps
                      if d not in crates and d not in compilers._DOC_LIBRARIES})
    if unknown:
        safe_files.die("the package depends on %s, which is not a crate of this package or of the compiler's "
                       "std, so its fuzz targets cannot be built here" % ", ".join(unknown))
    for place in (("fuzz", "corpus", name), ("fuzz", "artifacts", name)):
        safe_files.own_path(package.joinpath(*place), package)  # said now, and not after a long run
    work = package.joinpath(*_FUZZ_WORK, name)
    program = safe_files.own_file(work / "target.bin", package)
    work.mkdir(parents=True, exist_ok=True)

    def build(crates, file, program):
        command = package_programs.app_command(compiler, crates, sorted(crates), file, program)
        try:
            return subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  text=True, encoding="utf-8", errors="replace",
                                  timeout=package_programs._DOC_BUILD_SECONDS, check=False)
        except subprocess.TimeoutExpired:
            safe_files.die("the build took more than %d seconds" % package_programs._DOC_BUILD_SECONDS)

    if marked:
        marks = coverage._FuzzMarks(package, work, crates, file)
        with_marks = safe_files.own_file(work / "marked.bin", package)
        if marks.lines and build(marks.crates, marks.file, with_marks).returncode == 0:
            return with_marks, marks
    built = build(crates, file, program)
    if built.returncode != 0:
        print("the fuzz target did not compile:\n" + terminal._output_of(built))
        sys.exit(terminal.FAILED)
    return program, None


def _fuzz_read_dir(folder, max_len):
    if not folder.is_dir():
        return []
    return [f.read_bytes()[:max_len] for f in sorted(folder.iterdir()) if f.is_file()]


def _fuzz_save(package, kind, name, prefix, data):
    """Write `data` to a file of its own in fuzz/KIND/NAME (KIND: `corpus` or `artifacts`)."""
    path = package / "fuzz" / kind / name / (prefix + hashlib.sha1(data).hexdigest())
    safe_files.write_own(path, package, data)
    return path


def _fuzz_report(package, name, path, kind, status, text):
    shown = path.relative_to(package).as_posix()
    what = {"panic": "the program panicked", "timeout": "the program ran too long",
            "signal": "the program was killed (status %d)" % status}[kind]
    print("\n==== %s ====" % what)
    if text.strip():
        print(text.rstrip())
    print("Failing input written to %s" % shown)
    print("\nReproduce with:\n\n\tcargo rattle fuzz run %s %s\n" % (name, shown))
    print("Minimize test case with:\n\n\tcargo rattle fuzz tmin %s %s\n" % (name, shown))


def cmd_fuzz_list(args):
    for name, _ in fuzz_targets(_fuzz_package()):
        print(name)


def cmd_fuzz_run(args):
    """`cargo rattle fuzz run TARGET [PATH...] [--runs N] [--max-total-time S] [--max-len N]
    [--seed N] [--timeout S]`. A PATH that is a file is run once, alone, as cargo fuzz does; a
    folder adds seed inputs. Exit 101 on a crash."""
    package = _fuzz_package()
    file = _fuzz_target(package, args.target)
    if args.max_len < 1:
        safe_files.die("--max-len has to be at least 1")
    if args.timeout <= 0:
        safe_files.die("--timeout has to be more than 0")
    if args.runs is not None and args.runs < 0:
        safe_files.die("--runs cannot be negative")
    files = [Path(p) for p in args.path if Path(p).is_file()]
    folders = [Path(p) for p in args.path if not Path(p).is_file()]
    for missing in [p for p in folders if not p.is_dir()]:
        safe_files.die("%s is neither a file nor a folder" % missing)
    guided = not files and not args.no_coverage
    program, marks = _fuzz_build(package, args.target, file, args, guided)
    work = program.parent

    def execute(data):
        if marks is None:
            return fuzz_run_input(program, work, data, args.timeout)
        marks.forget()
        kind, status, digest, text = fuzz_run_input(program, work, data, args.timeout)
        return kind, status, digest, marks.original(text)

    if files:  # replay: no mutation, no new corpus
        for one in files:
            data = one.read_bytes()
            kind, status, _, text = execute(data)
            print("Running: %s (%d bytes): %s" % (one, len(data), kind))
            if fuzz_crash_key(kind, status):
                _fuzz_report(package, args.target, _fuzz_save(
                    package, "artifacts", args.target,
                    "timeout-" if kind == "timeout" else "crash-", data),
                    kind, status, text)
                sys.exit(terminal.FAILED)
        return
    seed = args.seed if args.seed is not None else int(time.time() * 1000) % (1 << 32)
    corpus_folder = package / "fuzz" / "corpus" / args.target
    seeds = _fuzz_read_dir(corpus_folder, args.max_len)
    for folder in folders:
        seeds += _fuzz_read_dir(folder, args.max_len)
    print("INFO: Seed: %d" % seed)
    print("INFO: %d seed input%s in %s" % (len(seeds), "" if len(seeds) == 1 else "s",
                                           corpus_folder.relative_to(package).as_posix()))
    if marks is not None:
        print("INFO: guided by coverage: %d marks" % len(marks.lines))
    elif guided:
        print("cargo rattle: the copy with marks for coverage has none or does not build, so this "
              "run does not see which code an input reaches", file=sys.stderr)
    known = {hashlib.sha1(s).hexdigest() for s in seeds}
    began = time.monotonic()

    def keep(data):
        if hashlib.sha1(data).hexdigest() not in known:
            known.add(hashlib.sha1(data).hexdigest())
            _fuzz_save(package, "corpus", args.target, "", data)

    until = began + args.max_total_time if args.max_total_time is not None else None
    try:
        found, count = fuzz_loop(execute, seeds, random.Random(seed), args.max_len, args.runs,
                                 until, keep=keep, marks=None if marks is None else marks.ran)
    except KeyboardInterrupt:
        print("\nINFO: interrupted")
        sys.exit(130)
    if found:
        data, kind, status, text = found
        _fuzz_report(package, args.target, _fuzz_save(
            package, "artifacts", args.target, "timeout-" if kind == "timeout" else "crash-", data),
            kind, status, text)
        sys.exit(terminal.FAILED)
    print("Done %d runs in %d second(s)" % (count, round(time.monotonic() - began)))


def cmd_fuzz_tmin(args):
    """`cargo rattle fuzz tmin TARGET FILE [--runs N] [--timeout S]`: write the smallest input
    found that crashes the same way, to `fuzz/artifacts/TARGET/minimized-from-HASH`."""
    package = _fuzz_package()
    file = _fuzz_target(package, args.target)
    if args.runs < 1:
        safe_files.die("--runs has to be at least 1")
    if args.timeout <= 0:
        safe_files.die("--timeout has to be more than 0")
    start = Path(args.file)
    if not start.is_file():
        safe_files.die("%s is not a file" % start)
    program, _ = _fuzz_build(package, args.target, file, args)
    data = start.read_bytes()

    def outcome(candidate):
        kind, status, _, _ = fuzz_run_input(program, program.parent, candidate, args.timeout)
        return fuzz_crash_key(kind, status)

    wanted = outcome(data)
    if wanted is None:
        safe_files.die("%s does not crash the target (it ran and ended normally)" % start)
    small = fuzz_inputs.fuzz_shrink(data, lambda c: outcome(c) == wanted, args.runs)
    path = package / "fuzz" / "artifacts" / args.target / (
        "minimized-from-" + hashlib.sha1(data).hexdigest())
    safe_files.write_own(path, package, small)
    shown = path.relative_to(package).as_posix()
    print("Minimized from %d to %d bytes (%s):\n\n\t%s\n" % (len(data), len(small), wanted, shown))
    print("Reproduce with:\n\n\tcargo rattle fuzz run %s %s\n" % (args.target, shown))
