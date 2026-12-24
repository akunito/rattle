"""A finished branch is checked on a runner, by the same command, and a stall is told within two hours."""
import os
import re
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

import ci_slots
from test_check import C as check

ROOT = Path(__file__).resolve().parents[2]
FLOW = (ROOT / ".github/workflows/check-branch.yml").read_text(encoding="utf-8")
CODE = "\n".join(line for line in FLOW.splitlines() if not line.lstrip().startswith("#"))

MERGE = (ROOT / ".github/scripts/merge_branch.sh").read_text(encoding="utf-8")


def step(name):
    """The shell text of one step, as the runner gets it."""
    text = re.split(r"\n      - |\n\n  \S", CODE.split(f"      - name: {name}\n", 1)[1], maxsplit=1)[0]
    return textwrap.dedent(text.split("        run: |\n", 1)[1])


def job(name):
    return re.split(r"\n\n  \S", CODE.split(f"\n  {name}:\n", 1)[1], maxsplit=1)[0]


def bash(text, cwd, **env):
    """Run a step as the runner does; returns (exit code, all it printed)."""
    done = subprocess.run(["bash", "-e", "-c", text], cwd=cwd, env={**os.environ, **env}, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True)
    return done.returncode, done.stdout


class CheckBranch(unittest.TestCase):
    def test_a_branch_gets_the_whole_check_on_a_runner(self):
        self.assertEqual(set(ci_slots.events(FLOW)), {"workflow_dispatch"})
        self.assertRegex(CODE, r"python3 -u -B tools/check\.py \"\$\{options\[@\]\}\" 2>&1 \| tee")
        self.assertNotIn("--quick", CODE)
        # Without it the step passes whatever the check answered: tee is the last command.
        self.assertIn("set -o pipefail", CODE)

    def test_the_browser_tests_find_the_browser_target(self):
        # check.py builds stack/ with the default toolchain, and antt/ pins another one.
        steps = [s for s in CODE.split("\n      - ") if "rustup target add wasm32-unknown-unknown" in s]
        self.assertTrue([s for s in steps if "working-directory" not in s], steps)
        self.assertLess(CODE.rindex("rustup target add"), CODE.index("tools/check.py \"$"))

    def test_the_branch_gets_no_right_and_no_secret(self):
        self.assertEqual(re.findall(r"^permissions:\n((?:  .*\n)+)", CODE, re.M), ["  contents: read\n"])
        self.assertIn("persist-credentials: false", CODE)
        self.assertNotIn("secrets.", CODE)
        self.assertNotIn("github.token", CODE)

    def test_no_input_is_a_part_of_a_shell_text(self):
        texts = re.findall(r"^        run: (?:\|\n((?:          .*\n)+)|(.+))", CODE + "\n", re.M)
        self.assertGreater(len(texts), 8)
        for text in texts:
            self.assertNotIn("$" + "{{", "".join(text))

    def test_one_checked_branch_does_not_cancel_another(self):
        # Started on main for every branch, the ref alone would be the same for all of them.
        for line in ("run-name:", "  group:"):
            self.assertRegex(CODE, rf"(?m)^{line}.*inputs\.branch && .*inputs\.branch.* \|\| github\.ref")
        self.assertRegex(CODE, r"(?m)^run-name:.*inputs\.commit")

    def test_the_check_gets_the_options_that_were_asked_for(self):
        with tempfile.TemporaryDirectory() as at:
            (Path(at) / "tools").mkdir()
            (Path(at) / "tools/check.py").write_text("import sys\nprint(sys.argv[1:])\nsys.exit(len(sys.argv) == 4)\n")
            env = {"GITHUB_OUTPUT": "out"}
            for check, commit, wanted in (("whole", "", []), ("whole", "abc", ["--merge-of", "abc"]),
                                          ("before-ci", "abc", ["--before-ci", "--merge-of", "abc"])):
                self.assertEqual(bash(step("The check"), at, CHECK=check, COMMIT=commit, **env), (0, f"{['--bugs-apart', 'out', *wanted]}\n"))
            # The answer of the check is the answer of the step.
            self.assertEqual(bash(step("The check"), at, CHECK="before-ci", COMMIT="", **env)[0], 1)

    def test_a_stall_is_told_within_two_hours(self):
        limits, _ = ci_slots.load_budget(ci_slots.BUDGET.read_text(encoding="utf-8"))
        self.assertLessEqual(limits["stall_hours"], 2)

    def test_the_rules_for_maintainers_say_where_to_check(self):
        self.assertIn("check-branch.yml", (ROOT / "AGENTS.md").read_text(encoding="utf-8"))


