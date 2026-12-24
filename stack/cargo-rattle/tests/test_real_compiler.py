# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""Tests of real_compiler.py that need no compiler: what it counts as a run, and its list of crates."""

import re
import unittest

import real_compiler


class WhatCounts(unittest.TestCase):
    def result(self, *outcomes):
        class Case(unittest.TestCase):
            def test_it(self):
                for outcome in outcomes:
                    with self.subTest(outcome):
                        if outcome == "skip":
                            self.skipTest("no compiler")
                        self.assertEqual(outcome, "pass")
        return unittest.defaultTestLoader.loadTestsFromTestCase(Case).run(unittest.TestResult())

    def test_only_a_run_with_no_skip_and_no_failure_passes(self):
        self.assertTrue(real_compiler.ran_all(self.result("pass")))
        self.assertFalse(real_compiler.ran_all(self.result("skip")))
        self.assertFalse(real_compiler.ran_all(self.result("fail")))
        self.assertFalse(real_compiler.ran_all(unittest.TestResult()))

    def test_every_module_of_the_list_has_such_a_test(self):
        for name in real_compiler.MODULES:
            self.assertGreater(real_compiler.load([name]).countTestCases(), 0, name)

    def test_a_module_without_one_is_refused(self):
        with self.assertRaises(SystemExit) as stopped:
            real_compiler.load(["test_tree"])
        self.assertIn("no test that needs the real compiler", str(stopped.exception))


class Crates(unittest.TestCase):
    def test_the_list_is_that_of_the_build_files_and_in_order(self):
        seen = []
        for crate, uses in real_compiler.USES.items():
            text = (real_compiler.LIBRARY / crate / "BUILD.bazel").read_text(encoding="utf-8")
            named = set(re.findall(r'"//library/([a-z]+)"', text)) - {crate}
            self.assertLessEqual(named, set(uses), crate)
            self.assertLessEqual(set(uses), set(seen), crate)
            seen.append(crate)


if __name__ == "__main__":
    unittest.main()
