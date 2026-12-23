# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""split_controls.py: a branch's controls reach the files of the crates, each one once, or the tool stops."""
import contextlib
import importlib.util
import io
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

import split_controls as M

STACK = Path(__file__).resolve().parents[2] / "stack"
spec = importlib.util.spec_from_file_location("stack_controls", STACK / "controls.py")
RUNNER = importlib.util.module_from_spec(spec)
spec.loader.exec_module(RUNNER)

TOP = '''"""Doc."""
import sys

# What the live tests are.
# Two lines of it.
LIVE_SERVER = (
    "live",
)

# (columns)
CONTROLS = [
'''
END = ''']


def run():
    return 1


def main():
    return 0
'''
LOG = '    ("log", "log/src/lib.rs", "a", "b", "t"),\n'
LOG2 = '    # why this one\n    ("log", "log/src/lib.rs", "c", "d",\n     ("t", "u")),\n'
WS = '    ("ws", "http/src/lib.rs", "a", "b", "t"),\n'
TLS = '    ("tls", "tls/src/a.rs", "a", "b", ("t",) + LIVE_SERVER),\n'
NEW = '    ("log", "log/src/new.rs", "n", "m", "t"),\n'
BASE = [LOG, WS, LOG2, TLS]


def old(*rows, top=TOP, end=END):
    return top + "".join(rows) + end


def without_crate(row):
    return row.replace('"log", "log/', '"').replace('"ws", "http/', '"../http/').replace('"tls", "tls/', '"')


NEW_RUNNER = '"""Doc."""\nimport ast\nimport sys\n\nCONTROLS = load()\n\n\ndef run():\n    return 1\n\n\ndef main():\n    return 0\n'


class Split(unittest.TestCase):
    def test_every_row_goes_to_its_crate_and_reads_back_the_same(self):
        files = M.split(old(*BASE))
        self.assertEqual(sorted(files), ["log", "tls", "ws"])
        read = [row for crate in sorted(files) for row in RUNNER.controls_in(files[crate], crate)[1]]
        self.assertEqual(read, [("log", "log/src/lib.rs", "a", "b", "t"), ("log", "log/src/lib.rs", "c", "d", ("t", "u")),
                                ("tls", "tls/src/a.rs", "a", "b", ("t", "live")), ("ws", "http/src/lib.rs", "a", "b", "t")])
        self.assertIn("CONTROLS = [\n" + without_crate(LOG) + without_crate(LOG2) + "]\n", files["log"])

    def test_a_constant_and_its_words_go_with_the_rows_that_use_it(self):
        files = M.split(old(*BASE))
        self.assertIn('# What the live tests are.\n# Two lines of it.\nLIVE_SERVER = (\n    "live",\n)\n', files["tls"])
        self.assertNotIn("LIVE", files["log"] + files["ws"])

    def test_a_bug_planted_twice_is_refused(self):
        with self.assertRaisesRegex(M.NotSure, "twice"):
            M.split(old(LOG, LOG))


