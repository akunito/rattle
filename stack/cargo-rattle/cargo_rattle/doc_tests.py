# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""The examples in documentation comments, run as tests.

Owns: finding the examples, what their flags mean, and running them.
Never: the test functions of a crate (unit_tests).
"""

import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from . import compilers, package_programs, projects, safe_files, source_text, terminal

# doc tests: the examples in the `///` and `//!` comments of a package's libraries, which
# `cargo test` runs through rustdoc. Rattle has no rustdoc, and its compiler does not keep
# doc comments, so the source text is read here, by rustdoc's rules (the rustdoc book,
# "Documentation tests"). Each example is built as a program of its own that depends on
# the library, with `rattle build --unproved`, and run. Nothing in it is proved (that is
# `rattle_test`'s job, through Bazel), and the compiler is a folder named by $RATTLE_COMPILER
# or `--compiler`, as `stack/rattle.sh` takes it: `rattle` and `std/`.

_DOC_RUN_SECONDS = 60
# The words of a fence's info string that rustdoc understands, and what each one does.
_FENCE_RUNS = {"rust", "rattle"}  # the code is Rattle (a bare fence is too)
_FENCE_FLAGS = {"ignore", "no_run", "should_panic", "compile_fail", "test_harness",
                "standalone_crate"}
_FENCE_EDITION = re.compile(r"edition\d{4}")
_FENCE_IGNORE_FOR = re.compile(r"ignore-[\w-]+")
_ITEM_HEAD = re.compile(
    r"(?:pub(?:\([^)]*\))?\s+)?(?:(?:unsafe|async|const|extern(?:\s+\"[^\"]*\")?|default)\s+)*"
    r"(fn|struct|enum|union|trait|type|const|static|mod|macro_rules!)\s*([A-Za-z_]\w*)")
_IMPL_HEAD = re.compile(r"(?:unsafe\s+)?impl\b")
_NAMES_A_BLOCK = {"mod", "struct", "enum", "union", "trait"}  # their `{` opens a path part
_MAIN = re.compile(r"\bfn\s+main\s*\(")
_GIVES_A_RESULT = re.compile(r"\(\(\)\)\s*\Z")  # rustdoc's sign that an example uses `?`


class DocBlock:
    """One run of doc comment lines: where it starts, its text, and the item it belongs to."""

    def __init__(self, line, inner, lines):
        self.line, self.inner = line, inner
        # rustdoc takes away the indent that every line shares
        indent = min([len(t) - len(t.lstrip()) for t in lines if t.strip()] or [0])
        self.lines = [t[indent:] if t.strip() else "" for t in lines]
        self.path = ()


def _impl_name(head):
    """The type that an `impl` line is for: `impl<T> Trait for Type<T> {` gives `Type`."""
    rest = head[len("impl"):].lstrip() if head.startswith("impl") else head
    if rest.startswith("<"):  # the generic parameters, which may nest
        depth = 0
        for index, c in enumerate(rest):
            depth += c == "<"
            depth -= c == ">"
            if depth == 0:
                rest = rest[index + 1:].lstrip()
                break
    cut = re.split(r"\s+for\s+", re.split(r"\bwhere\b|\{", rest)[0], maxsplit=1)
    found = re.match(r"[&\s]*(?:mut\s+)?([A-Za-z_][\w:]*)", cut[-1])
    return found.group(1).split("::")[-1] if found else None


def scan_doc_comments(text):
    """(blocks, modules): the doc comments of one source file, each with the path of the item
    that it is on (`("inner", "twice")`), and the `mod name;` lines, as (path of the
    enclosing inline modules, name).

    This reads lines, not Rattle: braces in raw strings or in a macro can make a path wrong,
    and a path is only the name that a test is shown with."""
    blocks, modules = [], []
    names, depth, pending, in_block = [], 0, None, False  # names: (depth it opened at, name)
    current, waiting = None, []
    long, open_comments = None, 0  # a `/** */` or `/*! */` that goes on, as `current` is
    for number, raw in enumerate(text.splitlines(), 1):
        stripped = raw.strip()
        if (long is None and not in_block and stripped.startswith(("/**", "/*!"))
                and not stripped.startswith(("/***", "/**/"))):
            if current is not None:
                _end_block(current, names, waiting, blocks)
                current = None
            long, open_comments = (number, stripped[2] == "!", []), 1
            raw = raw.lstrip()[3:]
        if long is not None:
            end, open_comments = source_text._comment_end(raw, open_comments)
            long[2].append(raw if end is None else raw[:end - 2])
            if end is None:
                continue
            _end_block((long[0], long[1], source_text._long_comment_lines(long[2])), names, waiting, blocks)
            long, raw = None, raw[end:]  # what follows the comment is code
            stripped = raw.strip()
        if not in_block and stripped.startswith(("///", "//!")) and not stripped.startswith("////"):
            inner = stripped.startswith("//!")
            body = raw.lstrip()[3:]
            body = body[1:] if body.startswith(" ") else body
            if current is not None and current[1] != inner:
                _end_block(current, names, waiting, blocks)
                current = None
            if current is None:
                current = (number, inner, [])
            current[2].append(body)
            continue
        if current is not None:
            _end_block(current, names, waiting, blocks)
            current = None
        code, in_block = source_text._code_without_strings(raw, in_block)
        head = code.strip()
        if not head or head.startswith(("#[", "#![")):
            continue  # a blank line or an attribute: the docs wait for their item
        item = _ITEM_HEAD.match(head)
        is_impl = _IMPL_HEAD.match(head) is not None
        label = None
        if item:
            label = item.group(2)
            if item.group(1) == "mod" and re.search(r"\bmod\s+\w+\s*;", head):
                modules.append((tuple(n for _, n in names), item.group(2)))
        elif is_impl:
            label = _impl_name(head)
        for block in waiting:
            block.path = tuple(n for _, n in names) + ((label,) if label else ())
            blocks.append(block)
        waiting = []
        if item and item.group(1) in _NAMES_A_BLOCK or is_impl:
            pending = label
        for c in code:
            if c == "{":
                if pending:
                    names.append((depth, pending))
                pending = None
                depth += 1
            elif c == "}":
                depth -= 1
                if names and names[-1][0] == depth:
                    names.pop()
            elif c == ";":
                pending = None
    if current is not None:
        _end_block(current, names, waiting, blocks)
    for block in waiting:  # docs with no item after them: the end of the file
        block.path = tuple(n for _, n in names)
        blocks.append(block)
    return blocks, modules


def _end_block(current, names, waiting, blocks):
    block = DocBlock(*current)
    if block.inner:  # `//!` documents the module that it is in
        block.path = tuple(n for _, n in names)
        blocks.append(block)
    else:
        waiting.append(block)


class DocTest:
    """One fenced example: where it is, how it ends, and its code."""

    def __init__(self, crate, file, line, path, flags, code):
        self.crate, self.file, self.line, self.path = crate, file, line, path
        self.flags, self.code = flags, code
        self.name = "%s - %s(line %d)" % (file, "::".join(path) + " " if path else "", line)


def fence_flags(info):
    """None if the fence is not Rattle code (`text`, `console`, `antt`...), else the set of its
    words that matter (`ignore`, `no_run`, `should_panic`, `compile_fail`, ...)."""
    words = [w.lstrip(".") for w in re.split(r"[\s,{}]+", info.strip()) if w]
    flags = set()
    for word in words:
        if word in _FENCE_RUNS or _FENCE_EDITION.fullmatch(word):
            continue
        if word in _FENCE_FLAGS:
            flags.add(word)
        elif _FENCE_IGNORE_FOR.fullmatch(word):
            flags.add("ignore")
        else:
            return None  # a language that is not Rattle, or a word that rustdoc does not know
    return flags


def fenced_examples(block):
    """(line number, flags, code) of each Rattle example in a doc block. Lines that start with
    `# ` are kept for the compiler (they are only hidden when docs are shown), and `##` is `#`."""
    found, lines, i = [], block.lines, 0
    while i < len(lines):
        opening = re.match(r"(```+|~~~+)(.*)$", lines[i])
        if not opening:
            i += 1
            continue
        fence, flags = opening.group(1), fence_flags(opening.group(2))
        start = i
        i += 1
        body = []
        while i < len(lines) and not re.match(re.escape(fence[0]) + "{%d,}\\s*$" % len(fence),
                                              lines[i]):
            body.append(lines[i])
            i += 1
        i += 1
        if flags is not None:
            found.append((block.line + start, flags, "\n".join(_unhide(l) for l in body) + "\n"))
    return found


def _unhide(line):
    stripped = line.lstrip()
    lead = line[:len(line) - len(stripped)]
    if stripped == "#" or stripped.startswith("# "):
        return lead + stripped[2:]
    if stripped.startswith("##"):
        return lead + stripped[1:]
    return line


def wrap_example(code):
    """The program for an example: the code, in `fn main() { ... }` unless it has a `main`.
    `#![...]` and `extern crate` lines go above it, as rustdoc puts them. An example that ends
    with `(())`, as `Ok::<(), E>(())` does, may use `?`: it is the body of a function that
    returns that `Result`, and an `Err` is a panic."""
    if _MAIN.search(code):
        return code
    top, rest = [], []
    for line in code.splitlines():
        (top if line.lstrip().startswith(("#![", "extern crate")) else rest).append(line)
    before, after = "fn main() {\n", "}\n"
    if _GIVES_A_RESULT.search(code):
        before += "fn _inner() -> core::result::Result<(), impl std::fmt::Debug> {\n"
        after = "}\n_inner().unwrap()\n}\n"
    return "".join(l + "\n" for l in top) + before + "".join(l + "\n" for l in rest) + after


def module_files(root):
    """Each source file that the crate root reaches through `mod name;`: (file, module path).
    A missing file is not an error here: the compiler says so when it builds the crate."""
    out, todo = [], [(root, ())]
    while todo:
        file, prefix = todo.pop(0)
        try:
            text = file.read_text(encoding="utf-8")
        except OSError:
            continue
        out.append((file, prefix, text))
        # the crate's root and a mod.rt have their children beside them, and foo.rt has them in foo/
        folder = file.parent if not prefix or file.stem == "mod" else file.parent / file.stem
        for inside, name in scan_doc_comments(text)[1]:
            where = folder.joinpath(*inside)
            for candidate in (where / (name + ".rt"), where / (name + ".rs"),
                              where / name / "mod.rt", where / name / "mod.rs"):
                if candidate.is_file():
                    todo.append((candidate, prefix + inside + (name,)))
                    break
    return out


def collect_doc_tests(package):
    """{crate name: [DocTest]} for the libraries of the package, in file and line order."""
    tests = {}
    for name, root, _ in package_programs.doc_crates(package):
        found = []
        for file, prefix, text in module_files(root):
            blocks, _ = scan_doc_comments(text)
            shown = file.relative_to(package).as_posix()
            for block in blocks:
                for line, flags, code in fenced_examples(block):
                    found.append(DocTest(name, shown, line, prefix + block.path, flags, code))
        found.sort(key=lambda t: (t.file, t.line))
        tests[name] = found
    return tests


def run_doc_test(test, compiler, crates, folder, index):
    """(verdict, text) for one example: verdict is "ok", "ignored" or "FAILED", and text is
    what the compiler or the program printed, for a failure."""
    if "ignore" in test.flags:
        return "ignored", ""
    if "test_harness" in test.flags:
        return "ignored", "test_harness is not supported (Rattle's harness is a Bazel rule)"
    extension = crates[test.crate][0].suffix
    example = folder / ("example%d%s" % (index, extension))
    example.write_text(wrap_example(test.code), encoding="utf-8")
    program = folder / ("example%d.bin" % index)
    command = package_programs.build_command(compiler, crates, test, example, program)
    try:
        built = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               text=True, encoding="utf-8", errors="replace",
                               timeout=package_programs._DOC_BUILD_SECONDS, check=False)
    except subprocess.TimeoutExpired:
        return "FAILED", "the build took more than %d seconds" % package_programs._DOC_BUILD_SECONDS
    if "compile_fail" in test.flags:
        if built.returncode == 0:
            return "FAILED", "this example is marked `compile_fail`, and it compiled"
        return "ok", ""
    if built.returncode != 0:
        return "FAILED", "the example did not compile:\n" + terminal._output_of(built)
    if "no_run" in test.flags:
        return "ok", ""
    try:
        ran = subprocess.run([str(program)], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, encoding="utf-8",
                             errors="replace", timeout=_DOC_RUN_SECONDS, check=False)
    except subprocess.TimeoutExpired:
        return "FAILED", "the example ran for more than %d seconds" % _DOC_RUN_SECONDS
    if "should_panic" in test.flags:
        if ran.returncode in terminal._PANICKED:
            return "ok", ""
        return "FAILED", ("test did not panic as expected (status %d)\n" % ran.returncode
                          + terminal._output_of(ran))
    if ran.returncode != 0:
        return "FAILED", ("the example %s (status %d)\n" % (
            "panicked" if ran.returncode in terminal._PANICKED else "ended", ran.returncode)
            + terminal._output_of(ran))
    return "ok", ""


def run_doc_command(args, only_if_package=False):
    """The doc tests of the package that you are in; exit 101 if one fails."""
    package = projects.package_root(Path.cwd().resolve())
    if package is None:
        if only_if_package:
            return
        safe_files.die("no %s in %s or above it: doc tests belong to a package" % (safe_files.MANIFEST, Path.cwd()))
    passed, failed, ignored = run_doc_tests(package, args)
    if not (passed or failed or ignored) and not only_if_package:
        print("cargo rattle: no doc tests in %s" % package)
    if failed:
        sys.exit(terminal.FAILED)


def run_doc_tests(package, args):
    """Run the examples of every library of the package. Returns (passed, failed, ignored)."""
    tests = collect_doc_tests(package)
    crates = {name: (root, deps) for name, root, deps in package_programs.doc_crates(package)}
    chosen_of = {name: [t for t in found if not args.filter or args.filter in t.name]
                 for name, found in tests.items()}
    todo_of = {name: [t for t in chosen if t.flags.isdisjoint({"ignore", "test_harness"})]
               for name, chosen in chosen_of.items()}
    # No compiler, or a pinned toolchain that is not installed, is an error only when something needs it.
    count = sum(map(len, todo_of.values()))
    compiler = (compilers.compiler_for_programs(args.compiler, " to run %d doc test%s (--no-doc leaves them out)"
                                                % (count, "" if count == 1 else "s"))
                if args.compiler or count else None)
    for name, todo in todo_of.items():  # refuse before the first line of output
        unknown = [d for d in crates[name][1] if d not in crates and d not in compilers._DOC_LIBRARIES]
        if todo and unknown:
            safe_files.die("`%s` depends on %s, which is not a crate of this package or of the compiler's "
                           "std, so its doc tests cannot be built here" % (name, ", ".join(unknown)))
    totals = [0, 0, 0]
    for name, found in tests.items():
        chosen = chosen_of[name]
        if not found:
            continue
        print("\n   Doc-tests %s" % name)
        print("\nrunning %d doc test%s" % (len(chosen), "" if len(chosen) == 1 else "s"))
        with tempfile.TemporaryDirectory(prefix="cargo-rattle-doc-") as scratch:
            with ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
                futures = [pool.submit(run_doc_test, t, compiler, crates, Path(scratch), i)
                           for i, t in enumerate(chosen)]
                results = [f.result() for f in futures]
        failures = []
        for test, (verdict, text) in zip(chosen, results):
            print("test %s ... %s" % (test.name, verdict))
            totals[{"ok": 0, "FAILED": 1, "ignored": 2}[verdict]] += 1
            if verdict == "FAILED":
                failures.append((test, text))
        if failures:
            print("\nfailures:")
            for test, text in failures:
                print("\n---- %s stdout ----\n%s" % (test.name, text.rstrip()))
            print("\nfailures:")
            for test, _ in failures:
                print("    %s" % test.name)
        passed = sum(1 for v, _ in results if v == "ok")
        print("\ntest result: %s. %d passed; %d failed; %d ignored; %d filtered out"
              % ("FAILED" if failures else "ok", passed, len(failures),
                 sum(1 for v, _ in results if v == "ignored"), len(found) - len(chosen)))
    return tuple(totals)
