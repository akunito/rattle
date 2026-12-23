#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Runs programs whose functions C calls, on arm64-macos or aarch64-linux.

    run_tests.py [--compiler PATH] [--target aarch64-linux --runner COMMAND] [FOLDER]...

Each folder has C files, which become a shared library, and src/main.rt, which has to end with 0. Without folders, it
takes this one and those of tests/ffi that need only what is done for ARM64: C calls through a pointer. A function that
C calls by its name isn't exported yet.

COMMAND runs a shell on an ARM64 Linux machine that has glibc and a C compiler: it is given `/bin/sh -c SCRIPT` and gets
the files as a tar archive on its input. Colima's virtual machine has both:

    --runner "colima ssh -p PROFILE --"
"""
from pathlib import Path
import argparse
import io
import shlex
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
RATTLE = HERE.parents[3]
FFI = RATTLE / "tests" / "ffi"
FOLDERS = [HERE, *(FFI / it for it in ("callbacks", "late_return", "two_words", "values"))]
# What macOS lacks that a test uses.
ONLY_LINUX = {
    FFI / "late_return": "unnamed semaphores",
    FFI / "values": "a variadic function that takes its arguments as others do",
}

CRATES = {
    "core": "",
    "os": ",core",
    "global": ",core",
    "access": ",core,os",
    "alloc": ",core,global",
    "heap": ",core,os,access,alloc",
    "std": ",core,os,access,heap,global,alloc",
}
LEVELS = {
    "baseline": ["--baseline"],
    "O3": ["-O3"],
    "whole program": ["-O3", "--whole-program", "--no-fallback"],
    "incremental": ["--incremental"],
}
SECONDS = 300
# macOS declares ucontext's functions only for a program that asks for old interfaces.
C_FLAGS = ["-O2", "-shared", "-fPIC", "-pthread", "-D_XOPEN_SOURCE=700", "-D_DARWIN_C_SOURCE", "-D_GNU_SOURCE", "-w"]


def build(compiler, target, folder, flags, image, output):
    sources = [f"{name}={RATTLE}/library/{name}/src/lib.rt{uses}" for name, uses in CRATES.items()]
    subprocess.run(
        [compiler, "build", "--unproved", "--target", target, *flags, "--crate-name", "app", "--output", output,
         "--image", image, "--threads", "3", "--library-crates", ",".join(CRATES), *sources,
         f"app={folder}/src/main.rt,core,access,os,std"],
        check=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, timeout=SECONDS)


def run_here(scratch, folder):
    """Each program's status."""
    # The programs look for libc's functions in this library too.
    subprocess.run(["cc", *C_FLAGS, "-Wl,-reexport-lSystem", "-install_name", "@loader_path/libcallers.dylib",
                    "-o", scratch / "libcallers.dylib", *sorted(folder.glob("*.c"))], check=True)
    return [subprocess.run([scratch / str(it)], timeout=SECONDS).returncode for it in range(len(LEVELS))]


def run_there(runner, scratch, folder):
    sent = io.BytesIO()
    with tarfile.open(fileobj=sent, mode="w") as archive:
        for file in [*sorted(folder.glob("*.c")), *(scratch / str(it) for it in range(len(LEVELS)))]:
            archive.add(file, file.name)
    script = f"""set -e
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
cd "$scratch"
tar -xf -
cc {shlex.join(C_FLAGS)} -o libcallers.so *.c
for program in {" ".join(str(it) for it in range(len(LEVELS)))}; do
    status=0
    timeout -s KILL {SECONDS} ./$program < /dev/null >&2 || status=$?
    echo $status
done
"""
    run = subprocess.run([*runner, "/bin/sh", "-c", script], input=sent.getvalue(), stdout=subprocess.PIPE, check=True,
                         timeout=SECONDS * (len(LEVELS) + 1))
    return [int(it) for it in run.stdout.split()]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--compiler", type=Path, default=RATTLE.parent / "build" / "rattle")
    parser.add_argument("--target", choices=["arm64-macos", "aarch64-linux"], default="arm64-macos")
    parser.add_argument("--runner", type=shlex.split)
    parser.add_argument("folders", nargs="*", type=Path, default=FOLDERS)
    arguments = parser.parse_args()
    is_linux = arguments.target == "aarch64-linux"
    if is_linux and not arguments.runner:
        parser.error("aarch64-linux needs --runner")
    image = "./libcallers.so" if is_linux else "@loader_path/libcallers.dylib"

    failures = 0
    for folder in arguments.folders:
        folder = folder.resolve()
        if folder in ONLY_LINUX and not is_linux:
            print(f"{folder.relative_to(RATTLE)}: skipped, macOS lacks {ONLY_LINUX[folder]}", flush=True)
            continue
        with tempfile.TemporaryDirectory() as scratch:
            scratch = Path(scratch)
            for number, flags in enumerate(LEVELS.values()):
                build(arguments.compiler.resolve(), arguments.target, folder, flags, image, scratch / str(number))
            found = run_there(arguments.runner, scratch, folder) if is_linux else run_here(scratch, folder)
        for level, status in zip(LEVELS, found, strict=True):
            failures += status != 0
            print(f"{folder.relative_to(RATTLE)} {level}: {'OK' if status == 0 else f'ended with {status}'}", flush=True)
    sys.exit(failures != 0)


if __name__ == "__main__":
    main()
