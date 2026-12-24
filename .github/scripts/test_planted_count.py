#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Tests for planted_count.py: the planted bugs that Rattle's build cannot
judge are counted beside the run before, and a rise is red.

Run: python3 -m unittest discover -s .github/scripts -p 'test_planted_count.py'
"""
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import planted_count as P  # noqa: E402

WORKFLOW = (Path(__file__).resolve().parents[1] / "workflows" / "stack-planted-rattle.yml").read_text(encoding="utf-8")


def part(number, parts, caught, not_caught=0, not_judged=()):
    return {"part": number, "parts": parts, "caught": caught, "not_caught": not_caught, "not_judged": list(not_judged)}


class Sum(unittest.TestCase):
    def test_the_parts_are_added_up(self):
        self.assertEqual(P.total([part(2, 2, 5, 1, ["b"]), part(1, 2, 7, 0, ["c", "a"])]),
                         {"caught": 12, "not_caught": 1, "not_judged": ["a", "b", "c"]})

    def test_a_run_with_a_missing_part_has_no_sum(self):
        self.assertIsNone(P.total([]))
        self.assertIsNone(P.total([part(1, 3, 5), part(3, 3, 5)]))
        self.assertIsNone(P.total([part(1, 2, 5), part(1, 2, 5)]))
        self.assertIsNone(P.total([part(1, 2, 5), part(2, 3, 5)]))

    def test_only_a_rise_of_those_not_judged_is_red(self):
        now = P.total([part(1, 1, 5, 0, ["a", "b"])])
        self.assertTrue(P.rose(now, {"caught": 6, "not_caught": 0, "not_judged": ["a"]}))
        # As many, though not the same ones: the list names both, and the number did not rise.
        self.assertFalse(P.rose(now, {"caught": 5, "not_caught": 0, "not_judged": ["a", "z"]}))
        self.assertFalse(P.rose(now, {"caught": 4, "not_caught": 0, "not_judged": ["a", "b", "c"]}))
        self.assertFalse(P.rose(now, None))


class Summary(unittest.TestCase):
    def test_both_runs_stand_side_by_side_with_the_names_that_came_and_went(self):
        said = P.summary({"caught": 5, "not_caught": 1, "not_judged": ["a", "b"]},
                         {"caught": 6, "not_caught": 0, "not_judged": ["z"]})
        self.assertIn("| | this run | the run before |\n|---|---|---|\n| caught | 5 | 6 |\n| not caught | 1 | 0 |\n| not judged | 2 | 1 |\n", said)
        self.assertIn("\nNot judged now, and not in that list in the run before (2):\n\n    a\n    b\n", said)
        self.assertIn("\nNo longer in the list of those not judged (1):\n\n    z\n", said)
        self.assertIn("so this run is red", said)

    def test_a_run_that_did_not_rise_says_nothing_of_red(self):
        same = {"caught": 5, "not_caught": 0, "not_judged": ["a"]}
        said = P.summary(same, same)
        self.assertNotIn("red", said)
        self.assertNotIn("Not judged now", said)
        self.assertNotIn("No longer", said)

    def test_the_first_run_says_that_it_has_nothing_to_compare_with(self):
        said = P.summary({"caught": 5, "not_caught": 0, "not_judged": ["a"]}, None)
        self.assertIn("| not judged | 1 |  |\n", said)
        self.assertIn("nothing to compare with", said)


class Command(unittest.TestCase):
    def run_it(self, parts, before=None):
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / "parts").mkdir()
            for found in parts:
                (tmp / "parts" / f"part-{found['part']}.json").write_text(json.dumps(found))
            if before is not None:
                (tmp / "before.json").write_text(json.dumps(before))
            said = io.StringIO()
            with contextlib.redirect_stdout(said):
                answer = P.main(["planted_count.py", str(tmp / "parts"), str(tmp / "sum.json"), str(tmp / "before.json")])
            written = json.loads((tmp / "sum.json").read_text()) if (tmp / "sum.json").is_file() else None
            return answer, said.getvalue(), written

    def test_the_sum_is_written_for_the_next_run(self):
        answer, said, written = self.run_it([part(1, 2, 3, 0, ["a"]), part(2, 2, 4)])
        self.assertEqual((answer, written), (0, {"caught": 7, "not_caught": 0, "not_judged": ["a"]}))
        self.assertIn("nothing to compare with", said)

    def test_a_rise_ends_with_1_and_still_leaves_its_sum(self):
        """The next night compares with the risen number, so one rise is red once."""
        answer, said, written = self.run_it([part(1, 1, 3, 0, ["a", "b"])], {"caught": 4, "not_caught": 0, "not_judged": ["a"]})
        self.assertEqual((answer, written["not_judged"]), (1, ["a", "b"]))
        answer, said, written = self.run_it([part(1, 1, 3, 0, ["a", "b"])], written)
        self.assertEqual(answer, 0)

    def test_a_missing_part_is_red_and_leaves_no_sum_to_compare_with(self):
        answer, said, written = self.run_it([part(1, 2, 3)], {"caught": 4, "not_caught": 0, "not_judged": []})
        self.assertEqual((answer, written), (1, None))
        self.assertIn("Not every part left its numbers", said)


class Workflow(unittest.TestCase):
    def job(self, name):
        return WORKFLOW[WORKFLOW.index(f"\n  {name}:\n"):].split("\n\n  ")[0]

    def test_each_part_leaves_its_numbers_also_when_a_bug_was_not_caught(self):
        job = self.job("controls")
        self.assertIn(' --count "$RUNNER_TEMP/part-${{ strategy.job-index }}.json"\n', job)
        upload = job[job.index("actions/upload-artifact@"):]
        self.assertIn("        if: ${{ !cancelled() }}\n", upload)
        self.assertIn("          name: planted-rattle-part-${{ strategy.job-index }}\n", upload)
        self.assertIn("          path: ${{ runner.temp }}/part-${{ strategy.job-index }}.json\n", upload)

    def test_the_count_runs_after_red_parts_and_its_answer_is_the_steps(self):
        job = self.job("count")
        self.assertIn("    needs: controls\n    if: ${{ !cancelled() && needs.controls.result != 'skipped' }}\n", job)
        self.assertIn("          pattern: planted-rattle-part-*\n          path: parts\n          merge-multiple: true\n", job)
        # Without pipefail, which GitHub sets only for a named bash, tee would hide the answer.
        self.assertRegex(job, r"\n        shell: bash( .*)?\n        run: python3 -B \.github/scripts/planted_count\.py parts "
                              r"planted-rattle-count\.json before/planted-rattle-count\.json \| tee -a \"\$GITHUB_STEP_SUMMARY\"\n")

    def test_the_run_before_is_one_of_main_and_this_run_leaves_its_sum_for_the_next(self):
        job = self.job("count")
        self.assertIn("gh run list --workflow stack-planted-rattle.yml --branch main --status completed ", job)
        self.assertIn('[ "$run" != "$GITHUB_RUN_ID" ] && gh run download "$run" --name planted-rattle-count --dir before', job)
        upload = job[job.rindex("actions/upload-artifact@"):]
        self.assertIn("        if: ${{ !cancelled() }}\n", upload)
        self.assertIn("          name: planted-rattle-count\n          path: planted-rattle-count.json\n", upload)


if __name__ == "__main__":
    unittest.main()
