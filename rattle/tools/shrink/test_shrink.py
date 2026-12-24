# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Tests of shrink.py, with a script that stands for the compiler.

    python3 -B -m unittest discover -s rattle/tools/shrink
"""

import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

import shrink

# Refuses unbalanced brackets, then a use of a name that no line declares, then fails at what is planted:
# a call of "wrong" with a 7 in a function that has a loop.
COMPILER = """
import re, sys
text = open(sys.argv[1]).read()
code = re.sub(r'"[^"]*"', "", text)
if any(code.count(a) != code.count(b) for a, b in ("()", "[]", "{}")):
    sys.exit("error: unbalanced")
for name in re.findall(r"use_of\\((\\w+)\\)", text):
    if "let " + name not in text:
        sys.exit("error: no name " + name)
for number, line in enumerate(text.split("\\n"), 1):
    if re.search(r"wrong\\(.*7.*\\)", line) and "loop" in text:
        print("the program has", len(text.split()), "words")
        sys.exit("error: internal error\\n --> %s:%d:1" % (sys.argv[1], number))
"""


def program(functions):
    """Several hundred lines, with the planted failure in the middle."""
    text = []
    for number in range(functions):
        text += ["fn f%d(x: u32) -> u32 {" % number, "    let y%d = [x, (%d)];" % (number, number),
                 "    use_of(y%d);" % number, "    loop {", "        break;", "    }", "    x", "}", ""]
        if number == functions // 2:
            text[-4:-4] = ["    if x > 2 {", '        wrong("a } in a string", x + 7, y%d);' % number, "    }"]
    return "\n".join(text)


class ShrinkTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        (self.dir / "compiler.py").write_text(COMPILER)
        self.file = self.dir / "program.rs"
        self.out = self.dir / "small.rs"

    def shrink(self, text, *options):
        self.file.write_text(text)
        said = io.StringIO()
        with contextlib.redirect_stderr(said):
            status = shrink.main([str(self.file), "--output", str(self.out), *options, "--", sys.executable, "-B",
                                  str(self.dir / "compiler.py")])
        self.assertEqual(self.file.read_text(), text)
        return status, said.getvalue()

    def test_hundreds_of_lines_become_a_few(self):
        text = program(40)
        self.assertGreater(len(text.splitlines()), 300)
        status, said = self.shrink(text)
        self.assertEqual(status, 0, said)
        small = self.out.read_text()
        self.assertLessEqual(len(small.splitlines()), 3, small)
        self.assertRegex(small, r"wrong\(\s*7\s*\)")
        self.assertIn("loop", small)

    def test_another_failure_is_not_accepted(self):
        # Without its declaration the use fails too, with another error, and the status is the same.
        self.file.write_text("")
        failure = shrink.Failure([sys.executable, str(self.dir / "compiler.py")], "program.rs", None)
        failure.expect("loop wrong(7)")
        self.assertTrue(failure.same("wrong(7)\nloop"))
        self.assertFalse(failure.same("loop wrong(7) use_of(a)"))
        self.assertFalse(failure.same("loop wrong(7"))
        self.assertFalse(failure.same("wrong(7)"))

    def test_the_text_of_says_decides(self):
        # The count of words changes from run to run, and --says asks for the part that stays.
        self.assertEqual(self.shrink(program(4), "--says", "the program has")[0], 0)
        self.assertIn("wrong", self.out.read_text())
        status, said = self.shrink(program(4), "--says", "something else")
        self.assertEqual(status, 2)
        self.assertIn("doesn't have the text", said)

    def test_a_program_that_does_not_fail(self):
        status, said = self.shrink("fn main() {}")
        self.assertEqual(status, 2)
        self.assertIn("doesn't fail", said)
        self.assertFalse(self.out.exists())

    def test_no_time_leaves_the_program(self):
        text = program(4)
        status, said = self.shrink(text, "--seconds", "0")
        self.assertEqual(status, 0)
        self.assertIn("the time is up", said)
        self.assertEqual(self.out.read_text(), text)

    def test_tokens_keep_the_text(self):
        for text in (program(3), "let c = '\\''; let s: &'a str = r#\"a \"}\" b\"#; // it's {\n x\n", ""):
            self.assertEqual("".join(shrink.tokens(text)), text)
        self.assertEqual(shrink.opened("f(\"}\", '}', {  // }"), 2)


if __name__ == "__main__":
    unittest.main()
