# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""source_build.py takes a compiler only from a passed run of this repository for exactly that commit."""
import re
import unittest
from pathlib import Path

import source_build as S

REPO, COMMIT = "o/r", "1" * 40
WORKFLOWS = Path(__file__).resolve().parents[1] / "workflows"


def run(number, **changes):
    return {"id": number, "event": "workflow_dispatch", "conclusion": "success", "head_sha": COMMIT,
            "head_repository": {"full_name": REPO}} | changes


class Find(unittest.TestCase):
    def find(self, runs, files):
        def api(path):
            if "/workflows/" in path:
                self.assertIn(f"/bootstrap.yml/runs?head_sha={COMMIT}&status=success", path)
                return {"workflow_runs": runs}
            number = int(re.search(r"/runs/(\d+)/artifacts\?name=rattle-" + COMMIT, path)[1])
            return {"artifacts": files.get(number, [])}
        return S.source_build(REPO, COMMIT, api)

    def test_the_newest_run_that_still_has_its_compiler(self):
        there, gone = [{"expired": False}], [{"expired": True}]
        self.assertEqual(self.find([run(4), run(3), run(2), run(1)], {3: gone, 2: there, 1: there}), 2)
        self.assertIsNone(self.find([run(4), run(3)], {3: gone}))
        self.assertIsNone(self.find([], {}))

    def test_a_run_that_does_not_count_is_passed_over(self):
        for change in ({"conclusion": "failure"}, {"conclusion": None}, {"head_sha": "2" * 40}, {"event": "pull_request"},
                       {"head_repository": {"full_name": "fork/r"}}, {"head_repository": None}):
            self.assertIsNone(self.find([run(1, **change)], {1: [{"expired": False}]}), change)

    def test_a_short_id_is_refused(self):
        with self.assertRaisesRegex(ValueError, "not the full id"):
            S.source_build(REPO, "1234567", None)


class Workflow(unittest.TestCase):
    def test_bootstrap_keeps_its_compiler_under_the_name_that_is_looked_for(self):
        text = (WORKFLOWS / "bootstrap.yml").read_text()
        self.assertIn("          name: rattle-${{ github.sha }}${{ matrix.suffix }}\n", text)
        self.assertIn('            suffix: ""\n', text)

    def test_the_cache_and_the_build_are_only_for_a_commit_without_one(self):
        text = (WORKFLOWS / "last-compiler.yml").read_text()
        self.assertRegex(text, r"run-id: \$\{\{ steps\.source\.outputs\.run \}\}\n")
        self.assertRegex(text, r"name: Restore the last compiler\n        id: compiler\n        if: steps\.source\.outputs\.run == ''\n")
        self.assertRegex(text, r"name: Stages 0 to 5\n        if: steps\.found\.outputs\.from == ''\n")


if __name__ == "__main__":
    unittest.main()
