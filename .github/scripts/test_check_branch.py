"""A finished branch is checked on a runner, by the same command, and a stall is told within two hours."""
import re
import unittest
from pathlib import Path

import ci_slots

ROOT = Path(__file__).resolve().parents[2]
FLOW = (ROOT / ".github/workflows/check-branch.yml").read_text(encoding="utf-8")
CODE = "\n".join(line for line in FLOW.splitlines() if not line.lstrip().startswith("#"))


class CheckBranch(unittest.TestCase):
    def test_a_branch_gets_the_whole_check_on_a_runner(self):
        self.assertEqual(set(ci_slots.events(FLOW)), {"workflow_dispatch"})
        self.assertRegex(CODE, r"python3 -u -B tools/check\.py 2>&1 \| tee")
        self.assertNotIn("--quick", CODE)
        # Without it the step passes whatever the check answered: tee is the last command.
        self.assertIn("set -o pipefail", CODE)

    def test_the_browser_tests_find_the_browser_target(self):
        # check.py builds stack/ with the default toolchain, and antt/ pins another one.
        steps = [s for s in CODE.split("\n      - ") if "rustup target add wasm32-unknown-unknown" in s]
        self.assertTrue([s for s in steps if "working-directory" not in s], steps)
        self.assertLess(CODE.rindex("rustup target add"), CODE.index("tools/check.py 2>&1"))

    def test_the_branch_gets_no_right_and_no_secret(self):
        self.assertEqual(re.findall(r"^permissions:\n((?:  .*\n)+)", CODE, re.M), ["  contents: read\n"])
        self.assertIn("persist-credentials: false", CODE)
        self.assertNotIn("secrets.", CODE)
        self.assertNotIn("github.token", CODE)

    def test_a_stall_is_told_within_two_hours(self):
        limits, _ = ci_slots.load_budget(ci_slots.BUDGET.read_text(encoding="utf-8"))
        self.assertLessEqual(limits["stall_hours"], 2)

    def test_the_rules_for_maintainers_say_where_to_check(self):
        self.assertIn("check-branch.yml", (ROOT / "AGENTS.md").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