class Move(unittest.TestCase):
    def moved(self, branch, main=BASE, base=BASE, **kw):
        crates = M.split(old(*main))
        return M.moved(old(*base), old(*branch, **kw), NEW_RUNNER, crates)

    def body(self, out, crate="log"):
        text = out[f"stack/{crate}/controls.py"]
        return text[text.index("CONTROLS = ["):]

    def refused(self, why, *args, **kw):
        with self.assertRaisesRegex(M.NotSure, why):
            self.moved(*args, **kw)

    def test_a_branch_that_changed_no_row_changes_no_file(self):
        self.assertEqual(self.moved(BASE), {})
        self.assertEqual(self.moved(BASE, main=[LOG, NEW, WS, TLS]), {})

    def test_an_added_row_follows_the_row_it_followed(self):
        out = self.moved([LOG, NEW, WS, LOG2, TLS])
        self.assertEqual(list(out), ["stack/log/controls.py"])
        self.assertEqual(self.body(out), "CONTROLS = [\n" + "".join(map(without_crate, [LOG, NEW, LOG2])) + "]\n")

    def test_what_main_added_and_removed_since_stays_so(self):
        other = LOG.replace('"a"', '"x"')
        out = self.moved([LOG, WS, LOG2, NEW, TLS], main=[LOG, other, WS, TLS])
        self.assertEqual(self.body(out), "CONTROLS = [\n" + "".join(map(without_crate, [LOG, NEW, other])) + "]\n")

    def test_a_removed_row_goes_and_a_file_without_rows_goes_too(self):
        self.assertEqual(self.body(self.moved([WS, LOG2, TLS])), "CONTROLS = [\n" + without_crate(LOG2) + "]\n")
        self.assertEqual(self.moved([LOG, LOG2, TLS]), {"stack/ws/controls.py": None})

    def test_a_crate_that_main_has_no_file_for_gets_one(self):
        out = self.moved(BASE + ['    ("uuid", "uuid/src/lib.rs", "a", "b", "t"),\n'])
        self.assertEqual(RUNNER.controls_in(out["stack/uuid/controls.py"], "uuid")[1], [("uuid", "uuid/src/lib.rs", "a", "b", "t")])
        self.assertIn("SPDX-License-Identifier", out["stack/uuid/controls.py"])

    def test_a_row_that_only_the_branch_changed_is_the_branch_s(self):
        self.assertIn('("t", "u", "v")', self.body(self.moved([LOG, WS, LOG2.replace('"u"', '"u", "v"'), TLS])))

    def test_tests_that_both_sides_add_to_a_row_are_all_kept(self):
        out = self.moved([LOG, WS, LOG2.replace('"u"', '"u", "v"'), TLS], main=[LOG, WS, LOG2.replace('"u"', '"u", "w"'), TLS])
        self.assertEqual(RUNNER.controls_in(out["stack/log/controls.py"], "log")[1][1][4], ("t", "u", "w", "v"))
        self.assertIn("# why this one\n", self.body(out))

    def test_two_different_changes_to_one_row_are_refused(self):
        self.refused("both changed", [LOG, WS, LOG2.replace('"u"', '"v"'), TLS], main=[LOG, WS, LOG2.replace('"u"', '"u", "w"'), TLS])
        self.refused("main changed it", [LOG, WS, TLS], main=[LOG, WS, LOG2.replace('"u"', '"w"'), TLS])
        self.refused("main took it out", [LOG, WS, LOG2.replace('"u"', '"w"'), TLS], main=[LOG, WS, TLS])

    def test_a_row_that_both_sides_replaced_is_refused(self):
        self.refused("both replaced", [LOG.replace('"a"', '"x"'), WS, LOG2, TLS], main=[LOG.replace('"a"', '"y"'), WS, LOG2, TLS])

    def test_a_row_that_both_sides_added_comes_once_or_is_refused(self):
        self.assertEqual(self.moved(BASE + [NEW], main=BASE + [NEW]), {})
        self.refused("they differ", BASE + [NEW], main=BASE + [NEW.replace('"t"', '"u"')])
        self.refused("each plant their own", BASE + [NEW], main=BASE + [NEW.replace('"m"', '"k"')])

    def test_a_change_to_the_runner_comes_along_or_is_refused(self):
        out = self.moved(BASE, end=END.replace("return 0", "return 2"))
        self.assertEqual(out, {"stack/controls.py": NEW_RUNNER.replace("return 0", "return 2")})
        self.refused("same lines of the runner", BASE, top=TOP.replace("import sys", "import os"))

    def test_a_name_added_to_a_constant_reaches_the_file_that_holds_it(self):
        more = TOP.replace('    "live",\n', '    "live",\n    "mine",\n')
        out = self.moved(BASE, top=more)
        self.assertEqual(list(out), ["stack/tls/controls.py"])
        self.assertIn('LIVE_SERVER = (\n    "live",\n    "mine",\n)\n', out["stack/tls/controls.py"])
        crates = M.split(old(*BASE, top=TOP.replace('    "live",\n', '    "live",\n    "theirs",\n')))
        out = M.moved(old(*BASE), old(*BASE, top=more), NEW_RUNNER, crates)
        self.assertIn('LIVE_SERVER = (\n    "live",\n    "theirs",\n    "mine",\n)\n', out["stack/tls/controls.py"])
        self.refused("took a name out", BASE, top=TOP.replace('"live"', '"other"'))
        self.refused("took a constant", [LOG, WS, LOG2], top=TOP.replace("LIVE_SERVER", "LIVE"))

    def test_a_row_the_runner_would_refuse_is_refused_here(self):
        for row in ('    ("log", "log/a.rs", "a", "b"),\n', '    ("log", "log/a.rs", "a", "b", open("x")),\n'):
            with self.assertRaises(M.NotSure, msg=row):
                self.moved(BASE + [row])
        with self.assertRaises(M.NotSure):  # tls's names are not known in another crate's file
            self.moved(BASE + ['    ("log", "log/a.rs", "a", "b", LIVE_SERVER),\n'])


