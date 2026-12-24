# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Tests of compare.py with no Rattle compiler: a script that calls rustc stands for it, with mistakes planted.

    python3 -B -m unittest discover -s rattle/tests/random
"""

import contextlib
import io
import json
import os
import resource
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import compare

# Three cases. Case 2 has a part that it calls, and case 3 a line that no compiler takes.
PROGRAM = """\
mod case1 { use support::*; pub fn run() {
show(&(1u32 + 2));
show(&loud(7));
} }
pub mod part2 { use support::*;
pub fn least(x: u32, y: u32) -> u32 { if x < y { x } else { y } }
}
mod case2 { use support::*; use crate::part2::*; pub fn run() {
show(&least(4, 5));
} }
mod case3 { use support::*; pub fn run() {
show(&unknown);
show(&"kept");
} }
"""

# Stands for the compiler. Each plan has a text to look for in the sources, and what to do then: "refuse" the line
# with it, "break" without naming a line, "hang", or write "instead" of it. A plan with "flag" needs that option.
COMPILER = '''#!%s
import json, os, re, subprocess, sys, time
words = sys.argv[1:]
output = words[words.index("--output") + 1]
folder, externs = os.path.dirname(output), []
for word in words:
    name, _, rest = word.partition("=")
    file = rest.split(",")[0]
    if not file.endswith(".rs"):
        continue
    text = open(file).read()
    for plan in json.loads(os.environ["PLANS"]):
        if plan["text"] not in text or plan.get("flag", words[0]) not in words:
            continue
        if plan["do"] == "break":
            sys.exit(101)
        if plan["do"] == "hang":
            time.sleep(60)
        if plan["do"] == "refuse":
            line = text[:text.index(plan["text"])].count("\\n") + 1
            sys.stderr.write("error%%s: not this\\n  --> %%s:%%d:1\\n" %% (plan.get("code", ""), file, line))
            sys.exit(1)
        text = text.replace(plan["text"], plan["instead"])
    file = os.path.join(folder, name + "_twin.rs")
    open(file, "w").write(text)
    kind = ["bin", "-o", output] if name == "cases" else ["rlib", "--out-dir", folder]
    done = subprocess.run(["rustc", "--edition", "2024", "--cap-lints", "allow", "-C", "panic=abort", "-C",
                           "overflow-checks=on", "--crate-name", name, "--crate-type", *kind, *externs, "-L", folder,
                           file], capture_output=True, text=True)
    if done.returncode:
        line = re.search(r"^ *--> .*?:(\\d+):\\d+$", done.stderr, re.M)
        sys.stderr.write("error: no\\n  --> %%s:%%s:1\\n" %% (rest.split(",")[0], line[1]))
        sys.exit(1)
    externs += ["--extern", "%%s=%%s/lib%%s.rlib" %% (name, folder, name)]
'''


@unittest.skipIf(sys.platform == "win32", "the stand-in programs are scripts")
@unittest.skipUnless(shutil.which("rustc"), "needs rustc")
class CompareTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.script("rattle", COMPILER % sys.executable)

    def script(self, name, text):
        (self.dir / name).write_text(text)
        (self.dir / name).chmod(0o755)

    def compare(self, *plans, program=PROGRAM, argv=("--topic", "numbers")):
        """The status and the output of a run whose generator prints the program."""
        (self.dir / "program").write_text(program)
        self.script("generator", "#!/bin/sh\ncat '%s'\n" % (self.dir / "program"))
        if "--program" not in argv:
            argv = ["--generator", str(self.dir / "generator"), *argv]
        out = io.StringIO()
        with mock.patch.dict(os.environ, PLANS=json.dumps(plans)), contextlib.redirect_stdout(out):
            return compare.main([str(self.dir), *argv]), out.getvalue()

    def test_a_right_compiler_agrees(self):
        status, out = self.compare()
        self.assertEqual(status, 0, out)
        self.assertIn("numbers, seed 1: 13 of 14 lines and 3 cases left, 3 compared, 0 differ", out)

    def test_a_wrong_translation_is_found_and_its_case_kept(self):
        kept = self.dir / "kept"
        status, out = self.compare({"text": "x < y", "do": "write", "instead": "x > y"},
                                   argv=("--topic", "numbers", "--seed", "8", "--keep", str(kept)))
        self.assertEqual(status, 1, out)
        self.assertIn("numbers, seed 8:", out)
        self.assertIn("case 2, rattle: line 1 of the output is '4: u32' with rustc and '5: u32'", out)
        self.assertNotIn("case 1", out)
        self.assertEqual([it.name for it in kept.iterdir()], ["numbers-8-2.rs"])
        self.assertIn("least(4, 5)", (kept / "numbers-8-2.rs").read_text())

    def test_a_mistake_of_the_optimizer_alone_is_found(self):
        status, out = self.compare({"text": "1u32 + 2", "do": "write", "instead": "1u32 + 3", "flag": "-O3"})
        self.assertEqual(status, 1, out)
        self.assertIn("1 differ", out)
        self.assertIn("case 1, rattle -O3:", out)

    def test_a_line_that_only_rattle_refuses_goes(self):
        status, out = self.compare({"text": "show(&loud(7))", "do": "refuse"})
        self.assertEqual(status, 0, out)
        self.assertIn("12 of 14 lines and 3 cases left, 3 compared", out)

    def test_an_error_with_a_code_names_its_line_too(self):
        status, out = self.compare({"text": "show(&loud(7))", "do": "refuse", "code": "[moved-value]"})
        self.assertEqual(status, 0, out)
        self.assertIn("12 of 14 lines and 3 cases left, 3 compared, 0 differ", out)

    def test_a_build_that_does_not_end_is_a_finding_at_its_case(self):
        with mock.patch.object(compare, "SECONDS_BUILDING", 15):
            status, out = self.compare({"text": "least(4, 5)", "do": "hang"})
        self.assertEqual(status, 1, out)
        self.assertIn("2 cases left, 2 compared, 1 differ", out)
        self.assertIn("case 2, rattle: it breaks: rattle: it still builds after 15 seconds", out)

    def test_a_case_that_rustc_never_finishes_goes(self):
        endless = "pub const fn least(x: u32, y: u32) -> u32 { loop {} } pub const E: u32 = least(1, 2);"
        program = PROGRAM.replace("pub fn least(x: u32, y: u32) -> u32 { if x < y { x } else { y } }", endless)
        with mock.patch.object(compare, "SECONDS_BUILDING", 15):
            status, out = self.compare(program=program)
        self.assertEqual(status, 0, out)
        self.assertIn("2 cases left, 2 compared, 0 differ", out)

    def test_findings_are_told_when_no_case_is_left(self):
        status, out = self.compare({"text": "case", "do": "break"})
        self.assertEqual(status, 1, out)
        self.assertIn("0 cases left, 0 compared, 3 differ", out)

    def test_another_end_is_told_before_the_output(self):
        status, out = self.compare({"text": "show(&(1u32 + 2));", "do": "write", "instead": "loop {}"})
        self.assertEqual(status, 1, out)
        self.assertIn("case 1, rattle: it ends as 'status 0' with rustc, and as 'runs on'", out)

    def test_a_case_that_fills_rustcs_stack_is_left_out(self):
        program = PROGRAM.replace("1u32 + 2", "deep(1)").replace(
            "mod case1 {", "mod case1 { fn deep(x: u32) -> u32 { if x == 0 { 0 } else { 1 + deep(x + x % 2) } }")
        status, out = self.compare(program=program)
        self.assertEqual(status, 0, out)
        self.assertIn("3 cases left, 2 compared, 0 differ", out)

    def test_a_compiler_that_breaks_is_a_finding_at_its_case(self):
        status, out = self.compare({"text": "least(4, 5)", "do": "break"})
        self.assertEqual(status, 1, out)
        self.assertIn("2 cases left, 2 compared, 1 differ", out)
        self.assertIn("case 2, rattle: it breaks: rattle: status 101", out)

    def test_panics_and_traps_agree(self):
        program = PROGRAM.replace("1u32 + 2", "{ loud(1); u32::MAX + sample::<u32>(1) }")
        trap = {"text": "{ loud(1); u32::MAX + sample::<u32>(1) }", "do": "write",
                "instead": "{ loud(1); unsafe { core::arch::asm!(TRAP) }; 0u32 }".replace(
                    "TRAP", '"ud2"' if os.uname().machine == "x86_64" else '"brk #1"')}
        status, out = self.compare(trap, program=program)
        self.assertEqual(status, 0, out)

    def test_a_panic_leaves_no_dump(self):
        before = resource.getrlimit(resource.RLIMIT_CORE)
        self.addCleanup(resource.setrlimit, resource.RLIMIT_CORE, before)
        self.compare()
        asked = "import resource; print(resource.getrlimit(resource.RLIMIT_CORE)[0])"
        self.assertEqual(compare.run([sys.executable, "-c", asked], 30).stdout, b"1\n")

    def test_a_topic_that_needs_an_image_runs_only_when_named(self):
        with mock.patch.object(compare, "TOPICS", ["foreign", "numbers"]):
            self.assertNotIn("foreign", self.compare(argv=())[1])
            self.assertIn("foreign, seed 1:", self.compare(argv=("--topic", "foreign"))[1])

    def test_one_program_as_it_is(self):
        file = self.dir / "one.rs"
        file.write_text(PROGRAM.replace("show(&unknown);\n", ""))
        wrong = {"text": "x < y", "do": "write", "instead": "x > y"}
        self.assertEqual(self.compare(argv=("--program", str(file)))[0], 0)
        self.assertEqual(self.compare(wrong, argv=("--program", str(file))),
                         (1, "error: rattle: line 1 of the output is '4: u32' with rustc and '5: u32'\n"))


class TextTests(unittest.TestCase):
    def test_blanking_takes_what_the_line_opens(self):
        text = compare.Text("mod case1 { pub fn run() {\nlet x = [\n1,\n];\nshow(&1);\n} }\n")
        text.blank(1)
        self.assertEqual(text.only(1), "mod case1 { pub fn run() {\nshow(&1);\n} }\n")
        text.blank(5)  # it closes the case
        self.assertEqual(text.cases(), [])

    def test_quoted_brackets_do_not_count(self):
        self.assertEqual(compare.opened("f(\"}\", '}', {  // }"), 2)

    def test_a_twin_is_for_rustc(self):
        with tempfile.TemporaryDirectory() as folder:
            source = compare.Rustc(Path(folder)).source("cases", "a\nlet x = 1; // twin: let x = 2;\n")
        self.assertEqual(source, "a\nlet x = 2;\n")

    def test_a_named_impl_is_one_for_its_twin_type(self):
        with tempfile.TemporaryDirectory() as folder:
            source = compare.Rustc(Path(folder)).source("cases", "pub impl Sub for P as A { }\n"
                                                        "pub impl<T: Base> Base for T as R { }\n")
        self.assertEqual(source, "impl Sub for A { }\nimpl<T: Base> Base for R<T> { }\n")


if __name__ == "__main__":
    unittest.main()
