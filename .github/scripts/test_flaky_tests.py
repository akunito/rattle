"""flaky_tests.py refuses tight clocks and folders shared by the tests of one process."""
import unittest

import flaky_tests


class TightClocks(unittest.TestCase):
    def test_a_tight_elapsed_bound_is_refused(self):
        for text in ('assert!(start.elapsed() < Duration::from_millis(250), "slow");\n',
                     'assert!(\n    start.elapsed() <= std::time::Duration::from_secs(2),\n    "slow"\n);\n',
                     'let took = start.elapsed();\nassert!(took >= wait && took < Duration::from_millis(1_500));\n'):
            self.assertEqual(len(flaky_tests.problems("a.rs", text)), 1, text)

    def test_a_wide_bound_a_lower_bound_and_a_loop_pass(self):
        text = ('assert!(start.elapsed() < Duration::from_secs(5));\n'
                'assert!(start.elapsed() >= Duration::from_millis(200));\n'
                'while start.elapsed() < Duration::from_millis(100) {}\n'
                'assert!(limit < Duration::from_secs(1), "a setting, not a clock");\n')
        self.assertEqual(flaky_tests.problems("a.rs", text), [])


class SharedFolders(unittest.TestCase):
    PATH = '    let dir = std::env::temp_dir().join(format!("%s", std::process::id()%s));\n}\n'

    def test_a_helper_with_only_the_process_id_is_refused(self):
        text = '#[cfg(panic = "unwind")]\nfn compile(body: &str) {\n' + self.PATH % ("ui-{}", "")
        self.assertEqual([p.split(":")[1] for p in flaky_tests.problems("a.rs", text)], ["3"])

    def test_a_counter_a_name_or_a_single_test_passes(self):
        for text in ("fn compile() {\n" + self.PATH % ("ui-{}-{}", ", next()"),
                     "fn compile(name: &str) {\n" + self.PATH % ("ui-{}-{name}", ""),
                     "#[test]\n// (needs rustc)\n#[cfg(unix)]\nfn one() {\n" + self.PATH % ("ui-one-{}", "")):
            self.assertEqual(flaky_tests.problems("a.rs", text), [], text)

    @unittest.skipUnless((flaky_tests.ROOT / ".git").exists(), "ci_controls.py runs a copy that git does not know")
    def test_the_tree_has_none(self):
        self.assertEqual(flaky_tests.main([]), 0)


if __name__ == "__main__":
    unittest.main()