class InGit(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.git("init", "-q", "-b", "main")
        self.commit({"stack/controls.py": old(*BASE)})
        self.git("checkout", "-q", "-b", "topic")
        self.commit({"stack/controls.py": old(LOG, NEW, WS, LOG2, TLS)})
        self.git("checkout", "-q", "main")
        self.files = {f"stack/{crate}/controls.py": text for crate, text in M.split(old(*BASE)).items()}
        self.commit({"stack/controls.py": NEW_RUNNER, **self.files})

    def git(self, *args, ok=True):
        env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_COMMITTER_NAME="t",
                   GIT_COMMITTER_EMAIL="t@t", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull)
        done = subprocess.run(["git", *args], cwd=self.dir, env=env, capture_output=True, text=True)
        self.assertEqual(done.returncode == 0, ok, done.stdout + done.stderr)
        return done.stdout

    def commit(self, files):
        for name, text in files.items():
            (self.dir / name).parent.mkdir(parents=True, exist_ok=True)
            (self.dir / name).write_text(text)
        self.git("add", "-A")
        self.git("commit", "-qm", "c")

    def run_tool(self, *args):
        self.said = io.StringIO()
        with contextlib.redirect_stdout(self.said), contextlib.redirect_stderr(self.said):
            return M.main(list(args), root=self.dir)

    def text(self, name):
        return (self.dir / name).read_text()

    def test_a_merge_that_is_under_way_is_finished_from_either_side(self):
        for mine, other in (("topic", "main"), ("main", "topic")):
            self.git("checkout", "-q", "-b", f"from-{mine}", mine)
            self.git("merge", "-q", other, ok=False)
            self.assertEqual(self.run_tool("move"), 0, self.said.getvalue())
            self.assertEqual(self.text("stack/controls.py"), NEW_RUNNER)
            self.assertIn(without_crate(LOG) + without_crate(NEW) + without_crate(LOG2), self.text("stack/log/controls.py"))
            self.git("commit", "-qm", "merged")  # nothing is left unmerged
            self.assertEqual(self.git("status", "--porcelain"), "")

    def test_a_dry_run_names_the_files_and_writes_none(self):
        self.assertEqual(self.run_tool("move", "--dry-run", "topic", "main"), 0)
        self.assertEqual(self.said.getvalue(), "wrote   stack/log/controls.py\n")
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_what_it_is_not_sure_of_writes_nothing(self):
        self.assertEqual(self.run_tool("move"), 1)
        self.assertIn("no merge is under way", self.said.getvalue())
        self.assertEqual(self.run_tool("move", "main", "main"), 1)
        self.assertIn("nothing to move", self.said.getvalue())
        self.git("checkout", "-q", "topic")
        self.commit({"stack/log/controls.py": self.files["stack/log/controls.py"]})
        self.assertEqual(self.run_tool("move", "topic", "main"), 1)
        self.assertIn("files of its own for log", self.said.getvalue())
        self.assertEqual(self.git("status", "--porcelain"), "")

    def two_common_commits(self, main):
        """Branches a, split and with the rows MAIN, and b that have each merged the other's first commit."""
        self.git("checkout", "-q", "-b", "a", "topic~1")
        self.commit({"stack/controls.py": old(*BASE, NEW), "a": "1"})
        self.git("checkout", "-q", "-b", "b", "topic~1")
        self.commit({"b": "1"})
        a, b = self.git("rev-parse", "a").strip(), self.git("rev-parse", "b").strip()
        self.git("merge", "-q", "-m", "m", a)
        self.git("checkout", "-q", "a")
        self.git("merge", "-q", "-m", "m", b)
        self.commit({f"stack/{crate}/controls.py": text for crate, text in M.split(old(*main)).items()}
                    | {"stack/controls.py": NEW_RUNNER})
        self.assertEqual(len(self.git("merge-base", "--all", "a", "b").split()), 2)

    def test_two_common_commits_that_lead_to_different_rows_are_refused(self):
        self.two_common_commits(BASE)  # taken out on main since one of them, or added by the branch since the other
        self.assertEqual(self.run_tool("move", "b", "a"), 1)
        self.assertIn("lead to different rows", self.said.getvalue())

    def test_two_common_commits_that_lead_to_the_same_rows_are_fine(self):
        self.two_common_commits(BASE + [NEW])
        self.git("checkout", "-q", "b")
        self.commit({"stack/controls.py": old(*BASE, NEW, NEW.replace("new.rs", "b.rs"))})
        self.assertEqual(self.run_tool("move", "--dry-run", "b", "a"), 0, self.said.getvalue())
        self.assertEqual(self.said.getvalue(), "wrote   stack/log/controls.py\n")

    def test_split_writes_the_same_bytes_from_a_commit(self):
        for name in self.files:
            (self.dir / name).unlink()
        self.assertEqual(self.run_tool("split", "topic~1"), 0)
        self.assertEqual({name: self.text(name) for name in self.files}, self.files)


if __name__ == "__main__":
    unittest.main()
