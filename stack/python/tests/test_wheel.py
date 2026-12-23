# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""Tests of wheel.py. In most, cargo rattle and the C compiler are stand-ins. RealWheel makes the example's
wheel with the real compiler, installs it with pip into a fresh virtual environment, with no package index,
and runs fast/test_fast.py there. It runs only when $RATTLE_COMPILER names a compiler package, and then it
fails where anything is missing: rattle-programs.yml runs it.

Run: python3 -m unittest discover -s stack/python/tests
"""

import base64
import contextlib
import hashlib
import importlib.util
import io
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile
from email.parser import Parser
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent.parent
SCRIPT, EXAMPLE = HERE / "wheel.py", HERE / "fast"
spec = importlib.util.spec_from_file_location("wheel", SCRIPT)
wheel = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wheel)
REAL_RUN = wheel.run

ELF = b"\x7fELF\x02\x01\x01" + bytes(11) + b"\x3e\x00" + b"the rest of an x86-64 file"
PYPROJECT = """[project]
name = "Two.Words-here"
version = "1.2"
readme = "README.md"
[tool.rattle]
crate = "two"
module = "two"
binding = "two.c"
"""


class Tools:
    """The stand-in for cargo rattle and the C compiler."""

    def __init__(self):
        self.commands, self.output, self.library, self.fail, self.script = [], ELF, "libtwo.a", None, None

    def __call__(self, command, cwd):
        command = [str(c) for c in command]
        self.commands.append(command)
        name = "cargo" if "build" in command else "cc"
        if name == self.fail:
            return 1
        if name == "cargo":
            out = Path(cwd) / "target" / "release"
            out.mkdir(parents=True, exist_ok=True)
            (out / self.library).write_bytes(b"!<arch>\n")
        else:
            self.script = (Path(cwd) / "exports.map").read_text(encoding="utf-8")
            Path(command[command.index("-o") + 1]).write_bytes(self.output)
        return 0


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name).resolve()
        self.folder, self.include = self.tmp / "crate", self.tmp / "include"
        self.folder.mkdir()
        self.include.mkdir()
        (self.include / "Python.h").write_text("")
        (self.folder / "two.c").write_text("")
        (self.folder / "README.md").write_text("# Two words\n\nWhat it does: né.\n", encoding="utf-8")
        self.project(PYPROJECT)
        self.tools = Tools()
        for patch in (mock.patch.object(wheel, "run", self.tools), mock.patch.dict(os.environ)):
            patch.start()
            self.addCleanup(patch.stop)
        os.environ.pop("CC", None)

    def project(self, text):
        (self.folder / "pyproject.toml").write_text(text, encoding="utf-8")

    def make(self, *words):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = wheel.main([str(self.folder), "--include", str(self.include), *words])
        return code, out.getvalue(), err.getvalue()

    def refused(self, *says, commands=0):
        code, out, err = self.make()
        self.assertEqual((code, out), (1, ""), err)
        for part in says:
            self.assertIn(part, err)
        self.assertEqual(len(self.tools.commands), commands)
        self.assertEqual(list(self.folder.glob("target/wheels/*")), [])


class Wheels(Base):
    NAME = "two_words_here-1.2-cp311-abi3-linux_x86_64.whl"

    def test_the_steps(self):
        code, out, err = self.make("--compiler", str(self.tmp / "sdk"))
        self.assertEqual(code, 0, err)
        cargo, cc = self.tools.commands
        self.assertEqual(cargo, [sys.executable, str(wheel.CARGO_RATTLE), "build", "--release",
                                 "--compiler", str(self.tmp / "sdk")])
        self.assertEqual(cc[0], "cc")
        for word in ("-shared", "-DPy_LIMITED_API=0x030B0000", "-I" + str(self.include), "-Wl,-z,nodelete",
                     str(self.folder / "two.c"), str(self.folder / "target/release/libtwo.a")):
            self.assertIn(word, cc)
        self.assertEqual(self.tools.script, "{\n  global:\n    PyInit_two;\n  local: *;\n};\n")
        self.assertEqual(out, str(self.folder / "target/wheels" / self.NAME) + "\n")

    def test_the_wheel(self):
        code, _, err = self.make("--out", str(self.tmp / "out"))
        self.assertEqual(code, 0, err)
        self.assertEqual([p.name for p in (self.tmp / "out").iterdir()], [self.NAME])
        with zipfile.ZipFile(self.tmp / "out" / self.NAME) as archive:
            self.assertIsNone(archive.testzip())
            files = {name: archive.read(name) for name in archive.namelist()}
            self.assertEqual(archive.getinfo("two.abi3.so").external_attr >> 16, 0o100755)
        info = "two_words_here-1.2.dist-info/"
        self.assertEqual(list(files), ["two.abi3.so", info + "METADATA", info + "WHEEL", info + "RECORD"])
        self.assertEqual(files["two.abi3.so"], ELF)
        rows = [row.split(",") for row in files[info + "RECORD"].decode().splitlines()]
        self.assertEqual([row[0] for row in rows], list(files))
        for name, digest, size in rows[:-1]:
            right = base64.urlsafe_b64encode(hashlib.sha256(files[name]).digest()).decode().rstrip("=")
            self.assertEqual((digest, size), ("sha256=" + right, str(len(files[name]))))
        self.assertEqual(rows[-1], [info + "RECORD", "", ""])
        kind = Parser().parsestr(files[info + "WHEEL"].decode())
        self.assertEqual((kind["Root-Is-Purelib"], kind["Tag"]), ("false", "cp311-abi3-linux_x86_64"))
        about = Parser().parsestr(files[info + "METADATA"].decode("utf-8"))
        self.assertEqual((about["Name"], about["Version"], about["Requires-Python"]),
                         ("Two.Words-here", "1.2", ">=3.11"))
        self.assertIn("né", about.get_payload())

    def test_what_is_trusted_is_printed_and_is_in_the_wheel(self):
        _, _, err = self.make()
        with zipfile.ZipFile(self.folder / "target/wheels" / self.NAME) as archive:
            about = archive.read("two_words_here-1.2.dist-info/METADATA").decode("utf-8")
        for number in ["T%d:" % n for n in range(1, 5)] + ["H%d:" % n for n in range(1, 9)]:
            self.assertEqual((err.count("- " + number), about.count("- " + number)), (1, 1), number)

    def test_the_same_input_gives_the_same_bytes(self):
        found = set()
        for where in ("a", "b"):
            self.make("--out", str(self.tmp / where))
            found.add((self.tmp / where / self.NAME).read_bytes())
        self.assertEqual(len(found), 1)

    def test_another_c_compiler(self):
        os.environ["CC"] = "my-cc"
        self.make()
        self.assertEqual(self.tools.commands[1][0], "my-cc")


class Refusals(Base):
    def test_a_project_that_is_not_right(self):
        for old, new, says in (
                ("[project]", "[projects]", "has no [project]"),
                ("[tool.rattle]", "[tool.other]", "has no [tool.rattle]"),
                ('version = "1.2"\n', "", "needs `version`"),
                ('"1.2"', '"1.2-x"', "can't be '1.2-x'"),
                ('"1.2"', '"1.2\\nTag: x"', "one line of text"),
                ("Two.Words-here", "../up", "can't be '../up'"),
                ('module = "two"', 'module = "two; *"', "can't be 'two; *'"),
                ('crate = "two"', 'crate = "../two"', "can't be '../two'"),
                ('"two.c"', '"three.c"', "there is no"),
                ("[tool.rattle]", 'dependencies = ["x"]\n[tool.rattle]', "`dependencies` of [project] isn't supported"),
                ("[tool.rattle]", "[tool.rattle]\nstrip = true", "`strip` of [tool.rattle] isn't known"),
                ("[tool.rattle]", 'requires-python = ">=3.8"\n[tool.rattle]', "`requires-python` has to be"),
                ("README.md", "gone.md", "gone.md can't be read"),
                ("[project]", "[project", "pyproject.toml can't be read")):
            with self.subTest(new or old):
                self.project(PYPROJECT.replace(old, new, 1))
                self.refused(says)

    def test_no_pyproject(self):
        (self.folder / "pyproject.toml").unlink()
        self.refused("pyproject.toml can't be read")

    def test_a_crate_that_is_not_built(self):
        self.tools.fail = "cargo"
        self.refused("the crate `two` was not built", commands=1)

    def test_a_crate_that_makes_no_static_library(self):
        self.tools.library = "two.rto"
        self.refused('needs "staticlib"', commands=1)

    def test_no_headers(self):
        (self.include / "Python.h").unlink()
        self.refused("no Python.h", "--include", commands=1)

    def test_a_binding_that_does_not_compile(self):
        self.tools.fail = "cc"
        self.refused("the binding was not compiled and linked", commands=2)

    def test_a_file_for_another_machine(self):
        for output in (b"\xcf\xfa\xed\xfe" + bytes(30), ELF.replace(b"\x3e", b"\xb7"), b""):
            with self.subTest(output[:4]):
                self.tools.commands.clear()
                self.tools.output = output
                self.refused("made no x86-64 Linux file", commands=2)

    def test_a_tool_that_is_not_there(self):
        with self.assertRaises(wheel.Refusal):
            REAL_RUN([str(self.tmp / "nothing")])


@unittest.skipUnless(os.environ.get("RATTLE_COMPILER"), "needs $RATTLE_COMPILER (a Linux package)")
class RealWheel(unittest.TestCase):
    def run_it(self, *command, cwd):
        done = subprocess.run([str(c) for c in command], cwd=cwd, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, text=True, encoding="utf-8")
        self.assertEqual(done.returncode, 0, "%s\n%s" % (command, done.stdout))
        return done.stdout

    def test_pip_installs_it_offline_and_python_calls_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp).resolve()
            shutil.copytree(EXAMPLE, tmp / "fast", ignore=shutil.ignore_patterns("target"))
            self.run_it(sys.executable, SCRIPT, tmp / "fast", "--out", tmp / "wheels", cwd=tmp)
            (made,) = (tmp / "wheels").iterdir()
            self.run_it(sys.executable, "-m", "venv", tmp / "venv", cwd=tmp)
            python = tmp / "venv" / "bin" / "python"
            self.run_it(python, "-m", "pip", "install", "--no-index", "--disable-pip-version-check", made, cwd=tmp)
            shutil.copy(EXAMPLE / "test_fast.py", tmp)
            said = self.run_it(python, "-B", "test_fast.py", cwd=tmp)
            self.assertIn("\nOK\n", said)
            self.assertNotIn("skipped", said)


if __name__ == "__main__":
    unittest.main()
