"""antt/devloop.sh: a step that fails ends itself alone, and the end of the run names each one that did."""
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "antt/devloop.sh"
STEPS = """
passes() { echo first; true; echo last; }
fails_midway() { echo first; false; echo last; }
fails_at_the_end() { echo first; return 7; }
"""


def new_enough_bash():
    bash = shutil.which("bash")
    said = subprocess.run([bash, "--version"], capture_output=True, text=True).stdout if bash else ""
    version = re.search(r"version (\d+)\.", said)
    return bool(version) and int(version[1]) >= 4


def function(name):
    """The text of one of devloop.sh's functions, as it stands there."""
    found = re.search(rf"^{name}\(\) \{{\n.*?^\}}\n", SCRIPT.read_text(encoding="utf-8"), re.M | re.S)
    assert found, f"devloop.sh has no function {name}"
    return found[0]


@unittest.skipUnless(new_enough_bash(), "devloop.sh needs bash 4")
class LandingLanes(unittest.TestCase):
    @staticmethod
    def both_ways(run):
        """What the script says when its lanes run one at a time, and all at once."""
        said = []
        for serial in (True, False):
            with tempfile.TemporaryDirectory() as folder:
                script = "\n".join([
                    "set -euo pipefail", "declare -A LANE_PID=()", "declare -A LANE_STATUS=()", "RED=()", "CRATE=",
                    *map(function, ("lane", "join", "step", "verdict")), STEPS, run])
                env = dict(os.environ, ISOLATED=folder, DEVLOOP_SERIAL="1" if serial else "")
                said.append(subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True, timeout=60))
        return said

    def test_steps_that_pass_end_green(self):
        for done in self.both_ways("lane one passes\necho started\njoin one\nstep passes\nverdict green"):
            self.assertEqual((done.returncode, done.stdout), (0, "started\nfirst\nlast\nfirst\nlast\ngreen\n"), done.stderr)

    def test_a_step_that_fails_midway_ends_there(self):
        for done in self.both_ways("step fails_midway"):
            self.assertIn("the step above failed (fails_midway, status 1)", done.stdout)
            self.assertNotIn("last", done.stdout)

    def test_the_run_goes_on_after_a_red_step_and_names_each_at_the_end(self):
        for done in self.both_ways("lane one fails_midway\nstep fails_at_the_end\nstep passes\njoin one\necho went on\nverdict green"):
            self.assertEqual(done.returncode, 1, done.stdout)
            self.assertIn("(fails_at_the_end, status 7)", done.stdout)
            self.assertIn("went on\n", done.stdout)
            self.assertTrue(done.stdout.endswith(": fails_at_the_end one\n"), done.stdout)
            self.assertNotIn("green", done.stdout)


class Steps(unittest.TestCase):
    def setUp(self):
        # The part that checks: below the start of the workspace, up to the verdict.
        self.text = SCRIPT.read_text(encoding="utf-8").split("\nown_workspace\n")[1]

    def test_nothing_is_checked_outside_a_step(self):
        outside = re.sub(r"^\w+\(\) \{\n.*?^\}\n", "", self.text, flags=re.M | re.S)
        self.assertEqual(re.findall(r"^\s*(?:cargo|python3|bash|grep|tools/|exit|return)\b.*", outside, re.M), [])
        self.assertTrue(outside.endswith('\nverdict "$GREEN"\n'))

    def test_every_step_is_started_and_every_lane_is_waited_for(self):
        audits = " ".join(re.findall(r"AUDITS\+?=\((.*)\)", self.text)).split()
        steps = re.findall(r"^(?:\[\[.*\]\] \|\| )?step (\w+)$", self.text, re.M)
        lanes = dict(re.findall(r"^lane ([\w-]+) (\w+)$", self.text, re.M))
        self.assertEqual(sorted(re.findall(r"^(\w+)\(\) \{$", self.text, re.M)), sorted([*steps, *lanes.values(), *audits]))
        self.assertEqual(sorted(re.findall(r"^join ([\w-]+)$", self.text, re.M)), sorted(lanes))
        for word in ("lane", "join"):
            self.assertRegex(self.text, rf'for l in "\$\{{AUDITS\[@\]\}}"; do {word} "\$l"')

    def test_tests_that_were_not_built_are_no_pass(self):
        """A list of programs from an earlier run must not stand in for one that this run could not make."""
        self.assertRegex(function("the_test_programs"), r'\n  rm -f "\$ISOLATED/test-programs\.json"\n  python3 tools/par-tests/par_tests\.py build ')
        self.assertRegex(function("the_tests"), r"if \[\[ ! -e .*\n    echo \"NOT RUN: .*\n    exit 1\n")


if __name__ == "__main__":
    unittest.main()
