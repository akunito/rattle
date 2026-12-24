"""prove_crates.py calls a crate passed only when a machine proved it at the commit that was asked for."""
import contextlib
import io
import itertools
import json
import os
import re
import subprocess
import tempfile
import time
import unittest
import unittest.mock
from pathlib import Path

import prove_crates as P

WORKFLOWS = Path(__file__).resolve().parents[1] / "workflows"
ONE, TWO = "1" * 40, "2" * 40


def setUpModule():
    """The disk of the machine that runs the tests is not looked through, and may be full."""
    empty = tempfile.TemporaryDirectory()
    unittest.addModuleCleanup(empty.cleanup)
    for name, value in (("PLACES", (Path(empty.name),)), ("ROOM", 0)):
        patch = unittest.mock.patch.object(P, name, value)
        patch.start()
        unittest.addModuleCleanup(patch.stop)


def passed(*crates):
    return {crate: {"state": P.PASSED, "why": "", "seconds": 61, "megabytes": 5120, "free": 40000, "log": "", "folders": ""}
            for crate in crates}


def git(where, *args):
    return subprocess.run(["git", "-C", str(where), "-c", "user.name=t", "-c", "user.email=t@example.com",
                           "-c", "commit.gpgsign=false", *args], check=True, capture_output=True, text=True).stdout.strip()


class Asked(unittest.TestCase):
    def test_a_comma_starts_another_machine(self):
        self.assertEqual(P.machines(" compiler/cli compiler/cli/rattle,compiler/typeck "),
                         [[*P.LIBRARY], ["compiler/cli", "compiler/cli/rattle"], ["compiler/typeck"]])

    def test_every_run_proves_the_library_once(self):
        self.assertEqual(P.machines("library/std compiler/cli"), [["library/core"], ["library/std", "compiler/cli"]])
        self.assertEqual(P.machines("library/std, library/core"), [["library/std"], ["library/core"]])
        self.assertEqual(len(P.machines(",".join("abcdefgh"))), P.MOST_MACHINES + 1)

    def test_what_is_no_list_of_crates_is_refused(self):
        for text in ("", " ", "a,", "a,,b", "/a", "../a", "a/", "a;b", "$(a)", "-a", "//a", "a:b", "a a", "a,a", "A",
                     ",".join("abcdefghi")):
            with self.assertRaises(ValueError, msg=text):
                P.machines(text)

    def test_only_a_full_id_names_a_commit(self):
        self.assertEqual(P.full_id(ONE), ONE)
        for text in ("", "main", ONE[:39], ONE + "\n", "--all"):
            with self.assertRaises(ValueError, msg=text):
                P.full_id(text)


