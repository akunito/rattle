#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""real_compiler.py COMPILER OUT [MODULE...]: the tests of this folder that need the real compiler.

The tests of cargo-rattle mostly use a stand-in for the compiler. A few classes build and run real
programs, and are skipped unless $RATTLE_COMPILER names a compiler package. This makes such a package
in OUT (COMPILER as `rattle`, and `std/`: the standard library of this checkout, built with it and not
proved) and runs those classes of each MODULE. A test that is skipped here fails the run, and so does a
module that has none: the point is that they ran.

.github/workflows/rattle-programs.yml runs it with the compiler that bootstrap.yml built.
"""

import importlib
import os
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
LIBRARY = HERE.parents[2] / "rattle" / "library"
# The crates of the standard library, each after the ones that it uses, as their BUILD.bazel files say.
USES = {
    "core": [],
    "os": ["core"],
    "access": ["core", "os"],
    "global": ["core"],
    "alloc": ["core", "global"],
    "heap": ["core", "os", "access", "alloc"],
    "std": ["core", "os", "access", "heap", "global", "alloc"],
}
MODULES = [
    "test_doc_tests", "test_bench", "test_fuzz", "test_coverage", "test_build", "test_package_targets",
    "test_workspace_build", "test_crate_type",
]
CLASSES = ("WithTheRealCompiler", "RealCompiler")


def build_package(compiler, folder):
    """A compiler package in `folder`: `rattle`, and `std/` with the five files of each crate."""
    std = folder / "std"
    std.mkdir(parents=True)
    rattle = folder / "rattle"
    shutil.copy(compiler, rattle)

    def step(name, crate, output, *words):
        subprocess.run([rattle, name, "--library-crates", "core,os,access,heap,global,alloc,std",
                        "--crate-name", crate, "--output", std / (crate + output), *words], check=True)

    exports = []
    for crate, uses in USES.items():
        root = LIBRARY / crate / "src" / "lib.rt"
        below = []
        for name in uses:
            below += ["--interface", std / (name + ".rti"), "--codegen-interface", std / (name + ".rtc")]
        step("interface", crate, ".rti", "--codegen-output", std / (crate + ".rtc"), *below, root)
        step("bodies", crate, ".rtb", *below, root)
        step("export", crate, ".rtg", std / (crate + ".rtb"))
        step("object", crate, ".rts", std / (crate + ".rtb"), *exports)
        exports.append(std / (crate + ".rtg"))


def load(names):
    """The tests of the classes in CLASSES of each module; a module without one is an error."""
    suite = unittest.TestSuite()
    for name in names:
        module = importlib.import_module(name)
        found = [getattr(module, c) for c in CLASSES if hasattr(module, c)]
        if not found:
            sys.exit("%s has no test that needs the real compiler" % name)
        for case in found:
            suite.addTests(unittest.defaultTestLoader.loadTestsFromTestCase(case))
    return suite


def ran_all(result):
    return result.wasSuccessful() and result.testsRun > 0 and not result.skipped


def main(argv):
    if len(argv) < 2:
        sys.exit("usage: real_compiler.py COMPILER OUT [MODULE...]")
    package = Path(argv[1]).resolve() / "package"
    build_package(Path(argv[0]).resolve(), package)
    os.environ["RATTLE_COMPILER"] = str(package)  # the modules read it when they are imported
    sys.path.insert(0, str(HERE))
    result = unittest.TextTestRunner(verbosity=2, stream=sys.stdout).run(load(argv[2:] or MODULES))
    for test, why in result.skipped:
        print("SKIPPED, which is a failure here: %s (%s)" % (test, why))
    print("real compiler: %d run, %d failed, %d skipped" % (
        result.testsRun, len(result.failures) + len(result.errors), len(result.skipped)))
    return 0 if ran_all(result) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
