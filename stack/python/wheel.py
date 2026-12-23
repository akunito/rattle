#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""wheel.py FOLDER [--out DIR] [--include DIR] [--compiler DIR]: a Python wheel of a Rattle crate.

FOLDER has a `pyproject.toml` whose [tool.rattle] names the crate of `Rattle.json` ("staticlib" in its
`crate-type`), the module, and the C file that binds the two through CPython's stable ABI. This builds the
crate with `cargo rattle build --release`, compiles the C file, links both into MODULE.abi3.so, and writes
a wheel that `pip install --no-index` takes. The same input and tools give the same bytes.

It proves nothing, and it prints and puts into the wheel what stays trusted (RFC 0075). README.md has more.
"""

import argparse
import base64
import hashlib
import os
import re
import subprocess
import sys
import sysconfig
import tempfile
import zipfile
from pathlib import Path

try:
    import tomllib
except ImportError:
    sys.exit("error: wheel.py needs Python 3.11 or later")

HERE = Path(__file__).resolve().parent
CARGO_RATTLE = HERE.parent / "cargo-rattle" / "cargo-rattle"
# The first stable ABI with the buffer protocol. The binding is compiled for it, so an older one can't load it.
ABI, TAG = "0x030B0000", "cp311-abi3-linux_x86_64"
MACHINE_X86_64 = 62

TRUSTED = """\
What this wheel relies on

The wheel tool runs no proof. Where the crate's contracts were proved, they were proved of its Rattle code as
MIR. These are trusted, not proved:

- T1: the C binding, which is the only code that sees Python objects.
- T2: CPython, its import machinery, and the objects that lend their buffers.
- T3: Rattle's code generator as far as no theorem covers this build, and the C compiler and linker.
- T4: the hypotheses H1 to H8.

The hypotheses:

- H1: the interpreter runs on Linux on x86-64-v3, and the extension is what the build produced.
- H2: the C binding is correct.
- H3: no signal handler, atexit hook or other thread calls into Rattle against its rules, or unwinds or jumps
  past a Rattle frame.
- H4: while a call runs, no other thread writes a buffer that it borrowed. The GIL keeps Python code from that,
  but not C code that released it. Free-threaded builds of Python are not supported.
- H5: the float mode is the default while Rattle runs. The binding sets it and puts the old one back.
- H6: the process has the stack, the threads and the system calls that the runtime needs.
- H7: no other copy of the Rattle runtime in the process shares its allocator or state.
- H8: the module stays loaded as long as the process runs (it is linked with -z nodelete).
"""


class Refusal(Exception):
    pass


def run(command, **more):
    """The one place that starts another program. Tests replace it."""
    try:
        return subprocess.run([str(c) for c in command], **more).returncode
    except OSError as problem:
        raise Refusal("%s could not be started: %s" % (command[0], problem))


def text(table, key, where, pattern=None):
    value = table.get(key)
    if not isinstance(value, str) or not value or "\n" in value or "\r" in value:
        raise Refusal("pyproject.toml: %s needs `%s`, one line of text" % (where, key))
    if pattern and not re.fullmatch(pattern, value):
        raise Refusal("pyproject.toml: `%s` of %s can't be %r" % (key, where, value))
    return value


class Project:
    def __init__(self, folder):
        self.folder = folder
        try:
            data = tomllib.loads((folder / "pyproject.toml").read_text(encoding="utf-8"))
        except (OSError, ValueError) as problem:
            raise Refusal("pyproject.toml can't be read: %s" % problem)
        project, rattle = data.get("project"), data.get("tool", {}).get("rattle")
        for table, name in ((project, "[project]"), (rattle, "[tool.rattle]")):
            if not isinstance(table, dict):
                raise Refusal("pyproject.toml has no %s" % name)
        # What this doesn't write into the wheel is refused, not dropped.
        known = {"name", "version", "description", "readme", "requires-python", "license"}
        for key in sorted(set(project) - known):
            raise Refusal("pyproject.toml: `%s` of [project] isn't supported here" % key)
        for key in sorted(set(rattle) - {"crate", "module", "binding"}):
            raise Refusal("pyproject.toml: `%s` of [tool.rattle] isn't known" % key)
        self.name = text(project, "name", "[project]", r"[A-Za-z0-9]([A-Za-z0-9._-]*[A-Za-z0-9])?")
        self.version = text(project, "version", "[project]", r"[0-9]+(\.[0-9]+)*((a|b|rc)[0-9]+)?")
        self.fields = [("Metadata-Version", "2.1"), ("Name", self.name), ("Version", self.version)]
        for key, field in (("description", "Summary"), ("license", "License")):
            if key in project:
                self.fields.append((field, text(project, key, "[project]")))
        python = project.get("requires-python", ">=3.11")
        lowest = re.fullmatch(r">=3\.([0-9]+)", python) if isinstance(python, str) else None
        if not lowest or int(lowest[1]) < 11:
            raise Refusal("pyproject.toml: `requires-python` has to be \">=3.11\" or a later \">=3.N\"")
        self.fields += [("Requires-Python", python), ("Description-Content-Type", "text/markdown")]
        self.readme = self.read(text(project, "readme", "[project]")) if "readme" in project else ""
        self.crate = text(rattle, "crate", "[tool.rattle]", r"[A-Za-z_][A-Za-z0-9_]*")
        self.module = text(rattle, "module", "[tool.rattle]", r"[A-Za-z_][A-Za-z0-9_]*")
        self.binding = folder / text(rattle, "binding", "[tool.rattle]")
        if not self.binding.is_file():
            raise Refusal("there is no %s" % self.binding)
        self.stem = "%s-%s" % (re.sub(r"[-_.]+", "_", self.name).lower(), self.version)

    def read(self, name):
        try:
            return (self.folder / name).read_text(encoding="utf-8")
        except (OSError, ValueError) as problem:
            raise Refusal("%s can't be read: %s" % (name, problem))

    def metadata(self):
        head = "".join("%s: %s\n" % pair for pair in self.fields)
        return head + "\n" + (self.readme.rstrip() + "\n\n## " if self.readme else "## ") + TRUSTED


def build_library(project, compiler):
    """The crate as libCRATE.a."""
    command = [sys.executable, CARGO_RATTLE, "build", "--release"]
    if compiler:
        command += ["--compiler", compiler]
    if run(command, cwd=project.folder) != 0:
        raise Refusal("the crate `%s` was not built" % project.crate)
    library = project.folder / "target" / "release" / ("lib%s.a" % project.crate)
    if not library.is_file():
        raise Refusal("there is no %s: the crate needs \"staticlib\" in its `crate-type`" % library)
    return library


def link(project, library, include, work):
    """MODULE.abi3.so: the binding and the library, with nothing exported but the module's start."""
    if not (Path(include) / "Python.h").is_file():
        raise Refusal("there is no Python.h in %s: install Python's headers, or name them with --include" % include)
    (work / "exports.map").write_text("{\n  global:\n    PyInit_%s;\n  local: *;\n};\n" % project.module,
                                      encoding="utf-8")
    out = work / (project.module + ".abi3.so")
    command = [os.environ.get("CC") or "cc", "-shared", "-fPIC", "-O2", "-std=c11", "-Wall", "-Wextra", "-Werror",
               "-DPy_LIMITED_API=" + ABI, "-I" + str(include), "-o", out, project.binding, library,
               "-Wl,-z,nodelete", "-Wl,-z,relro", "-Wl,-z,now", "-Wl,--version-script=exports.map"]
    if run(command, cwd=work) != 0:
        raise Refusal("the binding was not compiled and linked")
    data = out.read_bytes()
    if data[:6] != b"\x7fELF\x02\x01" or int.from_bytes(data[18:20], "little") != MACHINE_X86_64:
        raise Refusal("the C compiler made no x86-64 Linux file, and a wheel for %s needs one" % TAG)
    return data


