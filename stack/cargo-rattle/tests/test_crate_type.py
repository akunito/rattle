# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""Tests for `crate-type` in Rattle.json: `build` makes a library that C links or loads.

The compiler and the C compiler are stand-ins, as in test_libc_image.py. The stand-in for `imports`
writes a real ELF object, since cargo-rattle reads the exported names from it. The last class builds a
library with the real compiler and links a C program with it. It runs only when $RATTLE_COMPILER names a
compiler package and `cc` and `nm` are in PATH: rattle-programs.yml runs it through real_compiler.py.

Run: python3 -m unittest discover -s tests -v
"""

import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from test_build import STD, write
from test_cargo_rattle import SCRIPT, cargo_rattle
from test_libc_image import Foreign, ForeignBase

LIBRARY = """use std::alloc::Heap;

#[global_allocator]
static HEAP: Heap = Heap;

#[unsafe(no_mangle)]
pub extern "C" fn add(a: i32, b: i32) -> i32 {
    a.wrapping_add(b)
}

#[unsafe(no_mangle)]
pub extern "C" fn sum_of_squares(count: u64) -> u64 {
    let squares: Vec<u64> = (1..count + 1).map(|it| it * it).collect();
    squares.iter().sum::<u64>()
}
"""


def elf_object(defined, wanted=()):
    """An ELF object for x86-64 that defines the functions `defined` and imports `wanted`."""
    strings, symbols = b"\0", bytes(24) + struct.pack("<IBBHQQ", 0, 3, 0, 1, 0, 0)
    for names, section, kind in ((wanted, 0, 0x10), (defined, 1, 0x12)):
        for name in names:
            symbols += struct.pack("<IBBHQQ", len(strings), kind, 0, section, 0, 0)
            strings += name.encode("utf-8") + b"\0"
    at = 64
    sections = bytes(64) + struct.pack("<IIQQQQIIQQ", 0, 1, 6, 0, at, 0, 0, 0, 16, 0)
    sections += struct.pack("<IIQQQQIIQQ", 0, 2, 0, 0, at, len(symbols), 3, 2, 8, 24)
    sections += struct.pack("<IIQQQQIIQQ", 0, 3, 0, 0, at + len(symbols), len(strings), 0, 0, 1, 0)
    header = b"\x7fELF\x02\x01\x01" + bytes(9) + struct.pack(
        "<HHIQQQIHHHHHH", 1, 62, 1, 0, 0, at + len(symbols) + len(strings), 0, 64, 0, 0, 64, 4, 3)
    return header + symbols + strings + sections


class Library(Foreign):
    """The stand-in for a library: `imports` writes an object with `exports`, and the version script is
    kept when the C compiler gets it."""

    def __init__(self):
        super().__init__()
        self.refusal, self.exports, self.script = None, ["sum_of_squares", "add"], None

    def __call__(self, command, cwd):
        for word in command:
            if word.startswith("-Wl,--version-script="):
                self.script = (Path(cwd) / word.partition("=")[2]).read_text(encoding="utf-8")
        done = super().__call__(command, cwd)
        if command[1] == "imports":
            Path(command[command.index("--output") + 1]).write_bytes(elf_object(self.exports, ["malloc"]))
        return done


class CBase(ForeignBase):
    def setUp(self):
        super().setUp()
        self.fake = Library()
        patcher = mock.patch.object(cargo_rattle.building, "run_compiler", self.fake)
        patcher.start()
        self.addCleanup(patcher.stop)

    def library(self, types=("cdylib", "staticlib"), name="adder", **more):
        folder = self.work / name
        write(folder / "src/lib.rt", LIBRARY)
        crates = {name: {"path": ".", "deps": ["std"], "crate-type": types}, **more}
        write(folder / "Rattle.json", json.dumps({"name": name, "version": "0.1.0", "crates": crates}))
        return folder

    def files(self, folder, profile="debug"):
        """What C would use, and what a build should not leave."""
        return sorted(p.name for p in (folder / "target" / profile).iterdir()
                      if p.is_file() and not p.name.startswith("adder."))


class Plan(CBase):
    def test_both_kinds_are_made_from_the_same_objects(self):
        folder = self.library()
        code, _, err = self.build(folder)
        self.assertEqual(code, 0, err)
        self.assertEqual(self.fake.tools(),
                         ["interface", "bodies", "object", "imports", "cc", "link", "archive"])
        self.assertEqual(self.files(folder), ["libadder.a", "libadder.so"])
        out = folder / "target/debug"
        objects = [str(out / "adder.rto")] + [str(self.compiler / "std" / (lib + ".rts")) for lib in STD]
        for step in ("imports", "link", "archive"):
            (command,) = self.fake.commands(step)
            self.assertEqual(command[command.index("--output") + 2:], objects, step)
            self.assertEqual(command[command.index("--crate-name") + 1], "adder")
            self.assertEqual("--unproved" in command, step != "imports")
        self.assertIn("Linking `adder` for C (libadder.so, libadder.a), with 2 exported functions", err)
        self.assertEqual(err.count("nothing was proved"), 1)

    def test_the_c_compiler_exports_only_the_functions_for_c_and_keeps_the_library_loaded(self):
        folder = self.library(["cdylib"])
        self.build(folder)
        (cc,) = [c for c, _ in self.fake.calls if Path(c[0]).name == "cc"]
        out = folder / "target/debug"
        self.assertEqual(cc, [str(self.bin / "cc"), "-shared", "-o", str(out / ".adder.image"),
                              str(out / ".adder.imports.o"), "-Wl,-z,nodelete", "-Wl,-z,defs",
                              "-Wl,--version-script=.adder.exports.map", "-lc"])
        self.assertEqual(self.fake.script,
                         '{\n  global:\n    "add";\n    "sum_of_squares";\n  local: *;\n};\n')
        (link,) = self.fake.commands("link")
        self.assertEqual(link[link.index("--image") + 1], str(out / ".adder.image"))
        self.assertEqual(self.files(folder), ["libadder.so"])

    def test_a_static_library_needs_no_c_compiler(self):
        os.environ["PATH"] = str(self.tmp / "empty")
        folder = self.library(["staticlib"])
        code, _, err = self.build(folder)
        self.assertEqual(code, 0, err)
        self.assertEqual(self.fake.tools()[-2:], ["imports", "archive"])
        self.assertEqual(self.files(folder), ["libadder.a"])

    def test_a_library_with_no_crate_type_or_with_lib_alone_is_built_as_before(self):
        for types in (None, ["lib"]):
            with self.subTest(types):
                folder = self.library(types)
                if types is None:
                    manifest = json.loads((folder / "Rattle.json").read_text(encoding="utf-8"))
                    del manifest["crates"]["adder"]["crate-type"]
                    write(folder / "Rattle.json", json.dumps(manifest))
                    self.assertEqual(self.build(folder)[0], 0)
                    self.assertEqual(self.fake.tools(), ["interface", "bodies", "object"])
                code, _, err = self.build(folder)
                self.assertEqual(code, 0, err)
                self.assertEqual(self.files(folder), [])

    def test_release_goes_to_its_own_folder(self):
        folder = self.library()
        code, _, err = self.build(folder, "--release")
        self.assertEqual(code, 0, err)
        self.assertIn("-O3", self.fake.commands("object")[0])
        self.assertEqual(self.files(folder, "release"), ["libadder.a", "libadder.so"])

    def test_the_second_build_runs_nothing_and_a_lost_file_is_made_again(self):
        folder = self.library()
        self.build(folder)
        self.fake.calls.clear()
        self.assertEqual(self.build(folder)[0], 0)
        self.assertEqual(self.fake.calls, [])
        (folder / "target/debug/libadder.a").unlink()
        self.assertEqual(self.build(folder)[0], 0)
        self.assertEqual(self.fake.tools(), ["imports", "cc", "link", "archive"])

    def test_a_crate_type_that_changes_is_a_new_build(self):
        folder = self.library(["staticlib"])
        self.build(folder)
        self.library(["cdylib", "staticlib"])
        self.assertEqual(self.build(folder)[0], 0)
        self.assertEqual(self.files(folder), ["libadder.a", "libadder.so"])

    def test_check_makes_no_library_for_c(self):
        folder = self.library()
        code, _, err = self.run_in(folder, "check", "--compiler", str(self.compiler))
        self.assertEqual(code, 0, err)
        self.assertEqual(self.fake.tools(), ["interface", "bodies"])

    def test_the_crates_below_it_are_in_the_library(self):
        folder = self.library(adder_sum={"path": "sum", "deps": ["std"]})
        write(folder / "sum/src/lib.rt", "pub fn f() {}\n")
        manifest = json.loads((folder / "Rattle.json").read_text(encoding="utf-8"))
        manifest["crates"]["adder"]["deps"].append("adder_sum")
        write(folder / "Rattle.json", json.dumps(manifest))
        code, _, err = self.build(folder)
        self.assertEqual(code, 0, err)
        (archive,) = self.fake.commands("archive")
        self.assertEqual([Path(o).name for o in archive[archive.index("--output") + 2:]][:2],
                         ["adder.rto", "adder_sum.rto"])

    def test_a_test_program_sees_the_crate_only_if_it_is_also_a_lib(self):
        for types, seen in ((["staticlib"], False), (["lib", "staticlib"], True)):
            with self.subTest(types):
                folder = self.library(types)
                write(folder / "examples/show.rt", "fn main() {}\n")
                project = cargo_rattle.projects.load_project(mock.Mock(manifest_path=str(folder / "Rattle.json")))
                self.assertEqual("adder" in project.crates["example_show"].deps, seen)
                self.assertEqual([c[0] for c in cargo_rattle.package_programs.doc_crates(folder)], ["adder"] if seen else [])


class Refusals(CBase):
    def refused(self, folder, *words, code=101, tools=None):
        got, _, err = self.build(folder)
        self.assertEqual(got, code, err)
        for text in words:
            self.assertIn(text, err)
        if tools is not None:
            self.assertEqual(self.fake.tools(), tools)
        out = folder / "target/debug"
        self.assertEqual(self.files(folder) if out.is_dir() else [], [])
        return err

    def test_a_crate_with_main(self):
        folder = self.library()
        (folder / "src/lib.rt").rename(folder / "src/main.rt")
        self.refused(folder, "the crate `adder`", "a library for C has no `main`", code=1, tools=[])

    def test_what_is_not_a_list_of_the_known_kinds(self):
        for types in ("cdylib", [], ["dylib"], ["cdylib", 3], None):
            with self.subTest(types):
                self.refused(self.library(types), "`crate-type` of the crate `adder`",
                             '"lib", "cdylib", "staticlib"', json.dumps(types), code=1, tools=[])

    def test_a_crate_that_exports_nothing(self):
        for exports in ([], ["main"]):  # the compiler takes a crate with no export for a program
            with self.subTest(exports):
                self.fake.exports = exports
                self.fake.calls.clear()
                self.refused(self.library(), "it exports nothing that C could call",
                             '#[unsafe(no_mangle)] pub extern "C" fn')
                self.assertEqual(self.fake.tools()[-1], "imports")

    def test_a_shared_library_without_a_c_compiler(self):
        os.environ["PATH"] = str(self.tmp / "empty")
        self.refused(self.library(), "needs a C compiler", 'ask for "staticlib" alone', tools=[])

    def test_a_crate_that_needs_one_that_is_only_for_c(self):
        folder = self.library(adder_user={"path": "user", "deps": ["std", "adder"]})
        write(folder / "user/src/lib.rt", "pub fn f() {}\n")
        self.refused(folder, "the crate `adder_user` needs `adder`, whose `crate-type` is only for C",
                     code=1, tools=[])

    def test_a_c_function_that_libc_lacks(self):
        self.fake.cc_status, self.fake.cc_err = 1, "undefined reference to `sqlite3_open'\n"
        self.refused(self.library(), "undefined reference to `sqlite3_open'", "only libc is linked here",
                     "could not compile `adder`")
        self.assertNotIn("archive", self.fake.tools())

    def test_a_step_that_fails_leaves_the_files_of_the_last_build(self):
        folder = self.library()
        self.build(folder)
        write(folder / "src/lib.rt", LIBRARY + "// changed\n")
        for name in ("libadder.a", "libadder.so"):
            write(folder / "target/debug" / name, "old")
        self.fake.fail_on = "archive"
        self.assertEqual(self.build(folder)[0], 101)
        self.assertEqual(self.files(folder), ["libadder.a", "libadder.so"])
        for name in ("libadder.a", "libadder.so"):
            self.assertEqual((folder / "target/debug" / name).read_text(), "old")

    def test_a_name_that_a_version_script_cannot_hold(self):
        self.fake.exports = ['a"; *; "b']
        self.refused(self.library(), "a name for C has no quote, backslash or space", code=1)

    def test_an_object_that_cannot_be_read(self):
        whole = elf_object(["add"])
        for data in (b"", b"MZ", whole[:80], whole[:-1]):
            with self.subTest(len(data)), self.assertRaises(SystemExit):
                cargo_rattle.elf_symbols.exported_names(data)
        self.assertEqual(cargo_rattle.elf_symbols.exported_names(whole), ["add"])

    def test_a_package_with_it_is_not_published(self):
        manifest = {"crates": {"adder": {"path": ".", "crate-type": ["cdylib"]}}}
        with self.assertRaises(cargo_rattle.index_records.Refusal) as caught:
            cargo_rattle.publish.refuse_other_packages(manifest, ["std"])
        self.assertIn("crates.bzl refuses", str(caught.exception))


class Windows(CBase):
    windows = True

    def test_another_target_is_refused_before_anything_runs(self):
        os.environ["PATH"] = str(self.bin)
        code, _, err = self.build(self.library())
        self.assertEqual(code, 101, err)
        self.assertIn("only for x86-64 Linux yet, not for x86_64-windows", err)
        self.assertEqual(self.fake.tools(), [])


REAL = os.environ.get("RATTLE_COMPILER")
MAIN = """#include <stdint.h>
#include <stdio.h>

