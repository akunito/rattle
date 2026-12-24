# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle coverage`: builds the marked copy, runs it, and collects the marks.

Owns: that run, for the program, the tests and a fuzz target.
Never: how the source is marked (marked_copy), or how the result looks (coverage_report).
"""

import argparse
import shutil
import sys
from pathlib import Path

from . import (
    building,
    compilers,
    coverage_report,
    marked_copy,
    projects,
    safe_files,
    terminal,
    unit_tests,
)


class Coverage:
    """The marked copy of a project's own crates, and which line each mark stands for."""

    def __init__(self, job, order):
        self.begin(job, job.made("ran.txt"))
        folder = safe_files.own_path(job.out / "marked", job.root)
        if folder.exists():
            shutil.rmtree(folder)
        for name in order:
            crate = job.project.crates[name]
            if crate.package is job.project.package:
                self.mark(crate, folder / name)
        job.project.package.folder = folder  # what "source_files" lets the copies lie in

    def begin(self, job, record):
        self.job, self.record = job, record
        self.lines = []  # for each mark: (file, line)
        self.constant = 0
        self.unread, self.texts = [], {}  # "texts": {file as in "lines": its source}
        self.modules = set()  # the crates that end with "marks_module"
        self.cut_short = False  # whether a process ended before it wrote its last counts

    def mark(self, crate, folder):
        files = projects.source_files(crate.sources, crate.package.folder)
        root = crate.root.relative_to(crate.sources).as_posix()
        base, todo, texts = len(self.lines), [root], {}
        while todo:
            name = todo.pop()
            if name in texts:
                continue
            shown = self.job.path(files[name])
            try:
                text = files[name].read_bytes().decode("utf-8")
                marks = marked_copy._Marks(text, name.endswith(".rs"))
            except (UnicodeDecodeError, marked_copy.CannotMark) as error:
                self.unread.append("%s:%s" % (shown, getattr(error, "line", 1)))
                texts[name] = None
                continue
            self.texts[shown] = text
            mains = marks.mains if name == root and crate.kind == "bin" and marks.places else ()
            texts[name] = marked_copy.marked_text(text, marks.places, len(self.lines) - base, mains)
            self.lines += [(shown, line) for _, line, _ in marks.places]
            self.constant += marks.constant
            todo += marked_copy._module_files(root, name, marks, files)
        count = len(self.lines) - base
        below = [dep for dep in crate.deps if dep in self.modules]
        if count or (below and texts[root] is not None):  # with "count" the root was read
            texts[root] += marked_copy.marks_module(count, base, self.record, below)
            self.modules.add(crate.name)
            self.job.marked = self.modules
        for name, path in files.items():
            text = texts.get(name)
            data = path.read_bytes() if text is None else text.encode("utf-8")
            safe_files.write_own(folder / "src" / name, self.job.root, data)
        crate.root, crate.folder, crate.sources = folder / "src" / root, folder, folder / "src"

    def hits(self):
        """How often each mark was reached."""
        hits, open_ends = [0] * len(self.lines), 0
        for line in self.record.read_text(encoding="ascii", errors="replace").splitlines():
            hit = marked_copy._COVER_HIT.fullmatch(line)
            if hit and int(hit[1]) < len(hits):
                hits[int(hit[1])] += int(hit[2] or 1)
            open_ends += {"start": 1, "end": -1}.get(line, 0)
        self.cut_short = open_ends > 0 and max(hits, default=0) > 32
        return hits

    def ran(self):
        """The numbers of the marks that ran."""
        return {number for number, count in enumerate(self.hits()) if count}

    def result(self):
        """{file: {line: how often it ran}}: 0 when a statement that starts on it did not run, else
        the count of the one that ran most."""
        hits = self.hits()
        found = {}
        for (file, line), count in zip(self.lines, hits):
            lines = found.setdefault(file, {})
            before = lines.get(line, count)
            lines[line] = max(before, count) if before and count else 0
        return {file: dict(sorted(found[file].items())) for file in sorted(found)}


