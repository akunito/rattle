#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Move the planted bugs of stack/ from the one old list to a file for each crate.

Until December 2026 stack/controls.py held the planted bugs of every crate in
one list, so any two pull requests on stack/ conflicted there. Now each crate
has its own in stack/CRATE/controls.py. A branch from before that still adds
its rows to the old list. Merge main into it, and when git stops at
stack/controls.py:

    .github/scripts/split_controls.py move             # during that merge
    .github/scripts/split_controls.py move BRANCH MAIN [--dry-run]

It compares three lists row by row (the last common commit, the branch, main)
and brings to the crates' files what the branch added, changed or took out. It
never guesses: where both sides changed the same planted bug, or a row is
written in a way it does not know, it says so, writes nothing and exits 1. Two
sides that each only add tests to one planted bug do agree: it gets them all.
What the branch changed in the runner itself is merged by git's own rules.

    .github/scripts/split_controls.py split COMMIT     # how the split was made

writes the crates' files from the old list of COMMIT.
"""
import argparse
import ast
import posixpath
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import NamedTuple

ROOT = Path(__file__).resolve().parents[2]
RUNNER = "stack/controls.py"
HEADER = '''# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of %s. Literals only: it reads this file, and runs none of it."""
'''
COLUMNS = "# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)\n"
# Headings of the old list that say nothing about the row below them.
HEADINGS = {
    "# tls controls begin", "# tls controls end",
    "# x509: each plants one bug and names the one test that must fail.",
    "# https-client: each plants one bug and names the test that must fail.",
    "# End of the registry of components.",
}


class NotSure(Exception):
    """The rows cannot be moved without a person's decision."""


class Row(NamedTuple):
    crate: str
    path: str  # below stack/
    old: str
    new: str
    tests: tuple
    text: str  # as it stands in the crate's file, with the comment above it

    @property
    def bug(self):
        return self[:4]


def segment(lines, node):
    """The characters of NODE as (first line, column, last line, column), counted in str, not in bytes."""
    first, last = node.lineno - 1, node.end_lineno - 1
    return (first, len(lines[first].encode()[:node.col_offset].decode()),
            last, len(lines[last].encode()[:node.end_col_offset].decode()))


def tests_in(node, constants):
    """The names that the last part of a row gives."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return (node.value,)
    if isinstance(node, ast.Name) and node.id in constants:
        return constants[node.id]
    if isinstance(node, (ast.Tuple, ast.List)):
        return tuple(name for part in node.elts for name in tests_in(part, constants))
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        return tests_in(node.left, constants) + tests_in(node.right, constants)
    raise NotSure(f"line {node.lineno}: the tests of a planted bug are not plain names")


def said(row):
    return f"{row.path}: {row.old.strip().splitlines()[0][:70] if row.old.strip() else repr(row.old)}"


def listed(source, what):
    """(the lines of SOURCE, its list CONTROLS, {constant: value}, {constant: its node}) read as data."""
    lines = source.splitlines(keepends=True)
    try:
        body = ast.parse(source).body
    except SyntaxError as e:
        raise NotSure(f"{what} is not Python: {e}") from None
    found, constants, nodes = [], {}, {}
    for node in body:
        if not isinstance(node, ast.Assign) or len(node.targets) != 1 or not isinstance(node.targets[0], ast.Name):
            continue
        name = node.targets[0].id
        if name == "CONTROLS":
            found.append(node.value)
        elif not found:
            try:
                constants[name], nodes[name] = tests_in(node.value, constants), node
            except NotSure:
                pass  # a constant of the runner that no row can use
    if len(found) != 1 or not isinstance(found[0], ast.List):
        raise NotSure(f"{what} does not hold one list CONTROLS")
    return lines, found[0], constants, nodes


def rows_in(lines, block, constants, what, crate=None):
    """The rows of a list. With CRATE they are those of the crate's own file; without, of the old list."""
    rows, at = [], block.lineno
    first = 0 if crate else 1
    for node in block.elts:
        where = f"{what} line {node.lineno}"
        if not isinstance(node, ast.Tuple) or len(node.elts) != first + 4 or \
                not all(isinstance(e, ast.Constant) and isinstance(e.value, str) for e in node.elts[:-1]):
            raise NotSure(f"{where}: not a row of plain strings")
        begin, end = node.lineno - 1, node.end_lineno
        above = lines[at:begin]
        if begin < at or lines[begin][:segment(lines, node)[1]].strip() or \
                lines[end - 1][segment(lines, node)[3]:].strip() not in (",", "") or \
                any(line.strip() and not line.strip().startswith("#") for line in above):
            raise NotSure(f"{where}: a row starts and ends on lines of its own")
        at = end
        parts = [e.value for e in node.elts[:-1]]
        body = lines[begin:end]
        if not crate:
            # ("ui", "ui/src/diff.rs", ...) becomes ("src/diff.rs", ...); a file of another crate keeps its place.
            (one, left, _, _), (_, _, two, right) = segment(lines, node.elts[0]), segment(lines, node.elts[1])
            if one != two:
                raise NotSure(f"{where}: the crate and its file are on two lines")
            path = '"%s"' % posixpath.relpath(parts[1], parts[0])
            body[one - begin] = lines[one][:left] + path + lines[one][right:]
        text = "".join(body).rstrip()
        text = text if text.endswith("),") else text + ","
        folder = crate or parts[0]
        notes = [line for line in above if line.strip() and line.strip() not in HEADINGS
                 and (crate or folder == "x509" or not line.strip().startswith("# x509"))]
        path = posixpath.normpath(posixpath.join(folder, parts[0])) if crate else parts[1]
        rows.append(Row(folder, path, parts[-2], parts[-1], tests_in(node.elts[-1], constants),
                        "".join(notes) + text + "\n"))
    left = [line.strip() for line in lines[at:block.end_lineno - 1] if line.strip()]
    if set(left) - HEADINGS:
        raise NotSure(f"{what}: text after the last row belongs to no row: {left[0]}")
    seen = set()
    for row in rows:
        if row.bug in seen:
            raise NotSure(f"{what} plants one bug twice: {said(row)}")
        seen.add(row.bug)
    return rows


def old_list(source, what, apart=()):
    """(rows, {name: value} of the constants APART, the text without both) of an old stack/controls.py."""
    lines, block, constants, nodes = listed(source, what)
    rows = rows_in(lines, block, constants, what)
    first, column, last, _ = segment(lines, block)
    text = lines[:first] + [lines[first][:column] + "[]\n"] + lines[last + 1:]
    apart = [name for name in nodes if name in apart]
    for name in sorted(apart, key=lambda name: -nodes[name].lineno):
        del text[nodes[name].lineno - 1:nodes[name].end_lineno]
    return rows, {name: constants[name] for name in apart}, "".join(text)


def is_old(source):
    """Whether SOURCE is a stack/controls.py that holds rows itself."""
    try:
        return bool(listed(source, "")[1].elts)
    except NotSure:
        return False


def crate_file(source, crate):
    """(the text above the rows, the rows, the text below them) of stack/CRATE/controls.py."""
    what = f"stack/{crate}/controls.py"
    lines, block, constants, _ = listed(source, what)
    if block.lineno == block.end_lineno:
        raise NotSure(f"{what}: the list starts and ends on one line")
    return "".join(lines[:block.lineno]), rows_in(lines, block, constants, what, crate), "".join(lines[block.end_lineno - 1:])


def split(source):
    """{crate: the text of its file} from an old stack/controls.py."""
    lines, block, constants, nodes = listed(source, RUNNER)
    files = {}
    for row in rows_in(lines, block, constants, RUNNER):
        files.setdefault(row.crate, []).append(row.text)
    out = {}
    for crate, rows in files.items():
        used = {n.id for e in block.elts if e.elts[0].value == crate for n in ast.walk(e) if isinstance(n, ast.Name)}
        above = ""
        if used:
            start = min(nodes[name].lineno for name in used) - 1
            while lines[start - 1].startswith("#"):
                start -= 1
            above = "".join(lines[start:max(nodes[name].end_lineno for name in used)]) + "\n"
        out[crate] = HEADER % crate + "\n" + above + COLUMNS + "CONTROLS = [\n" + "".join(rows) + "]\n"
    return out


def with_tests(row, tests):
    """ROW with TESTS in place of its own."""
    lines = ("[\n" + row.text + "]").splitlines(keepends=True)
    node = ast.parse("".join(lines)).body[0].value.elts[0].elts[-1]
    if any(isinstance(n, ast.Name) for n in ast.walk(node)):
        raise NotSure(f"{said(row)}: both sides changed its tests, and they are a constant")
    first, left, last, right = segment(lines, node)
    names, line = [], "("
    for i, test in enumerate(tests):
        name = f'"{test}"' + (")" if i == len(tests) - 1 else ",")
        if len(line) + len(name) > 110 and line.strip(" ("):
            names.append(line)
            line = "      "
        line += name if line.endswith(("(", "      ")) else " " + name
    text = "".join(lines[1:first]) + lines[first][:left] + "\n".join(names + [line]) + lines[last][right:] + "".join(lines[last + 1:-1])
    return row._replace(tests=tuple(tests), text=text)


def only_tests_added(base, side):
    """The tests that SIDE adds to a row of BASE; None when it changes anything else in it."""
    plain = with_tests(side, base.tests).text == with_tests(base, base.tests).text
    return [t for t in side.tests if t not in base.tests] if plain and set(base.tests) <= set(side.tests) else None


def three_way(base, branch, main):
    """The rows of MAIN with what BRANCH changed since BASE. Each is {bug: row}, in the order of its list."""
    out = dict(main)
    came = [bug for bug in branch if bug not in base]
    for bug, was in base.items():
        now, here = branch.get(bug), main.get(bug)
        # (a row is its text: one that names a constant is not changed by a change of the constant)
        if now and now.text == was.text:
            continue
        if now is None:
            if here and here.text == was.text:
                del out[bug]
            elif here is not None:
                raise NotSure(f"{said(was)}: the branch takes this row out, and main changed it")
            elif any(new[:2] == bug[:2] and new not in main for new in came):
                raise NotSure(f"{said(was)}: the branch and main both replaced this row")
        elif here is None:
            raise NotSure(f"{said(was)}: the branch changed this row, and main took it out")
        elif here.text == was.text:
            out[bug] = now
        elif here.text != now.text:
            ours, theirs = only_tests_added(was, here), only_tests_added(was, now)
            if ours is None or theirs is None:
                raise NotSure(f"{said(was)}: the branch and main both changed this row")
            out[bug] = with_tests(here, here.tests + tuple(t for t in theirs if t not in ours))
    order = list(out)
    before = {}
    last = {}
    for bug in branch:
        before[bug] = last.get(bug[0])
        last[bug[0]] = bug
    for bug in came:
        if bug in main:
            if main[bug].text != branch[bug].text:
                raise NotSure(f"{said(branch[bug])}: the branch and main both added this row, and they differ")
            continue
        if any(m[:3] == bug[:3] and m not in base and m not in branch for m in main):
            raise NotSure(f"{said(branch[bug])}: the branch and main each plant their own bug in this text")
        near = before[bug]
        while near is not None and near not in out:
            near = before.get(near)
        mine = [i for i, other in enumerate(order) if other[0] == bug[0]]
        order.insert(order.index(near) + 1 if near else mine[0] if mine else len(order), bug)
        out[bug] = branch[bug]
    return {bug: out[bug] for bug in order}


def merged_constants(above, crate, was, now):
    """ABOVE, the text over the rows of CRATE's file, with the names that a branch added to its constants."""
    lines, _, here, nodes = listed(above + "]\n", f"stack/{crate}/controls.py")
    for name in sorted(set(here) & set(was) & set(now), key=lambda name: -nodes[name].lineno):
        if now[name] == was[name]:
            continue
        if now[name][:len(was[name])] != was[name] or not set(was[name]) <= set(here[name]):
            raise NotSure(f"{name}: the branch or main took a name out of it or put one in the middle")
        both = here[name] + tuple(test for test in now[name] if test not in here[name])
        lines[nodes[name].lineno - 1:nodes[name].end_lineno] = \
            [f"{name} = (\n"] + [f'    "{test}",\n' for test in both] + [")\n"]
    return "".join(lines[:-1])


def merged_runner(base, branch, main):
    """MAIN's runner with what BRANCH changed in the old one outside its rows, by git's three-way merge."""
    if base == branch:
        return main
    with tempfile.TemporaryDirectory(prefix="split-controls-") as tmp:
        paths = [Path(tmp) / name for name in ("main", "base", "branch")]
        for path, text in zip(paths, (main, base, branch)):
            path.write_text(text, encoding="utf-8", newline="")
        done = subprocess.run(["git", "merge-file", "-p", *map(str, paths)], capture_output=True)
    if done.returncode:
        raise NotSure(f"{RUNNER}: the branch and main changed the same lines of the runner; merge those by hand first")
    return done.stdout.decode("utf-8")


def moved(base, branch, runner, crates):
    """{file: text, or None for a file to delete} that brings a branch's rows to main.

    BASE and BRANCH are old texts of stack/controls.py; RUNNER is main's, and CRATES {crate: its file} on main."""
    if is_old(runner):
        raise NotSure("main still has the old list")
    there = {crate: crate_file(text, crate) for crate, text in crates.items()}
    apart = {name for crate, text in crates.items() for name in listed(text, crate)[2]}
    was, was_constants, was_runner = old_list(base, "the common commit", apart)
    now, now_constants, now_runner = old_list(branch, "the branch", apart)
    if set(was_constants) != set(now_constants):
        raise NotSure("the branch took a constant of the rows out or put one in")
    main = {row.bug: row for _, rows, _ in there.values() for row in rows}
    after = three_way({r.bug: r for r in was}, {r.bug: r for r in now}, main)
    out = {}
    if (text := merged_runner(was_runner, now_runner, runner)) != runner:
        out[RUNNER] = text
    for crate in sorted({bug[0] for bug in after} | set(there)):
        rows = [row for row in after.values() if row.crate == crate]
        old_above, before, below = there.get(crate) or (HEADER % crate + "\n" + COLUMNS + "CONTROLS = [\n", [], "]\n")
        above = merged_constants(old_above, crate, was_constants, now_constants)
        if above == old_above and [row.text for row in rows] == [row.text for row in before]:
            continue
        text = above + "".join(row.text for row in rows) + below if rows else None
        if rows and [row.text for row in crate_file(text, crate)[1]] != [row.text for row in rows]:
            raise NotSure(f"stack/{crate}/controls.py does not read back as it was written")
        out[f"stack/{crate}/controls.py"] = text
    return out


def git(*args, root=ROOT):
    return subprocess.run(["git", *args], cwd=root, check=True, capture_output=True).stdout.decode("utf-8")


def controls_at(commit, root):
    """(stack/controls.py, {crate: its file}) as COMMIT has them."""
    names = git("ls-tree", "-r", "--name-only", commit, "stack/", root=root).splitlines()
    crates = [m[1] for m in (re.fullmatch(r"stack/([\w-]+)/controls\.py", name) for name in names) if m]
    return git("show", f"{commit}:{RUNNER}", root=root), \
        {crate: git("show", f"{commit}:stack/{crate}/controls.py", root=root) for crate in crates}


def move(branch, main, root=ROOT):
    """What moved() gives for two commits; either may be the one that main's split is in."""
    if is_old(controls_at(main, root)[0]) and not is_old(controls_at(branch, root)[0]):
        branch, main = main, branch
    (text, own), (runner, crates) = controls_at(branch, root), controls_at(main, root)
    if not is_old(text):
        raise NotSure("neither side has rows in the old list: there is nothing to move")
    if own:
        raise NotSure("the branch has the old list and files of its own for " + ", ".join(own))
    bases = {git("show", f"{commit}:{RUNNER}", root=root) for commit in git("merge-base", "--all", branch, main, root=root).split()}
    if not bases or not all(map(is_old, bases)):
        raise NotSure("the branch and main have no common commit with the old list")
    # Two branches that merged each other have more than one last common commit. Each has to lead to the same files.
    found = [moved(base, text, runner, crates) for base in sorted(bases)]
    if any(other != found[0] for other in found[1:]):
        raise NotSure("the branch and main have several last common commits, and those lead to different rows")
    return found[0]


def write(files, root):
    for name, text in files.items():
        if text is None:
            (root / name).unlink()
        else:
            (root / name).write_text(text, encoding="utf-8", newline="")


def main(argv, root=ROOT):
    cli = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = cli.add_subparsers(dest="command", required=True)
    one = commands.add_parser("move", help="bring an open branch's rows to the crates' files")
    one.add_argument("commits", nargs="*", metavar="BRANCH MAIN", help="default: the two sides of the merge that is under way")
    one.add_argument("--dry-run", action="store_true", help="name the files, write nothing")
    commands.add_parser("split", help="write the crates' files from an old list").add_argument("commit")
    args = cli.parse_args(argv)
    try:
        if args.command == "split":
            files = {f"stack/{crate}/controls.py": text for crate, text in split(controls_at(args.commit, root)[0]).items()}
            write(files, root)
            print(f"split_controls: wrote {len(files)} files")
            return 0
        if len(args.commits) not in (0, 2):
            cli.error("move wants BRANCH and MAIN, or neither")
        merging = not args.commits
        if merging and subprocess.run(["git", "rev-parse", "-q", "--verify", "MERGE_HEAD"], cwd=root, capture_output=True).returncode:
            raise NotSure("no merge is under way: run git merge first, or name BRANCH and MAIN")
        files = move(*(args.commits or ("HEAD", "MERGE_HEAD")), root=root)
        if merging and not args.dry_run:
            if RUNNER not in files:  # git left its own attempt there, with conflict marks
                sides = [controls_at(commit, root)[0] for commit in ("HEAD", "MERGE_HEAD")]
                files[RUNNER] = next(text for text in sides if not is_old(text))
            write(files, root)
            git("add", "-A", "--", *files, root=root)
        elif not args.dry_run:
            write(files, root)
    except NotSure as e:
        print(f"split_controls: not sure, so nothing is written. {e}", file=sys.stderr)
        return 1
    for name, text in files.items():
        print(f"{'deleted' if text is None else 'wrote  '} {name}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
