"""automerge_bot.py boxes: who is sent back to run the checks, and whose runs start again."""
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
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


class MergedTree(unittest.TestCase):
    """broken_by_merge(): two changes that each pass alone and break a check of the tree together."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        scripts = self.root / ".github" / "scripts"
        scripts.mkdir(parents=True)
        shutil.copy2(Path(B.__file__).parent / "md_links.py", scripts)
        self.git("init", "-q", "-b", "main")
        self.commit("a.md", "the plan\n")

    def git(self, *args):
        env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t",
                   GIT_COMMITTER_EMAIL="t@t", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull)
        return subprocess.run(["git", *args], cwd=self.root, env=env, check=True, capture_output=True,
                              text=True).stdout.strip()

    def commit(self, path, text):
        (self.root / path).write_text(text)
        self.git("add", "-A")
        self.git("commit", "-qm", "c")
        return self.git("rev-parse", "HEAD")

    def broken(self, head):
        self.git("update-ref", "refs/remotes/origin/main", "main")
        with mock.patch.object(B, "ROOT", self.root), mock.patch.object(B, "log"), \
                mock.patch.object(B, "TREE_CHECKS", (("md_links.py",),)):
            return B.broken_by_merge(head)

    def test_two_changes_that_only_break_together_are_held(self):
        self.git("checkout", "-q", "-b", "topic")
        head = self.commit("b.md", "see [the plan](a.md)\n")
        self.git("checkout", "-q", "main")
        self.assertIsNone(self.broken(head))
        self.git("mv", "a.md", "plan.md")
        self.commit("c.md", "moved\n")
        self.assertEqual(self.broken(head), "md_links.py")
        self.assertNotIn("merged-tree", B.G.TRANSIENT)  # its author is told


class RefusedChecklist(unittest.TestCase):
    def go(self, refuse):
        """merge() with nothing to merge and a stale checklist, whose pull request GitHub may refuse."""
        def reconcile():
            if refuse:
                raise subprocess.CalledProcessError(1, "gh", stderr="HTTP 403")
        with mock.patch.multiple(B, git=mock.DEFAULT, log=mock.DEFAULT, base_context=lambda: {"policy": {}},
                                 main_red=lambda: False, merges_today=lambda: ({}, 0), open_prs=lambda: [],
                                 checklist_stale=lambda: (True, b""), reconcile=reconcile):
            return B.merge()

    def test_a_refused_checklist_fails_the_run_after_the_merging(self):
        self.assertEqual(self.go(refuse=True), 1)
        self.assertEqual(self.go(refuse=False), 0)


if __name__ == "__main__":
    unittest.main()