class _FuzzMarks(Coverage):
    """The marked copy of a fuzz target and of the package's crates, for `fuzz run`."""

    def __init__(self, package, work, crates, file):
        self.begin(argparse.Namespace(root=package, path=str), work / "ran.txt")
        folder = safe_files.own_path(work / "marked", package)
        if folder.exists():
            shutil.rmtree(folder)
        self.folders, self.crates = [], {}  # (a folder of the copy, the one it stands for)
        whole = projects.Package("", "", package, "path")
        for name, (root, deps) in crates.items():
            crate = projects.Crate(name, root.parent.parent, root, "lib", deps, whole)
            self.crates[name] = (self.copy(crate, folder / "crates" / name), deps)
        target = projects.Crate("app", file.parent, file, "bin", [], whole)
        target.sources = file.parent
        self.file = self.copy(target, folder / "target")

    def copy(self, crate, folder):
        sources = crate.sources
        self.mark(crate, folder)
        self.folders.append((str(crate.sources), str(sources)))
        return crate.root

    def forget(self):
        safe_files.write_own(self.record, self.job.root, b"")

    def original(self, text):
        """`text`, a program's message, with the names of the package's files and not the copies'."""
        for copy, source in self.folders:
            text = text.replace(copy, source)
        return text


def cmd_coverage(args):
    terminal._safe_streams()
    args.lib, args.example = False, None  # `pick_in_members` asks for them, and `coverage` has neither
    if args.test and any(word.startswith("-") for word in args.rest):
        safe_files.die("only parts of test names go after `--` with --test")
    mode = "build" if args.test else "run"  # what has tests is every program and library
    (job, names), *others = building.pick_in_members(building.build_jobs(args, "run"), args, mode)
    if others:
        safe_files.die("coverage --test takes one member at a time: name it with -p; the members are: %s"
                       % ", ".join(j.project.package.name for j in [job] + [j for j, _ in others]))
    if args.test and job.compiler.windows:
        safe_files.die("coverage --test is not available for Windows yet")
    job.out = safe_files.own_path(job.target / "coverage", job.root)
    job.out.mkdir(parents=True, exist_ok=True)
    marked = Coverage(job, projects.crate_order(job.project, names))
    if not marked.lines:
        safe_files.die("no statement to count" + (": could not read " + ", ".join(marked.unread) if marked.unread else ""))
    safe_files.write_own(marked.record, job.root, b"")
    code, shown, results = 0, None, []
    try:
        if args.test:
            job.out = safe_files.own_path(job.out / "tests", job.root)
            for name in projects.crate_order(job.project, names):
                crate = job.project.crates[name]
                if crate.package is job.project.package and (not args.bin or name in names):
                    results.append(unit_tests.run_crate_tests(job, crate, args.rest))
                    if results[-1] is None:
                        break
        else:
            program = job.build_program(job.project.crates[names[0]])
            results.append(program)
    except KeyboardInterrupt:
        print("\ninterrupted", file=sys.stderr)
        sys.exit(compilers._BUILD_INTERRUPTED)
    if None in results:
        print("help: this was a copy of the package with marks in it. If `cargo rattle "
              "build` succeeds here, the marks are at fault: please report it", file=sys.stderr)
        sys.exit(terminal.FAILED)
    if args.test:
        if not any(count for count, _ in results):
            safe_files.die("no `#[test]` in " + ", ".join("`%s`" % name for name in names))
        print(compilers.NOT_PROVED, file=sys.stderr)
    else:
        job.finish()
        code, shown = building.start_program(job, program, args.rest)
    result = marked.result()
    sys.stdout.flush()
    if args.counts:
        print(coverage_report.counts_text(result, marked.texts))
    print(coverage_report.coverage_report(result))
    if args.lcov:
        try:
            Path(args.lcov).write_text(coverage_report.lcov_text(result, job.project.folder), encoding="utf-8")
        except OSError as e:
            safe_files.die("cannot write %s: %s" % (args.lcov, e))
    if marked.cut_short and (args.counts or args.lcov):
        print("note: a process did not end by returning from `main`: a count above 32 can be up to a "
              "16th too low", file=sys.stderr)
    if marked.constant:
        print("note: %d `const fn` functions are not counted" % marked.constant, file=sys.stderr)
    for where in marked.unread:
        print("warning: %s: no line of this file or of its modules is counted: `coverage` does "
              "not know what stands here" % where, file=sys.stderr)
    if args.test:
        failed = sum(count for _, count in results)
        if failed:
            print("error: %d test%s failed" % (failed, "" if failed == 1 else "s"), file=sys.stderr)
            sys.exit(terminal.FAILED)
        return
    building.end_with(code, shown)