int32_t add(int32_t a, int32_t b);
uint64_t sum_of_squares(uint64_t count);

int main(void) {
    printf("%d %d\\n", (int)add(2, 40), (int)sum_of_squares(10));
    return 0;
}
"""


@unittest.skipUnless(REAL and os.name != "nt" and shutil.which("cc") and shutil.which("nm"),
                     "needs $RATTLE_COMPILER (a Linux package), cc and nm")
class RealCompiler(unittest.TestCase):
    """A C program calls a library that the real compiler made, linked in each of the ways."""

    def run_it(self, *command, folder):
        done = subprocess.run([str(c) for c in command], cwd=folder, capture_output=True, text=True,
                              encoding="utf-8")
        self.assertEqual(done.returncode, 0, "%s\n%s%s" % (command, done.stdout, done.stderr))
        return done.stdout

    def test_a_c_program_calls_the_shared_and_the_static_library(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp).resolve()
            write(folder / "src/lib.rt", LIBRARY)
            main = write(folder / "main.c", MAIN)
            write(folder / "Rattle.json", json.dumps({"name": "adder", "version": "0.1.0", "crates": {
                "adder": {"path": ".", "deps": ["std"], "crate-type": ["cdylib", "staticlib"]}}}))
            for level in ("debug", "release"):
                with self.subTest(level):
                    self.run_it(sys.executable, SCRIPT, "build", *["--release"] * (level == "release"),
                                folder=folder)
                    out = folder / "target" / level
                    listed = self.run_it("nm", "-D", "--defined-only", out / "libadder.so", folder=folder)
                    self.assertEqual([line.split()[-1] for line in listed.splitlines()],
                                     ["add", "sum_of_squares"])
                    for name, words in (("shared", [out / "libadder.so"]), ("static", [out / "libadder.a"]),
                                        ("alone", [out / "libadder.a", "-static"])):
                        self.run_it("cc", main, *words, "-o", folder / name, folder=folder)
                        self.assertEqual(self.run_it(folder / name, folder=folder), "42 385\n", name)


if __name__ == "__main__":
    unittest.main()
