"""The shortcuts of stack/controls.py: what stack/test.sh rebuilds for one control.

A control plants one bug, and the test run that must catch it rebuilds only the
crates the bug can reach. These tests pin that choice down with a stand-in for
rustc that only writes down what it was asked to build.
"""
import contextlib
import importlib.util
import io
import json
import os
import re
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

STACK = Path(__file__).resolve().parents[2] / "stack"
FAKE_RUSTC = """#!/bin/sh
# Writes down "KIND crate_name" and an output file that does nothing.
kind=bin; name=; out=
while [ $# -gt 0 ]; do
  case $1 in
    --test) kind=test ;;
    --crate-type) shift; [ "$1" = rlib ] && kind=rlib ;;
    --crate-name) shift; name=$1 ;;
    -o) shift; out=$1 ;;
  esac
  shift
done
echo "$kind $name" >> "$BUILT"
printf '#!/bin/sh\\nexit 0\\n' > "$out"
chmod +x "$out"
"""


def load_controls():
    spec = importlib.util.spec_from_file_location("stack_controls", STACK / "controls.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def crate_graph():
    """{folder: (crate name, [dependency crate names])}, as test.sh lists them."""
    text = (STACK / "test.sh").read_text()
    return {folder: (name, [d for d in deps.split(",") if d])
            for folder, name, deps in re.findall(r'^  "([^:"]+):([^:"]+):([^"]*)"$', text, re.M)}


def reach(graph, folder):
    """The folders whose code a crate is built from: itself and its dependencies."""
    by_name = {name: f for f, (name, _) in graph.items()}
    seen, todo = set(), [folder]
    while todo:
        f = todo.pop()
        if f not in seen:
            seen.add(f)
            todo += [by_name[d] for d in graph[f][1]]
    return seen


CONTROLS_PER_PART = 300


class EveryControlIsReachable(unittest.TestCase):
    def test_each_control_changes_a_crate_that_its_test_is_built_from(self):
        graph = crate_graph()
        for crate, path, *_ in load_controls().CONTROLS:
            self.assertIn(crate, graph, f"{path}: {crate} is not a crate of test.sh")
            self.assertIn(path.split("/")[0], reach(graph, crate),
                          f"{path} changes code that the tests of {crate} are not built from")


ONE_ROW = 'CONTROLS = [("src/a.rs", "a", "b", "t")]\n'


class CrateFiles(unittest.TestCase):
    """Each crate's controls are in stack/CRATE/controls.py. stack/controls.py reads those files and runs none."""

    def test_every_crate_file_is_loaded(self):
        module = load_controls()
        there = {path.parent.name for path in STACK.glob("*/controls.py")}
        self.assertGreater(len(there), 50)
        self.assertEqual({control[0] for control in module.CONTROLS}, there, "a file with no control, or one not read")
        with tempfile.TemporaryDirectory() as tmp:
            for crate in ("new-crate", "a", "z9"):
                (Path(tmp) / crate).mkdir()
                (Path(tmp) / crate / "controls.py").write_text(ONE_ROW)
            (Path(tmp) / "none").mkdir()
            self.assertEqual([c[:2] for c in module.load(tmp)[1]],
                             [("a", "a/src/a.rs"), ("new-crate", "new-crate/src/a.rs"), ("z9", "z9/src/a.rs")])

    def test_the_list_names_every_control_of_the_crates_asked_for(self):
        listed = subprocess.run([sys.executable, "-B", str(STACK / "controls.py"), "--list", "ws", "log"],
                                capture_output=True, text=True, encoding="utf-8", check=True,
                                env=dict(os.environ, PYTHONIOENCODING="utf-8")).stdout
        wanted = [c for c in load_controls().CONTROLS if c[0] in ("ws", "log")]
        self.assertEqual(listed.splitlines(), [str(c) for c in wanted])

    def test_a_row_may_plant_its_bug_in_another_crate_and_use_a_name_above_it(self):
        source = '"""Doc."""\nLIVE = ("l",)\nCONTROLS = [("../ui/src/a.rs", "a", "b", ("t",) + LIVE)]\n'
        names, controls = load_controls().controls_in(source, "ui-web")
        self.assertEqual(controls, [("ui-web", "ui/src/a.rs", "a", "b", ("t", "l"))])
        self.assertEqual(names, {"LIVE": ("l",)})

    def test_a_file_that_holds_code_is_refused(self):
        for code in ("import os\n" + ONE_ROW, ONE_ROW + "print('x')\n", ONE_ROW + "CONTROLS = []\n",
                     'CONTROLS = [("src/a.rs", "a", "b", open("x").read())]\n', "CONTROLS = [] * 2\n",
                     'CONTROLS = [("src/a.rs", "a", f"{1}", "t")]\n', 'CONTROLS = [("src/a.rs", "a", "b", T)]\n'):
            with self.assertRaises(ValueError, msg=code):
                load_controls().controls_in(code, "ws")

    def test_a_row_that_is_not_a_control_of_stack_is_refused(self):
        for row in ('("src/a.rs", "a", "b")', '("ws", "src/a.rs", "a", "b", "t")', '("src/a.rs", "a", "b", ())',
                    '("../../a.rs", "a", "b", "t")', '("/a.rs", "a", "b", "t")', '("../test.sh", "a", "b", "t")',
                    '("src/a.rs", "a", "b", ("t", ("u",)))'):
            with self.assertRaises(ValueError, msg=row):
                load_controls().controls_in(f"CONTROLS = [{row}]\n", "ws")


@unittest.skipIf(sys.platform == "win32", "test.sh runs in bash with symbolic links")
class WhatTestShBuilds(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)
        (root / "bin").mkdir()
        rustc = root / "bin" / "rustc"
        rustc.write_text(FAKE_RUSTC)
        rustc.chmod(rustc.stat().st_mode | stat.S_IEXEC)
        # Only the script: it does not look at the sources, the stand-in does not either.
        (root / "stack").mkdir()
        (root / "stack" / "test.sh").write_bytes((STACK / "test.sh").read_bytes())
        self.root = root
        self.log = root / "built"

    def run_test_sh(self, *args, out="out", **env):
        self.log.write_text("")
        result = subprocess.run(
            ["bash", str(self.root / "stack" / "test.sh"), *args], capture_output=True, text=True,
            env=dict(os.environ, PATH=f"{self.root / 'bin'}{os.pathsep}{os.environ['PATH']}",
                     BUILT=str(self.log), STACK_OUT=str(self.root / out), **env))
        built = [tuple(line.split()) for line in self.log.read_text().splitlines()]
        return result, built

    def clean_build(self):
        result, built = self.run_test_sh(out="clean", STACK_BUILD_ONLY="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual({kind for kind, _ in built}, {"rlib"}, "a clean build runs no tests")
        return {name for _, name in built}

    def test_only_the_named_crates_and_what_they_use_are_built(self):
        result, built = self.run_test_sh("ui-state", "http")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(built, [("rlib", "ui"), ("rlib", "ui_state"), ("test", "ui_state"),
                                 ("rlib", "http"), ("test", "http")])

    def test_all_crates_are_built_and_tested_without_names(self):
        result, built = self.run_test_sh()
        self.assertEqual(result.returncode, 0, result.stderr)
        graph = crate_graph()
        self.assertEqual({n for k, n in built if k == "rlib"}, {name for name, _ in graph.values()})
        self.assertEqual({n for k, n in built if k == "test"}, {name for name, _ in graph.values()})

    def test_only_the_changed_crate_and_what_uses_it_are_rebuilt(self):
        self.clean_build()
        # session uses crypto and server, and server uses http: a change in http
        # reaches session through server, and crypto is taken from the clean build.
        result, built = self.run_test_sh("session", STACK_REUSE=str(self.root / "clean"), STACK_DIRTY="http")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(built, [("rlib", "http"), ("rlib", "server"), ("rlib", "session"), ("test", "session")])
        self.assertTrue((self.root / "out" / "libcrypto.rlib").is_symlink())
        self.assertFalse((self.root / "out" / "libhttp.rlib").is_symlink())

    def test_a_named_crate_that_the_change_cannot_reach_is_an_error_not_a_pass(self):
        self.clean_build()
        result, built = self.run_test_sh("server", STACK_REUSE=str(self.root / "clean"), STACK_DIRTY="json")
        self.assertEqual(result.returncode, 2)
        self.assertIn("does not reach server", result.stderr)
        self.assertNotIn(("test", "server"), built)

    def test_a_reuse_without_a_changed_folder_is_an_error_for_the_named_crate(self):
        self.clean_build()
        result, built = self.run_test_sh("http", STACK_REUSE=str(self.root / "clean"))
        self.assertEqual(result.returncode, 2)
        self.assertNotIn(("test", "http"), built)


class Parts(unittest.TestCase):
    def test_the_parts_of_a_run_are_all_of_it_and_no_control_is_in_two(self):
        module = load_controls()
        controls = module.CONTROLS
        for parts in range(1, 8):
            seen = [c for part in range(1, parts + 1) for c in module.shard(controls, part, parts)]
            self.assertEqual(sorted(map(id, seen)), sorted(map(id, controls)), f"{parts} parts")

    def test_a_part_that_cannot_be_run_is_an_error_not_an_empty_run(self):
        for value in ("0/2", "3/2", "1/0", "x", "2", "1/2/3", ""):
            result = subprocess.run([sys.executable, "-B", str(STACK / "controls.py"), "--shard", value],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 2, f"--shard {value!r}: {result.stdout}{result.stderr}")
        result = subprocess.run([sys.executable, "-B", str(STACK / "controls.py"), "--shard"],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 2)

    def test_the_workflow_runs_every_part_through_one_key_of_a_matrix(self):
        workflow = (STACK.parent / ".github" / "workflows" / "antt.yml").read_text()
        job = re.search(r"^  stack:\n(.*?)^  \w", workflow, re.M | re.S).group(1)
        # job-total counts every job of the matrix, so a second key would make parts of it.
        keys = re.search(r"^      matrix:\n((?:        .*\n)+)", job, re.M).group(1)
        self.assertEqual(re.findall(r"^        (\w+):", keys, re.M), ["part"], keys)
        self.assertIn('--shard "$(( ${{ strategy.job-index }} + 1 ))/${{ strategy.job-total }}"', job)
        self.assertIn("fail-fast: false", job)

    def test_every_night_each_part_is_built_with_the_rattle_compiler(self):
        workflows = STACK.parent / ".github" / "workflows"
        nightly = (workflows / "stack-planted-rattle.yml").read_text()
        self.assertRegex(nightly, r'(?m)^  schedule:\n    - cron: "\d+ \d+ \* \* \*"$')
        # The parts are those of a whole run of antt.yml, and run in the same way.
        self.assertIn("run: python3 -B .github/scripts/stack_scope.py --all < /dev/null >> \"$GITHUB_OUTPUT\"", nightly)
        job = nightly[nightly.index("\n  controls:\n"):]
        self.assertIn("part: ${{ fromJSON(needs.parts.outputs.stack_parts) }}", job)
        keys = re.search(r"^      matrix:\n((?:        .*\n)+)", job, re.M).group(1)
        self.assertEqual(re.findall(r"^        (\w+):", keys, re.M), ["part"], keys)
        self.assertIn("fail-fast: false", job)
        shard = '--shard "$(( ${{ strategy.job-index }} + 1 ))/${{ strategy.job-total }}"'
        self.assertIn("run: python3 -B stack/controls.py " + shard + " --count ", job)
        self.assertIn(shard, (workflows / "antt.yml").read_text())
        # The compiler that the step before put there, and no other.
        self.assertIn('run: stack/rattle-compiler.sh "$RUNNER_TEMP/rattle"\n', job)
        self.assertIn("          STACK_COMPILER: ${{ runner.temp }}/rattle/package\n", job)
        self.assertIn('echo "rattle-compiler.sh: now run stack/rattle.sh $folder/package"', (STACK / "rattle-compiler.sh").read_text())

    def test_the_matrix_has_a_part_for_every_300_controls(self):
        # 580 controls on one runner ran out of the job's 15 minutes on three PRs
        # (#748). After that PR's rebuild shortcut a part of 300 takes about 3
        # minutes; past it, add a part to the matrix before the job times out.
        # The matrix comes from stack_scope.py, which makes one part for every
        # PER_PART controls in scope, so it grows with the list by itself.
        workflow = (STACK.parent / ".github" / "workflows" / "antt.yml").read_text()
        job = re.search(r"^  stack:\n(.*?)^  \w", workflow, re.M | re.S).group(1)
        self.assertIn("part: ${{ fromJSON(needs.changes.outputs.stack_parts) }}", job)
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import stack_scope
        self.assertLessEqual(stack_scope.PER_PART, CONTROLS_PER_PART)
        count = len(load_controls().CONTROLS)
        for n in (1, count, 2 * count + 7):
            self.assertGreaterEqual(len(stack_scope.parts(n)), -(-n // CONTROLS_PER_PART), n)


class RunPassesTheChangedFolder(unittest.TestCase):
    def test_a_control_rebuilds_from_its_changed_folder_and_the_clean_build(self):
        module = load_controls()
        seen = {}

        def fake_output(command, env):
            seen.update(command=command, env=env)
            return ""

        with tempfile.TemporaryDirectory() as work:
            (Path(work) / "ui" / "src").mkdir(parents=True)
            (Path(work) / "ui" / "src" / "diff.rs").write_text("let a = 1;")
            module.output_of = fake_output
            module.run(("ui-server", "ui/src/diff.rs", "a = 1", "a = 2", "a_test"), work, "/clean")
            self.assertEqual(Path(work, "ui", "src", "diff.rs").read_text(), "let a = 1;")
        self.assertEqual(seen["command"][1:], ["ui-server"])
        self.assertEqual(seen["env"]["STACK_DIRTY"], "ui")
        self.assertEqual(seen["env"]["STACK_REUSE"], "/clean")


@unittest.skipIf(sys.platform == "win32", "the scripts run in a Unix shell")
class TheCompilerIsOneSetting(unittest.TestCase):
    CONTROL = ("ws", "ws/src/a.rs", "a = 1", "a = 2", "a_test")

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.package = self.root / "package"
        (self.package / "std").mkdir(parents=True)
        (self.package / "std" / "std.rti").write_text("")
        (self.package / "rattle").write_text("#!/bin/sh\n")
        (self.package / "rattle").chmod(0o755)
        self.work = self.root / "0" / "stack"
        (self.work / "ws" / "src").mkdir(parents=True)
        (self.work / "ws" / "src" / "a.rs").write_text("let a = 1;")

    PASSED = "ok ws::tests::a_test\nok ws::tests::b_test\n"
    AS_LISTED = "rattle.sh: everything is as listed (outputs: x)\n"

    def run_with_rattle_sh_saying(self, said, results=PASSED, control=CONTROL):
        """The verdict on CONTROL where rattle.sh is a stand-in that says SAID and writes down its arguments and,
        as the results of the tests of ws, RESULTS (None: the tests of ws did not run)."""
        (self.work / "said").write_text(said)
        script = self.work / "rattle.sh"
        script.write_text('#!/bin/sh\ncd "$(dirname "$0")"\necho "$@" > asked\ncat ws/src/a.rs > built\ncat said\n'
                          'mkdir -p "$STACK_OUT/log"\n[ ! -f results ] || cp results "$STACK_OUT/log/ws.results"\n')
        script.chmod(0o755)
        (self.work / "results").unlink(missing_ok=True)
        if results is not None:
            (self.work / "results").write_text(results)
        self.module = load_controls()  # (each load has classes of its own)
        return self.module.run(control, str(self.work), "/clean", self.module.compiler_of(str(self.package)))

    def test_rustc_is_the_compiler_when_none_is_named(self):
        module = load_controls()
        for setting in ("", "rustc"):
            self.assertEqual(module.compiler_of(setting).command("/w", "ws"), ["/w/test.sh", "ws"])

    def test_a_package_builds_the_changed_crate_with_rattle_sh(self):
        said = "ERROR: ws::tests::a_test fails and is not listed (see x)\nrattle.sh: 1 problem(s); outputs are in x\n"
        self.assertIsNone(self.run_with_rattle_sh_saying(said))
        self.assertEqual((self.work / "asked").read_text(), f"{self.package} ws\n")
        self.assertEqual((self.work / "built").read_text(), "let a = 2;")
        self.assertEqual((self.work / "ws" / "src" / "a.rs").read_text(), "let a = 1;")

    def test_with_rattle_a_control_fails_as_it_does_with_rustc(self):
        for said, wanted in ((self.AS_LISTED, "undetected"),
                             ("ERROR: ws: the library does not build and is not listed: x\n", "errored: did not build"),
                             ("ERROR: ws::tests::b_test fails and is not listed (see x)\n", "errored: wanted only a_test")):
            self.assertTrue((self.run_with_rattle_sh_saying(said) or "caught").startswith(wanted), said)

    def test_with_rattle_a_test_that_does_not_pass_without_the_bug_cannot_judge_it(self):
        for results in ("FAILED ws::tests::a_test: panicked\nok ws::tests::b_test\n",  # listed as failing
                        "ignored ws::tests::a_test\nok ws::tests::b_test\n",
                        "ok ws::tests::b_test\nok ws::tests::not_a_test\n",  # not in the build with Rattle
                        None):  # the tests of the crate are listed as not building
            verdict = self.run_with_rattle_sh_saying(self.AS_LISTED, results)
            self.assertIsInstance(verdict, self.module.NotJudged, results)
            self.assertIn("a_test", verdict)
        # A test in a module of its own, and a live one, are found by the name that a control gives them.
        for line in ("ok ws::a::tests::a_test\n", "ok ws::a_tests::a_test\n", "ok ws::client_openssl::a_test\n"):
            self.assertEqual(self.run_with_rattle_sh_saying(self.AS_LISTED, line), "undetected: every test passed", line)

    def test_with_rattle_a_control_is_judged_only_when_each_of_its_tests_can_show_the_bug(self):
        both = self.CONTROL[:4] + (("a_test", "b_test"),)
        a_fails = "ERROR: ws::tests::a_test fails and is not listed (see x)\n"
        listed = "FAILED ws::tests::a_test: panicked\nFAILED ws::tests::b_test: panicked\n"
        self.assertIsInstance(self.run_with_rattle_sh_saying(a_fails, listed, both), self.module.NotJudged)
        # ... and a test that passes with the bug in is no less undetected for it
        self.assertTrue(self.run_with_rattle_sh_saying(a_fails, self.PASSED, both).startswith("errored: wanted only"))
        # A test that is not named and fails is news whatever the named ones do.
        other = "ERROR: ws::tests::c_test fails and is not listed (see x)\n"
        self.assertNotIsInstance(self.run_with_rattle_sh_saying(other, listed), self.module.NotJudged)
        # One that may pass now and then need not be among those that ran.
        racing = self.CONTROL[:4] + (("a_test", "?b_test"),)
        self.assertIsNone(self.run_with_rattle_sh_saying(a_fails, "ok ws::tests::c_test\n", racing))

    def test_with_rustc_every_control_is_judged(self):
        module = load_controls()
        module.output_of = lambda command, env: "test result: ok. 3 passed\n"
        verdict = module.run(self.CONTROL, str(self.work), "/clean")
        self.assertEqual(verdict, "undetected: every test passed")
        self.assertNotIsInstance(verdict, module.NotJudged)

    def test_a_control_that_is_not_judged_is_named_and_counted_apart_and_fails_nothing(self):
        module = load_controls()
        other = ("ws", "ws/src/b.rs", "b = 1", "b = 2", "b_test")
        verdicts = [(self.CONTROL, None), (other, module.NotJudged("not judged: b_test does not pass"))]
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            found = module.report(verdicts)
        self.assertEqual(found, {"part": 1, "parts": 1, "caught": 1, "not_caught": 0, "not_judged": ["ws/src/b.rs: b = 2 -> b_test"]})
        self.assertIn("skip ws/src/b.rs: b = 2 -> b_test\n     not judged: b_test does not pass\n", said.getvalue())
        self.assertTrue(said.getvalue().endswith("controls: 1 of 1 caught, 1 not judged\n"), said.getvalue())
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            found = module.report([(self.CONTROL, None), (other, "undetected: every test passed")], 2, 3)
        self.assertEqual(found, {"part": 2, "parts": 3, "caught": 1, "not_caught": 1, "not_judged": []})
        self.assertIn("FAIL ws/src/b.rs", said.getvalue())
        self.assertTrue(said.getvalue().endswith("controls: 1 of 2 caught (part 2 of 3)\n"), said.getvalue())

    def a_run(self, module, verdicts, *args):
        """What controls.py answers and says when its controls end as VERDICTS say, one after the other."""
        controls = [("ws", "ws/src/%s.rs" % name, "x = 1", "x = 2", name + "_test") for name in "abc"[:len(verdicts)]]

        class Compiler:
            prepare = staticmethod(lambda work: None)
            build_clean = staticmethod(lambda work, clean: None)

        said = io.StringIO()
        with tempfile.TemporaryDirectory() as stack, contextlib.redirect_stdout(said), contextlib.redirect_stderr(said), \
                mock.patch.object(module, "CONTROLS", controls), mock.patch.object(module, "STACK", stack), \
                mock.patch.object(module, "IGNORED", {}), mock.patch.object(module, "openssl_is_usable", lambda: True), \
                mock.patch.object(module, "compiler_of", lambda setting: Compiler), \
                mock.patch.object(module, "run", lambda control, work, clean, compiler: verdicts[controls.index(control)]), \
                mock.patch.dict(os.environ, {"STACK_JOBS": "1"}), mock.patch.object(sys, "argv", ["controls.py", *args]):
            return module.main(), said.getvalue()

    def test_what_a_run_found_is_written_where_count_says(self):
        with tempfile.TemporaryDirectory() as tmp:
            count = os.path.join(tmp, "count.json")
            module = load_controls()
            answer, said = self.a_run(module, [None, module.NotJudged("not judged: b_test does not pass"), None], "--count", count)
            self.assertEqual(answer, 0, said)
            with open(count) as f:
                self.assertEqual(json.load(f), {"part": 1, "parts": 1, "caught": 2, "not_caught": 0,
                                                "not_judged": ["ws/src/b.rs: x = 2 -> b_test"]})
            # A run that is red leaves its numbers too: the sum of a night needs every part.
            answer, said = self.a_run(module, [None, "undetected: every test passed", None], "--count", count, "--shard", "1/1")
            self.assertEqual(answer, 1, said)
            with open(count) as f:
                self.assertEqual(json.load(f)["not_caught"], 1)

    def test_count_without_a_file_is_refused(self):
        answer, said = self.a_run(load_controls(), [None], "--count")
        self.assertEqual(answer, 2)
        self.assertIn("--count wants the file to write", said)

    def test_the_runner_reads_the_words_that_rattle_sh_says(self):
        script = (STACK / "rattle.sh").read_text()
        self.assertIn('echo "ok $test" >> "$log.results"', script)
        self.assertIn('local log=$out/log/$name', script)
        self.assertIn('problem "$test fails and is not listed (see', script)
        self.assertIn('problem() { echo "ERROR: $*"', script)
        self.assertIn('echo "rattle.sh: everything is as listed (', script)

    def test_a_copy_for_rattle_has_the_harness_that_rattle_sh_takes_from_beside_stack(self):
        module = load_controls()
        root = self.root / "repo"
        (root / "rattle" / "bazel" / "harness").mkdir(parents=True)
        (root / "rattle" / "bazel" / "harness" / "plain.rt").write_text("x")
        module.STACK = str(root / "stack")
        module.compiler_of(str(self.package)).prepare(str(self.work))
        self.assertTrue((self.work / ".." / "rattle" / "bazel" / "harness" / "plain.rt").is_file())
        self.assertIn("../rattle/bazel/harness", (STACK / "rattle.sh").read_text())

    def test_a_compiler_that_is_not_there_is_an_error_not_a_run_with_rustc(self):
        result = subprocess.run([sys.executable, "-B", str(STACK / "controls.py"), "uuid"], capture_output=True, text=True,
                                env=dict(os.environ, STACK_COMPILER=str(self.root / "none")))
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("STACK_COMPILER", result.stderr)


class StopsTestsThatRunAway(unittest.TestCase):
    """The program that runs away is a child of the command, as a test program is one of test.sh."""

    def child(self, code):
        return ["sh", "-c", '"$0" -c "$1"; echo after', sys.executable, code]

    def stopped_by(self, code, **limits):
        module = load_controls()
        try:
            module.output_of(self.child(code), dict(os.environ), **limits)
        except (module.TooMuchMemory, subprocess.TimeoutExpired) as stopped:
            return type(stopped).__name__

    def test_what_both_streams_say_comes_back(self):
        code = "import sys; print('said'); print('warned', file=sys.stderr)"
        log = load_controls().output_of(self.child(code), dict(os.environ))
        self.assertEqual(log, "said\nafter\nwarned\n")

    def test_a_program_that_fills_the_memory_is_stopped(self):
        code = "import time; held = b'x' * (200 << 20); time.sleep(60)"
        self.assertEqual(self.stopped_by(code, most_memory=100 << 20, most_seconds=30), "TooMuchMemory")

    def test_a_program_that_takes_too_long_is_stopped_with_what_it_started(self):
        with tempfile.TemporaryDirectory() as work:
            ended = Path(work, "ended")
            code = "import time; time.sleep(20); open(%r, 'w')" % str(ended)
            self.assertEqual(self.stopped_by(code, most_seconds=2), "TimeoutExpired")
            # A child that lives on holds the pipes open, so output_of comes back only after it.
            self.assertFalse(ended.exists())

    def test_the_control_that_ran_away_is_named_and_its_change_undone(self):
        module = load_controls()

        def fills(command, env):
            raise module.TooMuchMemory()

        module.output_of = fills
        with tempfile.TemporaryDirectory() as work:
            source = Path(work, "a.rs")
            source.write_text("let a = 1;")
            said = module.run(("ui", "a.rs", "a = 1", "a = 2", "a_test"), work, "/clean")
            self.assertEqual(source.read_text(), "let a = 1;")
        self.assertEqual(said, "errored: a program of the tests took more than 3 GB of memory")


if __name__ == "__main__":
    unittest.main()
