# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""build.py [--jobs N] COMPILER LINKER REPOSITORY OUT [CRATE...]: builds the crates of stack/ for Windows with the Rattle compiler, and
of each one its tests and its program (src/main.rs). Without a CRATE it builds all of them.

COMPILER is a `rattle` and LINKER the program `link_windows`, both for the machine that this runs on. OUT/std gets the standard library
for Windows. OUT/run is what run.py needs on a Windows machine: NAME_tests.exe with the list of its tests, NAME_main.exe,
built.json, which says for each crate what was built and the first error of what was not, and known_everywhere.txt, the lists of
rattle.sh in the form of known.txt. OUT/log has the output of every step.

It is ../../../../stack/rattle.sh for another target, with the same crates in the same order (the list in stack/test.sh) and the same
harness (bazel/harness). Nothing is proved, and only the baseline generator is used: nothing else is there for Windows.
"""
import argparse, concurrent.futures, json, re, subprocess, sys
from pathlib import Path

STD = ["core", "os", "access", "heap", "global", "alloc", "std"]


def arguments():
    parser = argparse.ArgumentParser()
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("linker", type=Path)
    parser.add_argument("repository", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("crates", nargs="*")
    return parser.parse_args()


def listed_crates(stack):
    """{name: (folder, [dependency])} in build order, from the CRATES of test.sh."""
    text = (stack / "test.sh").read_text(encoding="utf-8")
    block = re.search(r"^CRATES=\(\n(.*?)^\)", text, re.M | re.S)
    crates = {}
    for entry in re.findall(r'"([^"]*)"', block.group(1)):
        folder, name, below = entry.replace(" ", "").split(":")
        crates[name] = (folder, [it for it in below.split(",") if it])
    return crates


def known_everywhere(stack):
    """What rattle.sh lists as not working with Rattle on any system, as lines of known.txt."""
    text = (stack / "rattle.sh").read_text(encoding="utf-8")
    lines = []
    arrays = {"KNOWN_LIBRARY": " library", "KNOWN_TESTS_DO_NOT_BUILD": " tests", "KNOWN_PROGRAM": " program", "KNOWN_TEST_FAILS": ""}
    for array, what in arrays.items():
        # An empty one is `NAME=()`, on one line.
        block = re.search(rf"^{array}=\((\)|\n.*?^\))", text, re.M | re.S)
        for entry in re.findall(r'^  "(.*)"$', block.group(1), re.M):
            name, _, why = entry.partition("|")
            lines.append(f"{name}{what}|{why}\n")
    return "".join(lines)


class Build:
    def __init__(self, options):
        self.compiler, self.linker = options.compiler.resolve(), options.linker.resolve()
        self.rattle = options.repository.resolve() / "rattle"
        self.stack = options.repository.resolve() / "stack"
        self.out = options.out.resolve()
        self.crates = listed_crates(self.stack)
        for folder in ("std", "lib", "tests", "programs", "log", "run"):
            (self.out / folder).mkdir(parents=True, exist_ok=True)

    def run(self, log, words):
        """Whether it succeeds. Its output is added to the log."""
        done = subprocess.run([str(it) for it in words], capture_output=True, text=True, encoding="utf-8", errors="replace")
        with open(self.out / "log" / log, "a", encoding="utf-8") as file:
            file.write(f"$ {' '.join(map(str, words))}\n{done.stdout}{done.stderr}")
        return done.returncode == 0

    def error(self, log):
        lines = (self.out / "log" / log).read_text(encoding="utf-8").splitlines()
        return next((it for it in lines if it.startswith("error")), lines[-1])[:300]

    def common(self, name):
        return ["--library-crates", ",".join(STD), "--crate-name", name, "--target", "x86_64-windows"]

    def compile(self, name, root, where, interfaces, log, extra=()):
        """One crate into `where`, given the folder and name of each crate that it uses."""
        options = [*self.common(name), *extra]
        used = []
        for folder, crate in interfaces:
            used += ["--interface", folder / f"{crate}.rti", "--codegen-interface", folder / f"{crate}.rtc"]
        return self.run(log, [self.compiler, "interface", *options, "--output", where / f"{name}.rti",
                              "--codegen-output", where / f"{name}.rtc", *used, root]) and \
            self.run(log, [self.compiler, "object", *options, "--baseline", "--output", where / f"{name}.rto", *used, root])

    def standard_library(self):
        for name in STD:
            build_file = (self.rattle / "library" / name / "BUILD.bazel").read_text(encoding="utf-8")
            below = set(re.findall(r'"//library/([a-z]+)"', build_file)) | {"core"}
            uses = [(self.out / "std", it) for it in STD if it in below and it != name]
            if not self.compile(name, self.rattle / "library" / name / "src/lib.rt", self.out / "std", uses, "std.log"):
                sys.exit(f"build.py: the standard library's crate {name} does not build: {self.error('std.log')}")

    def below(self, name):
        """The crates that it needs, each after those it needs itself."""
        order = []
        for dependency in self.crates[name][1]:
            order += [it for it in [*self.below(dependency), dependency] if it not in order]
        return order

    def uses(self, names, tested=None):
        library = [(self.out / "std", it) for it in ("core", "alloc", "std")]
        return library + [(self.out / ("tests" if it == tested else "lib"), it) for it in names]

    def library(self, name, state):
        folder, below = self.crates[name]
        missing = [it for it in below if state[it]["library"] != "ok"]
        if missing:
            return f"not built, since {missing[0]} is not"
        log = f"{name}.library.log"
        root = self.stack / folder / "src/lib.rs"
        return "ok" if self.compile(name, root, self.out / "lib", self.uses(below), log) else self.error(log)

    def program(self, name, root, direct, tested=None):
        """A program that uses the crates `direct`, as OUT/run/NAME.exe."""
        log = f"{name}.log"
        if not self.compile(name, root, self.out / "programs", self.uses(direct, tested), log):
            return self.error(log)
        crates = []
        for crate in direct:
            crates += [it for it in [*self.below(crate), crate] if it not in crates]
        objects = [self.out / "std" / f"{it}.rto" for it in STD]
        objects += [self.out / ("tests" if it == tested else "lib") / f"{it}.rto" for it in crates]
        linked = self.run(log, [self.linker, "link", "--unproved", *self.common(name), "--output", self.out / "run" / f"{name}.exe",
                                *objects, self.out / "programs" / f"{name}.rto"])
        return "ok" if linked else self.error(log)

    def programs(self, name):
        """What became of the crate's program and of its tests."""
        folder, below = self.crates[name]
        state, source, log = {}, self.stack / folder / "src", f"{name}.tests.log"
        if (source / "main.rs").exists():
            state["program"] = self.program(f"{name}_main", source / "main.rs", [name, *below])
        if not self.compile(name, source / "lib.rs", self.out / "tests", self.uses(below), log, ["--tests"]):
            return {**state, "tests": self.error(log)}
        used = []
        for where, crate in self.uses(below):
            used += ["--interface", where / f"{crate}.rti", "--codegen-interface", where / f"{crate}.rtc"]
        if not self.run(log, [self.compiler, "test-list", *self.common(name), "--tests", "--output", self.out / "run" / f"{name}.list",
                              *used, source / "lib.rs"]):
            error = self.error(log)
            return state if error.endswith("has no tests") else {**state, "tests": error}
        harness = self.rattle / "bazel/harness/plain.rt"
        return {**state, "tests": self.program(f"{name}_tests", harness, [name], name)}


