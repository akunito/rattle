# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""Tests of how `cargo-rattle` starts and of how its modules use each other.

The command is the small file `cargo-rattle` with the folder `cargo_rattle` beside it. It has to start
through a link, from a folder with a space in its name and as one zip file, and to say what is wrong when
it was copied alone.

Run: python3 -m unittest discover -s tests -v
"""

import ast
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipapp
from pathlib import Path

TOOL = Path(__file__).resolve().parents[1]
NO_CACHE = shutil.ignore_patterns("__pycache__")


def start(program, folder):
    """Run `program --version` in `folder`, with nothing of this process's own module path."""
    env = {k: v for k, v in os.environ.items() if k not in ("PYTHONPATH", "PYTHONSAFEPATH")}
    return subprocess.run([sys.executable, "-B", str(program), "--version"], cwd=folder, env=env,
                          capture_output=True, text=True, timeout=120)


def uses(tree):
    """The modules of the package that a module imports."""
    return {a.name for n in ast.walk(tree) if isinstance(n, ast.ImportFrom) and n.level == 1 and n.module is None
            for a in n.names}


def circle(graph):
    """A circle in {module: the modules it uses}, as a list that ends where it starts, or None."""
    done = set()

    def visit(module, path):
        if module in path:
            return path[path.index(module):] + [module]
        if module in done:
            return None
        for other in sorted(graph.get(module, ())):
            found = visit(other, path + [module])
            if found:
                return found
        done.add(module)
        return None

    for module in sorted(graph):
        found = visit(module, [])
        if found:
            return found
    return None


class Starting(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.folder = Path(scratch.name).resolve()

    def copy(self, name):
        there = self.folder / name
        there.mkdir()
        shutil.copy(TOOL / "cargo-rattle", there)
        shutil.copytree(TOOL / "cargo_rattle", there / "cargo_rattle", ignore=NO_CACHE)
        return there / "cargo-rattle"

    def assert_starts(self, program):
        done = start(program, self.folder)
        self.assertEqual((done.returncode, done.stderr), (0, ""))
        self.assertRegex(done.stdout, r"\d+\.\d+\.\d+")

    def test_through_a_link(self):
        link = self.folder / "cargo-rattle"
        try:
            link.symlink_to(TOOL / "cargo-rattle")
        except OSError as error:  # Windows asks for a right to make links
            self.skipTest("no link can be made here: %s" % error)
        self.assert_starts(link)

    def test_from_a_folder_with_a_space_in_its_name(self):
        self.assert_starts(self.copy("my tools"))

    def test_a_folder_of_the_project_is_not_taken_for_the_command(self):
        project = self.folder / "cargo_rattle"
        project.mkdir()
        (project / "__init__.py").write_text("raise SystemExit('the project ran')\n", encoding="utf-8")
        (project / "cli.py").write_text("", encoding="utf-8")
        self.assert_starts(TOOL / "cargo-rattle")

    def test_alone_it_says_what_is_missing(self):
        shutil.copy(TOOL / "cargo-rattle", self.folder)
        done = start(self.folder / "cargo-rattle", self.folder)
        self.assertEqual(done.returncode, 1)
        self.assertIn("the folder cargo_rattle is missing", done.stderr)
        self.assertNotIn("Traceback", done.stderr)

    def test_as_one_file(self):
        # The way that README.md, "Install", gives.
        source = self.folder / "one"
        shutil.copytree(TOOL / "cargo_rattle", source / "cargo_rattle", ignore=NO_CACHE)
        there = self.folder / "elsewhere"
        there.mkdir()
        zipapp.create_archive(source, there / "cargo-rattle", main="cargo_rattle.cli:main")
        self.assert_starts(there / "cargo-rattle")


class Modules(unittest.TestCase):
    def setUp(self):
        self.trees = {p.stem: ast.parse(p.read_text(encoding="utf-8"))
                      for p in (TOOL / "cargo_rattle").glob("*.py") if p.stem != "__init__"}

    def test_no_two_modules_need_each_other(self):
        self.assertGreater(len(self.trees), 40)
        self.assertIsNone(circle({name: uses(tree) for name, tree in self.trees.items()}))

    def test_a_circle_is_found(self):
        self.assertEqual(circle({"a": {"b"}, "b": {"c"}, "c": {"b"}}), ["b", "c", "b"])
        self.assertIsNone(circle({"a": {"b", "c"}, "b": {"c"}, "c": set()}))

    def test_each_module_says_what_it_owns_and_what_it_never_does(self):
        for name, tree in self.trees.items():
            with self.subTest(name):
                doc = ast.get_docstring(tree) or ""
                self.assertRegex(doc, r"(?m)^(Owns: |This module owns )")
                self.assertRegex(doc, r"(?m)^Never: ")

    def test_modules_are_used_by_their_names(self):
        for name, tree in self.trees.items():
            for node in ast.walk(tree):
                if isinstance(node, ast.ImportFrom) and node.level:
                    self.assertIsNone(node.module, "%s.py line %d: write `from . import MODULE`" % (name, node.lineno))


if __name__ == "__main__":
    unittest.main()