class Plan(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        origin, clone = Path(folder.name, "origin"), Path(folder.name, "clone")

        origin.mkdir()
        git(origin, "init", "-q", "-b", "main")
        git(origin, "config", "uploadpack.allowAnySHA1InWant", "true")
        git(origin, "config", "uploadpack.allowFilter", "true")
        for name in (*(f"rattle/{crate}/BUILD.bazel" for crate in P.LIBRARY), "rattle/compiler/cli/BUILD.bazel", "rattle/compiler/cli/rattle/BUILD.bazel", "rattle/docs/a.md"):
            Path(origin, name).parent.mkdir(parents=True, exist_ok=True)
            Path(origin, name).write_text("")
        git(origin, "add", "-A")
        git(origin, "commit", "-qm", "ours")
        self.ours = git(origin, "rev-parse", "HEAD")
        git(origin, "commit", "-qm", "a fork's", "--allow-empty")
        self.forks = git(origin, "rev-parse", "HEAD")
        git(origin, "update-ref", "refs/pull/1/head", self.forks)
        git(origin, "reset", "-q", "--hard", self.ours)
        git(folder.name, "clone", "-q", f"file://{origin}", str(clone))
        here = os.getcwd()
        self.addCleanup(os.chdir, here)
        os.chdir(clone)

    def test_each_machine_has_a_name_and_its_crates(self):
        self.assertEqual(P.plan(self.ours, "compiler/cli/rattle, compiler/cli", P.MAIN),
                         [{"name": "library-core-library-std", "crates": "library/core library/std"},
                          {"name": "compiler-cli-rattle", "crates": "compiler/cli/rattle"},
                          {"name": "compiler-cli", "crates": "compiler/cli"}])

    def test_a_folder_that_is_no_crate_of_the_commit_is_refused(self):
        for crate in ("docs", "compiler/typeck"):
            with self.assertRaisesRegex(ValueError, "is no crate at"):
                P.plan(self.ours, f"compiler/cli {crate}", P.MAIN)

    def test_a_forks_commit_never_runs_on_main(self):
        """What it leaves in main's cache would be read by the runs of every branch."""
        with self.assertRaisesRegex(ValueError, "on no branch of this repository"):
            P.plan(self.forks, "compiler/cli", P.MAIN)
        self.assertEqual(len(P.plan(self.forks, "compiler/cli", "refs/heads/another")), 2)

    def test_a_commit_that_is_nowhere_is_refused(self):
        with self.assertRaisesRegex(ValueError, "has no commit"):
            P.plan(ONE, "compiler/cli", P.MAIN)


class Target(unittest.TestCase):
    def test_the_crate_is_told_from_its_tests_and_twins(self):
        library = "_library rule //compiler/cli:cli\n_library rule //compiler/cli:cli.tests\n" \
                  "genrule rule //compiler/cli:source_hash\n_theorem_test rule //compiler/cli:cli_test\nsource file //compiler/cli:BUILD.bazel\n"
        self.assertEqual(P.target("compiler/cli", library), ("_library", "//compiler/cli:cli"))
        hosted = "_hosted_binary rule //a:rattle\n_library rule //a:rattle.crate\n_binary rule //a:rattle.baseline\n"
        self.assertEqual(P.target("a", hosted), ("_library", "//a:rattle.crate"))
        program = "_library rule //a:verified.tests\n_binary rule //a:verified\n_verdict_test rule //a:verified_verdict_test\n"
        self.assertEqual(P.target("a", program), ("_binary", "//a:verified"))

    def test_none_or_several_is_no_guess(self):
        for kinds in ("", "genrule rule //a:b\n", "_library rule //a:b\n_binary rule //a:c\n"):
            with self.assertRaisesRegex(ValueError, "this needs one"):
                P.target("a", kinds)


BAZEL = """#!/bin/bash
case "$1 $2" in
  "query attr(proved, 0, //open:it)"*) echo //open:it ;;
  "query --noimplicit_deps") [[ $3 != *"deps(//upper:it)"* ]] || echo //wrong:it ;;
  "query attr"*) ;;
  query*) crate=${3#//}; crate=${crate%:*}; [ "$crate" != unread ] || { echo "no such package" >&2; exit 7; }
          kind=_library; [[ $crate != program* ]] || kind=_binary
          echo "$kind rule //$crate:it" ;;
  "build //program:it"*) exit 0 ;;
  "build //programwrong:it"*) echo "ERROR: /w/rattle/programwrong/BUILD.bazel:6:14: Checking the verdict of //programwrong:it failed: (Exit 1): rattle"; exit 1 ;;
  test*) case "$* $(cat prove-crates/BUILD.bazel)" in
           *--norun_validations*//library/*) exit 38 ;;
           *--norun_validations*) ;;
           *//library/*) exit 0 ;;
           *) exit 39 ;;
         esac
         grep -o '//[a-z]*:it' prove-crates/BUILD.bazel
         case "$(cat prove-crates/BUILD.bazel)" in
           *//good:it*) exit 0 ;;
           *//program*) echo "ERROR: /w/rattle/prove-crates/BUILD.bazel:3:13: '//program:it' does not have mandatory providers: 'ProofInfo'"; exit 1 ;;
           *//above:it*) echo "ERROR: /w/rattle/library/std/BUILD.bazel:6:15: Checking the theorem of //library/std:std failed: (Exit 1): rattle"; exit 1 ;;
           *//wrong:it*) echo "ERROR: /w/rattle/wrong/BUILD.bazel:6:15: Checking the theorem of //wrong:it failed: (Exit 1): rattle"
                         echo "the proof is wrong"; exit 1 ;;
           *//big:it*) echo "Killed: Exit 137"; exit 1 ;;
           *//slow:it*) exec sleep 60 ;;
           *//full:it*) mkdir "$PLACE/sandbox"; head -c 3000000 /dev/zero >"$PLACE/sandbox/big"
                        trap 'rm -r "$PLACE/sandbox"; exit 8' TERM; for _ in {1..600}; do sleep 0.1; done ;;
           *) exit 37 ;;
         esac ;;
esac
"""


class Prove(unittest.TestCase):
    def prove(self, crates, seconds=30):
        with tempfile.TemporaryDirectory() as folder:
            bazel = Path(folder, "bazel")
            bazel.write_text(BAZEL)
            with contextlib.redirect_stdout(io.StringIO()):
                return P.prove(crates.split(), Path(folder), ["bash", str(bazel)], time.monotonic() + seconds, Path(folder, "proved"))

    def test_only_a_proof_that_ran_and_held_has_passed(self):
        results = self.prove("wrong good big broken unread")
        self.assertEqual({crate: it["state"] for crate, it in results.items()},
                         {"wrong": P.FAILED, "good": P.PASSED, "big": P.NOT_RUN, "broken": P.NOT_RUN, "unread": P.NOT_RUN})
        self.assertIn("the proof is wrong", results["wrong"]["log"])
        self.assertIn("out of memory", results["big"]["why"])
        self.assertIn("status 37", results["broken"]["why"])
        self.assertIn("no such package", results["unread"]["why"])

    def test_a_library_is_proved_by_its_theorem(self):
        self.assertEqual(P.theorems(["//a:b", "//a:b.tests"]).splitlines()[2:],
                         ['theorem_test(name = "theorem-0", size = "small", crate = "//a:b")',
                          'theorem_test(name = "theorem-1", size = "small", crate = "//a:b.tests")'])

    def test_only_the_librarys_machine_proves_the_library(self):
        """The stand-in for Bazel ends with 38 or 39 if a crate has the options of the other kind."""
        results = self.prove("library/core library/std good")
        self.assertEqual({it["state"] for it in results.values()}, {P.PASSED})

    def test_a_wrong_crate_below_that_the_library_does_not_prove_is_red(self):
        upper = self.prove("upper")["upper"]
        self.assertEqual(upper["state"], P.NOT_RUN)
        self.assertIn("Checking the theorem of //wrong:it failed", upper["why"])

    def test_a_program_is_proved_by_its_verdict(self):
        """A theorem_test doesn't take a program, and Bazel stops before it proves anything."""
        results = self.prove("program programwrong")
        self.assertEqual({crate: it["state"] for crate, it in results.items()}, {"program": P.PASSED, "programwrong": P.FAILED})

    def test_a_proof_that_was_not_tried_is_not_called_failed(self):
        """Bazel ends with the same status when it can't read the target, or when a crate below fails."""
        self.assertEqual(self.prove("above")["above"]["state"], P.NOT_RUN)
        self.assertRegex(self.prove("above")["above"]["why"], "^it was not tried: library/std/BUILD.bazel:6:15: Checking the theorem of //library/std:std failed")
        unread = "ERROR: /w/rattle/prove-crates/BUILD.bazel:3:13: '//a:b' does not have mandatory providers: 'ProofInfo'\nERROR: Build did NOT complete successfully\n"
        self.assertEqual(P.outcome("a", 1, unread),
                         (P.NOT_RUN, "it was not tried: prove-crates/BUILD.bazel:3:13: '//a:b' does not have mandatory providers: 'ProofInfo'"))

    def test_the_peak_counts_memory_and_swap(self):
        with tempfile.TemporaryDirectory() as folder:
            page = Path(folder, "meminfo")
            page.write_text("MemTotal: 16384000 kB\nMemAvailable: 1024000 kB\nSwapTotal: 4096000 kB\nSwapFree: 3072000 kB\nHugePages_Total: 0\n")
            with unittest.mock.patch.object(P, "MEMORY", page):
                self.assertEqual(self.prove("good")["good"]["megabytes"], 16000)
            with unittest.mock.patch.object(P, "MEMORY", Path(folder, "none")):
                self.assertEqual(self.prove("good")["good"]["megabytes"], 0)

    def test_a_crate_without_proofs_is_not_called_failed(self):
        results = self.prove("open good")
        self.assertEqual([(it["state"], it["why"]) for it in results.values()],
                         [(P.NOT_RUN, "it has no proofs (proved = False)"), (P.PASSED, "")])

    def test_the_time_is_shared_and_what_it_does_not_reach_has_not_run(self):
        results = self.prove("good slow good2", seconds=2)
        self.assertEqual([(it["state"], it["why"]) for it in results.values()],
                         [(P.PASSED, ""), (P.NOT_RUN, "no time was left"), (P.NOT_RUN, "no time was left")])

    def test_a_proof_ends_while_the_disk_still_has_room_for_its_result(self):
        """A machine whose disk is full stops at once, and what it knew about the proof is lost. Bazel clears its sandbox when it is stopped."""
        with tempfile.TemporaryDirectory() as place, unittest.mock.patch.object(P, "ROOM", 5000), \
                unittest.mock.patch.object(P, "PLACES", (Path(place),)), \
                unittest.mock.patch.object(P, "free_disk", side_effect=itertools.chain([9000, 9000], itertools.repeat(4999))):
            with unittest.mock.patch.dict(os.environ, {"PLACE": place}):
                results = self.prove("full good", seconds=10)
            self.assertEqual(os.listdir(place), [])
        self.assertEqual([(it["state"], it["why"], it["free"]) for it in results.values()],
                         [(P.NOT_RUN, "the disk is nearly full", 4999)] * 2)
        self.assertRegex(results["full"]["folders"], r"(?m)^ +[34] \S+/sandbox$")
        page = P.summary(ONE, results)
        self.assertIn("| `full` | NOT RUN: the disk is nearly full |", page)
        self.assertIn(" 4999 MB |", page)
        self.assertIn(results["full"]["folders"], page)


class Output(unittest.TestCase):
    """Bazel leaves out all the output of a step that is larger than its limit, 1 MB if nobody sets one."""

    BAZEL = """#!/bin/bash
case "$1 $2" in
  "query attr"*) ;;
  query*) echo "_library rule //a/b:it" ;;
  *) echo "[1 / 2] Checking the theorem of //a/b:it; 60s"
     echo "ERROR: /w/rattle/a/b/BUILD.bazel:6:15: Checking the theorem of //a/b:it failed: (Exit 1): rattle"
     echo
     if grep -q -- "^common .*--experimental_ui_max_stdouterr_bytes=-1$" user.bazelrc; then
       for number in {1..3000}; do printf 'error: goal %s is open\n  --> a/b/src/lib.rt:%s:5\n\n' $number $number; done
     else
       echo "stderr (/tmp/stderr-412) 1131870 exceeds maximum size of --experimental_ui_max_stdouterr_bytes=1048576 bytes; skipping"
     fi
     echo "INFO: Elapsed time: 9s"; exit 1 ;;
esac
"""

    def test_a_large_proof_shows_its_first_errors_and_keeps_them_all(self):
        with tempfile.TemporaryDirectory() as folder:
            sources, programs, said = Path(folder, "sources"), Path(folder, "bin"), io.StringIO()
            Path(sources, "rattle").mkdir(parents=True)
            programs.mkdir()
            Path(programs, "bazel").write_text(self.BAZEL)
            Path(programs, "bazel").chmod(0o755)
            git(sources, "init", "-q")
            git(sources, "commit", "-q", "--allow-empty", "-m", "one")
            with unittest.mock.patch.dict(os.environ, {"CRATES": "a/b", "PATH": f"{programs}:{os.environ['PATH']}"}), \
                    contextlib.redirect_stdout(said):
                self.assertEqual(P.main(["prove", str(sources), "cache", "1", str(Path(folder, "proved"))]), 1)
            result = json.loads(Path(folder, "proved/proved.json").read_text())["crates"]["a/b"]
            whole = Path(folder, "proved/a/b.log").read_text()
        self.assertEqual(result["state"], P.FAILED)
        self.assertIn("error: goal 3000 is open\n", whole)
        self.assertIn("error: goal 1 is open\n  --> a/b/src/lib.rt:1:5\n", result["log"])
        self.assertIn(result["log"], said.getvalue())
        self.assertIn("[1 / 2] Checking", said.getvalue())
        self.assertIn("INFO: Elapsed time", said.getvalue())
        self.assertLess(len(said.getvalue()), 8000)

    def test_an_error_with_long_lines_leaves_room_for_the_next(self):
        shown = P.first_errors("error: one\n" + ("      goal : " + "x" * 9999 + "\n") * 5 + "\nwarning: w\n\nerror: two\n")
        self.assertIn("error: two", shown)
        self.assertNotIn("warning", shown)

    def test_without_an_error_the_last_lines_are_shown(self):
        self.assertTrue(P.first_errors("".join(f"line {n}\n" for n in range(99))).endswith("line 97\nline 98"))


class Report(unittest.TestCase):
    def main(self, crates, *files, library=passed(*P.LIBRARY)):
        files = ({"commit": ONE, "crates": library}, *files)
        with tempfile.TemporaryDirectory() as folder:
            for number, file in enumerate(files):
                Path(folder, f"proved-{number}").mkdir()
                Path(folder, f"proved-{number}/proved.json").write_text(json.dumps(file))
            page, said = Path(folder, "summary"), io.StringIO()
            with unittest.mock.patch.dict(os.environ, {"COMMIT": ONE, "CRATES": crates, "GITHUB_STEP_SUMMARY": str(page)}), \
                    contextlib.redirect_stdout(said):
                status = P.main(["report", folder])
            return status, page.read_text()

    def test_all_passed(self):
        status, page = self.main("a b, c", {"commit": ONE, "crates": passed("a", "b")}, {"commit": ONE, "crates": passed("c")})
        self.assertEqual(status, 0)
        self.assertIn(f"## Proofs at {ONE}\n", page)
        self.assertIn("| `c` | passed | 1 min 1 s | 5120 MB | 40000 MB |", page)

    def test_without_the_librarys_proof_nothing_has_passed(self):
        core, std = P.LIBRARY
        wrong = {std: {"state": P.FAILED, "why": "", "seconds": 5, "log": "std is wrong\n"}}
        for library, line in (({}, f"| `{core}` | NOT RUN: no machine gave a result |"),
                              (passed(core), f"| `{std}` | NOT RUN: no machine gave a result |"),
                              (passed(core) | wrong, f"| `{std}` | failed |")):
            status, page = self.main("a", {"commit": ONE, "crates": passed("a")}, library=library)
            self.assertEqual(status, 1)
            self.assertIn("| `a` | passed |", page)
            self.assertIn(line, page)

    def test_a_machine_that_died_is_listed_and_red(self):
        status, page = self.main("a, b", {"commit": ONE, "crates": passed("a")})
        self.assertEqual(status, 1)
        self.assertIn("| `b` | NOT RUN: no machine gave a result |", page)
        self.assertEqual(self.main("a")[0], 1)

    def test_a_result_of_another_commit_is_none(self):
        status, page = self.main("a", {"commit": TWO, "crates": passed("a")})
        self.assertEqual(status, 1)
        self.assertIn(f"NOT RUN: its result is of commit {TWO}", page)

    def test_a_failure_shows_its_log(self):
        failed = {"a": {"state": P.FAILED, "why": "", "seconds": 5, "log": "line 7 is wrong\n"}}
        status, page = self.main("a b", {"commit": ONE, "crates": failed | passed("b")})
        self.assertEqual(status, 1)
        self.assertIn("| `a` | failed |", page)
        self.assertIn("line 7 is wrong", page)


class Workflow(unittest.TestCase):
    def test_the_whole_output_is_uploaded_with_the_result(self):
        text = (WORKFLOWS / "prove-crates.yml").read_text()
        self.assertIn(' 320 "$RUNNER_TEMP/proved"\n', text)
        self.assertIn("          path: ${{ runner.temp }}/proved\n", text)

    def test_it_starts_by_hand_and_can_only_read(self):
        text = (WORKFLOWS / "prove-crates.yml").read_text() + (WORKFLOWS / "last-compiler.yml").read_text()
        self.assertEqual(set(re.findall(r"(?m)^  (\w+):$", re.search(r"(?ms)^on:\n(.*?)^\S", text)[1])), {"workflow_dispatch"})
        self.assertEqual(set(re.findall(r"(?m)^ +([a-z-]+: (?:read|write))$", text)), {"actions: read", "contents: read"})
        self.assertNotIn("secrets", text)

    def test_text_of_the_input_is_never_part_of_a_script(self):
        for name in ("prove-crates.yml", "last-compiler.yml"):
            for script in re.findall(r"(?m)^( +)(?:- )?run: (.*\n(?:\1  .*\n|\n)*)", (WORKFLOWS / name).read_text()):
                self.assertNotIn("${{", script[1], name)

    def test_the_machines_prove_with_the_compiler_of_the_commit(self):
        """Without it the job fails. A cached one of other sources would prove something else."""
        text = (WORKFLOWS / "prove-crates.yml").read_text()
        self.assertRegex(text, r"needs: \[plan, compiler\]\n")
        self.assertRegex(text, r"uses: \./\.github/workflows/last-compiler\.yml\n(?:    .*\n)*?      commit: \$\{\{ inputs\.commit \}\}\n      name: trial\n")
        self.assertNotIn("path: rattle/build/rattle\n", text)

    def test_only_main_writes_the_cache_that_the_proofs_read(self):
        """A commit that is still to be checked could leave a result there that is not true."""
        writes, reads = ((WORKFLOWS / name).read_text() for name in ("antt-cache.yml", "prove-crates.yml"))
        self.assertIn("    if: github.ref == 'refs/heads/main'\n", writes)
        self.assertNotIn("cache/save", reads)
        key = r"key: (antt-disk-\$\{\{ hashFiles\(.*\) \}\})\n"
        self.assertEqual(re.findall(key, writes), re.findall(key, reads))
        self.assertEqual(len(re.findall(key, reads)), 1)


if __name__ == "__main__":
    unittest.main()