def main():
    options = arguments()
    build = Build(options)
    named = {folder: name for name, (folder, _) in build.crates.items()}
    unknown = [it for it in options.crates if it not in named]
    if unknown:
        sys.exit(f"build.py: stack/test.sh has no crate {unknown[0]}")
    chosen = [named[it] for it in options.crates] or list(build.crates)
    needed = {it for name in chosen for it in [*build.below(name), name]}

    build.standard_library()
    state = {}
    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        waiting, going = [it for it in build.crates if it in needed], {}
        while waiting or going:
            for name in [it for it in waiting if all(below in state for below in build.crates[it][1])]:
                waiting.remove(name)
                going[pool.submit(build.library, name, state)] = name
            for done in concurrent.futures.wait(going, return_when=concurrent.futures.FIRST_COMPLETED)[0]:
                state[going.pop(done)] = {"library": done.result()}
        built = [it for it in chosen if state[it]["library"] == "ok"]
        for name, more in zip(built, pool.map(build.programs, built)):
            state[name].update(more)

    result = {name: {"folder": build.crates[name][0], **state[name]} for name in build.crates if name in chosen}
    (build.out / "run" / "built.json").write_text(json.dumps(result, indent=1) + "\n", encoding="utf-8")
    (build.out / "run" / "known_everywhere.txt").write_text(known_everywhere(build.stack), encoding="utf-8")
    for name, it in result.items():
        print(f"{name}: " + ", ".join(f"{what} {it[what]}" for what in ("library", "program", "tests") if what in it))


main()
