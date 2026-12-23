"""automerge_bot.py boxes: who is sent back to run the checks, and whose runs start again."""
import unittest
from unittest import mock

import automerge_bot as B


class Boxes(unittest.TestCase):
    """boxes(): a PR without the tools/check.py line is sent back; one that has it now gets its runs."""

    def go(self, body, step="failure", minutes=5, files=(), started_by=(), **run):
        sha = "0123456789ab" + "c" * 28
        pr = {"number": 7, "head": {"sha": sha}, "body": body, "created_at": "2026-12-24T00:00:00Z",
              "user": {"type": "User", "login": "someone"}, "commits": [sha], "files": list(files),
              "started_by": list(started_by)}
        run = {"id": 1, "name": "platforms", "head_sha": sha, "run_attempt": 1, "run_started_at": "2026-12-24T00:00:00Z",
               "updated_at": f"2026-12-24T{minutes // 60:02}:{minutes % 60:02}:00Z", **run}
        posts, said = [], []

        def gh(path, *args, data=None):
            if "-X" in args:
                return posts.append(path)
            return {"jobs": [{"steps": [{"name": B.BOX_STEP, "conclusion": step}]}, {"steps": None}]}
        with mock.patch.object(B, "gh", gh), mock.patch.object(B, "acting", lambda: True), \
                mock.patch.object(B, "open_prs", lambda: [pr]), mock.patch.object(B, "log"), \
                mock.patch.object(B, "gh_pages", lambda path: [run]), \
                mock.patch.object(B.pr_box, "read", lambda repo, number: pr), \
                mock.patch.object(B, "say", lambda number, text, mark: said.append(text)):
            B.boxes()
        return posts, said

    def test_a_pr_nobody_ran_the_checks_on_is_sent_back_and_starts_nothing(self):
        posts, said = self.go("no line")
        self.assertEqual(posts, [])
        self.assertIn("python3 tools/check.py", said[0])

    def test_the_held_run_starts_once_the_line_is_there(self):
        posts, said = self.go(B.pr_box.receipt("0123456789ab") + "\n- [x] No LLM was used.")
        self.assertEqual([p.rsplit("/", 1)[1] for p in posts], ["rerun-failed-jobs"])
        self.assertEqual(said, [])

    def test_protected_files_wait_until_a_core_maintainer_starts_them(self):
        line, files = B.pr_box.receipt("0123456789ab") + "\n- [x] No LLM was used.", ["tools/x.sh"]
        posts, said = self.go(line, files=files)
        self.assertEqual(posts, [])
        self.assertIn("/ci", said[0])
        posts, said = self.go(line, files=files, started_by=["DavidNiessen"])
        self.assertEqual((len(posts), said), (1, []))

    def test_a_run_that_failed_for_another_reason_is_left_alone(self):
        for change in ({"step": "success"}, {"minutes": 200}, {"run_attempt": 9}, {"name": "trusted-base"}, {"name": "antt"}):
            self.assertEqual(self.go(B.pr_box.receipt("0123456789ab") + "\n- [x] No LLM was used.", **change), ([], []), change)


if __name__ == "__main__":
    unittest.main()