def write_wheel(project, extension, folder):
    info = project.stem + ".dist-info/"
    files = [(project.module + ".abi3.so", extension, 0o755),
             (info + "METADATA", project.metadata().encode("utf-8"), 0o644),
             (info + "WHEEL", ("Wheel-Version: 1.0\nGenerator: openrattle-wheel\nRoot-Is-Purelib: false\nTag: %s\n"
                               % TAG).encode("utf-8"), 0o644)]
    record = ""
    for name, data, _ in files:
        digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode("ascii")
        record += "%s,sha256=%s,%d\n" % (name, digest, len(data))
    record += info + "RECORD,,\n"
    files.append((info + "RECORD", record.encode("utf-8"), 0o644))
    folder.mkdir(parents=True, exist_ok=True)
    wheel = folder / ("%s-%s.whl" % (project.stem, TAG))
    fresh = wheel.with_name("." + wheel.name + ".new")
    try:
        with zipfile.ZipFile(fresh, "w", zipfile.ZIP_DEFLATED) as archive:
            for name, data, mode in files:
                entry = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                entry.create_system, entry.external_attr = 3, (0o100000 | mode) << 16
                entry.compress_type = zipfile.ZIP_DEFLATED
                archive.writestr(entry, data)
        os.replace(fresh, wheel)
    finally:
        fresh.unlink(missing_ok=True)
    return wheel


def main(argv):
    parser = argparse.ArgumentParser(prog="wheel.py", description="Makes a Python wheel of a Rattle crate.")
    parser.add_argument("folder", type=Path)
    parser.add_argument("--out", type=Path, help="where the wheel goes (FOLDER/target/wheels)")
    parser.add_argument("--include", type=Path, default=Path(sysconfig.get_path("include")),
                        help="the folder of Python.h (this Python's)")
    parser.add_argument("--compiler", type=Path, help="passed to cargo rattle build")
    options = parser.parse_args(argv)
    try:
        folder = options.folder.resolve()
        project = Project(folder)
        library = build_library(project, options.compiler and options.compiler.resolve())
        with tempfile.TemporaryDirectory() as work:
            extension = link(project, library, options.include.resolve(), Path(work).resolve())
        wheel = write_wheel(project, extension, options.out or folder / "target" / "wheels")
    except Refusal as problem:
        print("error: %s" % problem, file=sys.stderr)
        return 1
    print(TRUSTED, file=sys.stderr)
    print(wheel)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
