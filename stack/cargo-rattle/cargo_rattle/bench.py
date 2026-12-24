# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle bench`: times the programs in benches/.

Owns: running them, and the saved runs.
Never: the statistics (bench_statistics).
"""

import fnmatch
import hashlib
import json
import math
import subprocess
import sys
import time
from pathlib import Path

from . import bench_statistics, compilers, package_programs, projects, safe_files, terminal

# bench: `cargo bench` and criterion, for a package's `benches/`. Each `benches/NAME.rt` (or
# `benches/NAME/main.rt`, `.rs` too) is a whole program, as Cargo's bench targets are, and it is
# built against the libraries of the package like a doc test (`rattle build --unproved`: this
# compiler has one mode, and no optimization switch). What is timed is one run of the program,
# from `fork` to exit, with the clock of this command (`time.perf_counter`), not a clock inside
# the program: `std::time::Instant` reads `clock_gettime`, which is Linux only, and a program
# that times itself has to be written for it. The statistics are criterion's (its user guide,
# "Command-Line Output" and "Analysis Process"), with one run for a sample.

_BENCH_RUN_SECONDS = 600
_BENCH_MOST_SEEN = 5  # how many differences between runs of one program are kept
_BENCH_LEAST_SAMPLES = 10  # criterion refuses fewer
_BENCH_FOLDER = ("target", "rattle-bench")  # where the programs and the saved samples go
_BENCH_FORMAT = 1


def bench_targets(package):
    """[(name, file)] of the benchmark programs of a package, by name: `benches/NAME.rt` and
    `benches/NAME/main.rt` (and `.rs`), as Cargo finds its bench targets."""
    folder = package / "benches"
    if not projects.source_files(folder, package):
        return []
    found = {}
    for entry in sorted(folder.iterdir()):
        if entry.is_file() and entry.suffix in (".rt", ".rs"):
            name, file = entry.stem, entry
        elif entry.is_dir():
            file = next((entry / ("main" + ext) for ext in (".rt", ".rs")
                         if (entry / ("main" + ext)).is_file()), None)
            name = entry.name
        else:
            continue
        if file is None:
            continue
        if name in found:
            safe_files.die("two bench targets are named `%s`: %s and %s" % (name, found[name], file))
        found[name] = file
    return sorted(found.items())


def _saved_path(package, name):
    return package.joinpath(*_BENCH_FOLDER, name + ".json")


def _is_time(x):
    return type(x) in (int, float) and math.isfinite(x) and x > 0


def read_saved_run(path):
    """({"samples": nanoseconds, "program": SHA-256 or None, "seen": differences}, None) from the
    file of an earlier run, (None, None) when there is none, and (None, why) when it is there and
    cannot be used. A file from before the noise was measured has no `program` and no `seen`."""
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return None, None
    except (OSError, UnicodeDecodeError) as error:
        return None, str(error)
    try:
        data = json.loads(text)
    except ValueError as error:
        return None, "not JSON (%s)" % error
    samples = data.get("samples_ns") if type(data) is dict else None
    if (type(data) is not dict or data.get("format") != _BENCH_FORMAT or type(samples) is not list
            or len(samples) < 2 or not all(map(_is_time, samples))):
        return None, "not a list of at least two times of format %d" % _BENCH_FORMAT
    program, seen = data.get("program_sha256"), data.get("same_program_differences", [])
    if (type(program) not in (str, type(None)) or type(seen) is not list
            or not all(x == 0 or _is_time(x) for x in seen)):
        return None, "its program or its differences are not what this command writes"
    return {"samples": [float(x) for x in samples], "program": program,
            "seen": [float(x) for x in seen]}, None


def write_saved_run(path, name, samples, program, seen):
    record = {"format": _BENCH_FORMAT, "bench": name, "unit": "ns",
              "samples_ns": [max(1, round(x)) for x in samples],
              "program_sha256": program, "same_program_differences": seen}
    safe_files.write_own(path, path.parent, json.dumps(record, indent=1) + "\n")


def _run_once(program, folder):
    """(seconds, returncode, stderr) of one run of a benchmark program; its stdout is dropped."""
    started = time.perf_counter()
    done = subprocess.run([str(program)], cwd=folder, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
                          encoding="utf-8", errors="replace", timeout=_BENCH_RUN_SECONDS,
                          check=False)
    return time.perf_counter() - started, done.returncode, done.stderr or ""


def _run_failure(shown, status, text):
    return "the benchmark %s (status %d)\n%s" % (
        "panicked" if status in terminal._PANICKED else "ended", status, text[-2000:].rstrip())


def run_bench(name, program, package, seconds_warming, size, micro):
    """Warm `program` up, time `size` runs and print the report. Returns an error text, or None."""
    print("Benchmarking %s: Warming up for %s" % (name, bench_statistics.format_time(seconds_warming * 1e9)
                                                  if seconds_warming else "0 s (one run)"))
    try:
        began = time.perf_counter()
        while True:  # at least one run, then as many as fit in the time
            _, status, text = _run_once(program, package)
            if status != 0:
                return _run_failure(name, status, text)
            if time.perf_counter() - began >= seconds_warming:
                break
        print("Benchmarking %s: Collecting %d samples (one run of the program each)"
              % (name, size))
        samples = []
        for _ in range(size):
            seconds, status, text = _run_once(program, package)
            if status != 0:
                return _run_failure(name, status, text)
            samples.append(seconds * 1e9)
    except subprocess.TimeoutExpired:
        return "the benchmark ran for more than %d seconds" % _BENCH_RUN_SECONDS
    path = _saved_path(package, name)
    saved, why = read_saved_run(path)
    if why:
        print("cargo rattle: the saved samples %s are unusable (%s); no change is shown"
              % (path, why), file=sys.stderr)
    digest = hashlib.sha256(program.read_bytes()).hexdigest()
    old, seen, same = None, [], False
    if saved:
        old, seen, same = saved["samples"], saved["seen"], saved["program"] == digest
    for line in bench_statistics.bench_report(name, samples, old, micro, same, seen):
        print(line)
    if same:  # what two runs of one program really differed by, for the runs after a change
        seen = [*seen, abs(bench_statistics._mean(samples) / bench_statistics._mean(old) - 1)][-_BENCH_MOST_SEEN:]
    write_saved_run(path, name, samples, digest, seen)
    return None


def cmd_bench(args):
    """`cargo rattle bench [FILTER] [--bench NAME] [--no-run] [--sample-size N]
    [--warm-up-time SECONDS] [--compiler DIR]`; exit 101 if a benchmark fails to build or run."""
    package = projects.package_root(Path.cwd().resolve())
    if package is None:
        safe_files.die("no %s in %s or above it: benchmarks belong to a package" % (safe_files.MANIFEST, Path.cwd()))
    if args.sample_size < _BENCH_LEAST_SAMPLES:
        safe_files.die("--sample-size has to be at least %d (criterion's rule)" % _BENCH_LEAST_SAMPLES)
    if args.warm_up_time < 0:
        safe_files.die("--warm-up-time cannot be negative")
    targets = bench_targets(package)
    for wanted in args.bench:
        if not any(fnmatch.fnmatchcase(n, wanted) for n, _ in targets):
            safe_files.die("no bench target named `%s` in %s (found: %s)"
                           % (wanted, package, ", ".join(n for n, _ in targets) or "none"))
    chosen = [(n, f) for n, f in targets
              if (not args.bench or any(fnmatch.fnmatchcase(n, w) for w in args.bench))
              and (not args.filter or args.filter in n)]
    if not chosen:
        print("cargo rattle: no benchmarks in %s%s" % (
            package, " match %r" % args.filter if args.filter and targets else ""))
        return
    crates = {name: (root, deps) for name, root, deps in package_programs.doc_crates(package)}
    compiler = compilers.compiler_for_programs(args.compiler, " to build %d benchmark%s"
                                               % (len(chosen), "" if len(chosen) == 1 else "s"))
    unknown = sorted({d for _, _, deps in package_programs.doc_crates(package) for d in deps
                      if d not in crates and d not in compilers._DOC_LIBRARIES})
    if unknown:
        safe_files.die("the package depends on %s, which is not a crate of this package or of the compiler's "
                       "std, so its benchmarks cannot be built here" % ", ".join(unknown))
    folder = safe_files.own_path(package.joinpath(*_BENCH_FOLDER), package)
    for name, _file in chosen:
        safe_files.own_file(folder / (name + ".bin"), package)
        safe_files.own_file(_saved_path(package, name), package)
    folder.mkdir(parents=True, exist_ok=True)
    encoding = getattr(sys.stdout, "encoding", None)
    micro = "\u00b5" if terminal._printable("\u00b5", encoding) == "\u00b5" else "u"
    failed = []
    for name, file in chosen:
        program = folder / (name + ".bin")
        command = package_programs.app_command(compiler, crates, sorted(crates), file, program)
        shown = file.relative_to(package).as_posix()
        try:
            built = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                   text=True, encoding="utf-8", errors="replace",
                                   timeout=package_programs._DOC_BUILD_SECONDS, check=False)
            problem = (None if built.returncode == 0
                       else "the benchmark did not compile:\n" + terminal._output_of(built))
        except subprocess.TimeoutExpired:
            problem = "the build took more than %d seconds" % package_programs._DOC_BUILD_SECONDS
        if problem is None and args.no_run:
            print("  Executable %s (%s)" % (shown, program))
            continue
        if problem is None:
            print("     Running %s" % shown)
            problem = run_bench(name, program, package, args.warm_up_time, args.sample_size, micro)
        if problem is not None:
            print("\n---- %s ----\n%s" % (shown, problem))
            failed.append(name)
            break  # as `cargo bench`, which stops at the first executable that fails
    if failed:
        print("\nerror: benchmark `%s` failed" % failed[0], file=sys.stderr)
        sys.exit(terminal.FAILED)