class Parts(unittest.TestCase):
    """The whole list of planted stack bugs is shared by some machines, and all of them count."""

    def test_the_parts_are_all_run_and_all_counted(self):
        text = job("planted-bugs")
        numbers = [str(n) for n in range(1, check.PARTS + 1)]
        self.assertEqual(re.findall(r"^      part-(\d+): \$\{\{ steps\.bugs\.outputs\.part-(\d+) \}\}$", text, re.M), [(n, n) for n in numbers])
        self.assertIn("part: ${{ fromJSON(needs.check.outputs.parts) }}", text)
        self.assertIn("PARTS: ${{ strategy.job-total }}", text)
        self.assertIn("fail-fast: false", text)

    def test_no_more_than_four_machines(self):
        self.assertLessEqual(check.PARTS, 4)

    def test_a_part_names_its_tree_only_after_it_passed(self):
        with tempfile.TemporaryDirectory() as at:
            who = ["-c", "user.name=test", "-c", "user.email=test@localhost"]
            subprocess.run(["git", "init", "--quiet"], cwd=at, check=True)
            subprocess.run(["git", *who, "commit", "--quiet", "--allow-empty", "-m", "x"], cwd=at, check=True)
            tree = subprocess.run(["git", "rev-parse", "HEAD^{tree}"], cwd=at, check=True, capture_output=True, text=True).stdout
            (Path(at) / "stack").mkdir()
            for code, wanted in ((0, f"part-3={tree}"), (1, "")):
                (Path(at) / "stack/controls.py").write_text(f"import sys\nprint(sys.argv[1:])\nsys.exit({code})\n")
                (Path(at) / "out").write_text("")
                done = bash(step("Run this part"), at, PART="3", PARTS="4", GITHUB_OUTPUT="out")
                self.assertEqual((done, (Path(at) / "out").read_text()), ((code, "['--shard', '3/4']\n"), wanted))

    def test_every_machine_checks_the_same_merge(self):
        self.assertIn("main: ${{ steps.main.outputs.main }}", job("check"))
        self.assertIn("MAIN: ${{ needs.check.outputs.main }}", job("planted-bugs"))

    def test_a_part_that_did_not_pass_does_not_skip_the_result(self):
        # Without always() a cancelled part skips this job, and nothing then says that the check did not pass.
        self.assertRegex(job("result"), r"needs: \[check, planted-bugs\]\n    if: \$\{\{ always\(\) && needs\.check\.outputs\.parts != '' \}\}")
        with tempfile.TemporaryDirectory() as at:
            (Path(at) / "tools").mkdir()
            (Path(at) / "tools/check.py").write_text("import sys\nsys.exit(sys.argv[1:] == ['--sum-up'])\n")
            self.assertEqual(bash(step("Put the parts together"), at)[0], 1)


class Merge(unittest.TestCase):
    """The script that merges a branch into main, run in a repository made for the test."""

    def setUp(self):
        made = tempfile.TemporaryDirectory()
        self.addCleanup(made.cleanup)
        self.at = made.name
        self.git("init", "--quiet", "--initial-branch=start")
        self.commit("a", "one\n")
        self.commit("only-in-main", "x\n", "refs/remotes/origin/main")
        self.commit("only-in-branch", "y\n", "refs/remotes/origin/some/topic")
        self.commit("only-in-main", "z\n", "refs/remotes/origin/conflict")

    def git(self, *args):
        who = ["-c", "user.name=test", "-c", "user.email=test@localhost"]
        return subprocess.run(["git", *who, *args], cwd=self.at, check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, name, text, ref=None):
        """A commit on top of the first one; with ref, only that ref keeps it."""
        (Path(self.at) / name).write_text(text)
        self.git("add", name)
        self.git("commit", "--quiet", "-m", name)
        if ref:
            self.git("update-ref", ref, "HEAD")
            self.git("reset", "--quiet", "--hard", "HEAD~")

    def merge(self, branch, commit=None, main=""):
        commit = self.git("rev-parse", f"origin/{branch}") if commit is None else commit
        return bash(MERGE, self.at, BRANCH=branch, COMMIT=commit, MAIN=main)

    def test_the_branch_is_merged_into_main(self):
        self.assertEqual(self.merge("some/topic")[0], 0)
        self.assertEqual(self.git("rev-parse", "HEAD^1", "HEAD^2"), self.git("rev-parse", "origin/main", "origin/some/topic"))
        self.assertEqual(self.git("ls-files").split(), ["a", "only-in-branch", "only-in-main"])

    def test_a_later_job_takes_the_main_of_the_first(self):
        main = self.git("rev-parse", "origin/main")
        self.commit("later", "x\n", "refs/remotes/origin/main")
        self.assertEqual(self.merge("some/topic", main=main)[0], 0)
        self.assertEqual(self.git("rev-parse", "HEAD^1"), main)

    def test_a_conflict_is_red_and_says_so(self):
        code, said = self.merge("conflict")
        self.assertEqual(code, 1)
        self.assertIn("::error::The branch does not merge cleanly into main", said)

    def test_only_the_named_head_of_a_branch_is_checked(self):
        # The run is named after the commit that was asked for, so it may check no other one.
        for commit in ("", self.git("rev-parse", "start"), self.git("rev-parse", "--short", "origin/some/topic")):
            code, said = self.merge("some/topic", commit)
            self.assertEqual((code, "::error::The head of the branch is" in said), (1, True), commit)

    def test_a_branch_that_does_not_exist_is_refused(self):
        for branch in ("", "nothing", "some/topic~1", "$(touch made)"):
            code, said = self.merge(branch, self.git("rev-parse", "start"))
            self.assertEqual((code, "::error::This repository has no branch" in said), (1, True), branch)
        self.assertFalse((Path(self.at) / "made").exists())


if __name__ == "__main__":
    unittest.main()
