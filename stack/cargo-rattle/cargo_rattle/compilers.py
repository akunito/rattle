# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Finding the `rattle` compiler and the C compiler, and what a given compiler can do.

Owns: the order of the places that are looked in, and the refusal when there is none.
Never: installing or choosing toolchains (toolchain), or compiling (building).
"""

import os
import re
import sys
from pathlib import Path

from . import safe_files, system_programs, toolchain

_DOC_LIBRARIES = ("core", "os", "access", "heap", "global", "alloc", "std")  # the standard library
RELEASES = "https://github.com/openrattleorg/rattle/releases"
NOT_PROVED = "note: nothing was proved, so the program comes with no guarantee."
NOT_CHECKED = "note: nothing was proved: this read the code and checked its types, not its contracts."
# The compiler prints its own note about this on every build; ours says it once, so that one goes.
_COMPILER_NOTE = re.compile(r"^note: this build checks no proof\b")
_STD_NEEDED = ("core", "alloc", "std")  # the standard library crates that a library crate sees
_STD_PROGRAM = ("core", "std")  # and a program
_CRATE_NAME = re.compile(r"^[a-z][a-z0-9_]*\Z")
_BUILD_SECONDS = 3600  # a build that takes longer is a hang
# What the compiler says of a program that calls the C library (rattle/compiler/cli/src/messages.rt,
# `needs_image`; an -O3 build says the second one, from its whole-program step): such a program is
# linked through an image, which a C compiler makes. The function is in the first group.
_NEEDS_IMAGE = (
    re.compile(r"the program calls foreign code through `([^`\n]*)`, so it needs an `--image`"),
    re.compile(r"^error: `([^`\n]*)` calls a function that no object defines, and a proved "
               r"program has no foreign code$", re.M),
)
_C_COMPILERS = ("cc", "gcc", "clang")  # looked for in this order, only in absolute folders of PATH
_BUILD_INTERRUPTED = 130  # 128 + SIGINT, what a shell reports for a command that Ctrl+C stopped


def compiler_names():
    """(executable, package folder, target) for the system that this runs on."""
    if system_programs.IS_WINDOWS:
        return "rattle.exe", "rattle-x86_64-windows", "x86_64-windows"
    return "rattle", "rattle-x86_64-linux", "x86_64-linux"


class Compiler:
    """A compiler package: `exe` is the compiler, `std` the folder of the standard library."""

    def __init__(self, exe, std):
        # whole paths, since a step may run in another folder than the one that a user named them from
        self.exe, self.std = Path(exe).absolute(), Path(std).absolute()
        self.target = compiler_names()[2]

    @property
    def windows(self):
        return self.target == "x86_64-windows"

    def libraries(self):
        """The standard library's crates that this package has, in the order of the package."""
        return [lib for lib in _DOC_LIBRARIES if (self.std / (lib + ".rti")).is_file()]

    def identity(self):
        """What makes a build out of date when it changes: the compiler and its library."""
        parts = []
        for file in (self.exe, self.std / "std.rti"):
            try:
                info = file.stat()
                parts.append("%s %d %d" % (file, info.st_size, info.st_mtime_ns))
            except OSError:
                parts.append(str(file))
        return "\n".join(parts)


def _compiler_in(folder):
    """The Compiler that `folder` holds, or None."""
    exe = Path(folder) / compiler_names()[0]
    std = Path(os.environ.get("RATTLE_STD") or (Path(folder) / "std"))
    if exe.is_file() and (std / "std.rti").is_file():
        return Compiler(exe, std)
    return None


def _named_compiler(text, where):
    """The compiler that a --compiler option or $RATTLE_COMPILER names: its folder, or its program."""
    path = Path(text)
    folder = path.parent if path.is_file() else path
    found = _compiler_in(folder)
    if found is None:
        safe_files.die("%s names %s, which has no `%s` and no `std/std.rti` (the folder of a compiler package)"
                       % (where, folder, compiler_names()[0]))
    return found


def _with_unpacked(bases):
    """Each base, and the package folder in it, also when the zip was unpacked twice."""
    name = compiler_names()[1]
    seen = []
    for base in bases:
        for candidate in (base, base / name, base / name / name):
            if candidate not in seen:
                seen.append(candidate)
    return seen


def _package_folders():
    """Where an unpacked compiler package is looked for, besides the options: beside this
    script, then ~/.rattle, ~/Downloads and ~. Never the current folder or above it: whoever
    clones a stranger's project must not start a `rattle` that lies in it."""
    home = Path.home()
    return _with_unpacked([Path(__file__).resolve().parents[1], home / ".rattle",
                           home / "Downloads", home])


def compiler_nearby():
    """A compiler package in the current folder or three above it, which is named in a message
    and never started."""
    here = Path.cwd().resolve()
    for folder in _with_unpacked([here] + list(here.parents)[:3]):
        found = _compiler_in(folder)
        if found is not None:
            return found
    return None


def find_c_compiler():
    """The C compiler that links a program with libc: `cc`, `gcc` or `clang` in an absolute folder of
    PATH (the same search as the Rattle compiler's, so that a project cannot supply it), or None."""
    for name in _C_COMPILERS:
        found = system_programs.which_on_path(name, runnable=True)
        if found is not None:
            return found
    return None


def locate_compiler(option):
    """The Compiler to use: --compiler, +NAME, $RATTLE_COMPILER, the toolchain that
    rattle-toolchain.toml or `toolchain default` chooses, the `rattle` on PATH, then an unpacked
    package (see _package_folders). None if there is none."""
    if option:
        return _named_compiler(option, "--compiler")
    if toolchain._plus_toolchain is None and os.environ.get("RATTLE_COMPILER"):
        return _named_compiler(os.environ["RATTLE_COMPILER"], "$RATTLE_COMPILER")
    active = toolchain.active_toolchain(Path.cwd().resolve())
    if active is not None:
        return _named_compiler(str(active[1]), "the toolchain %s (%s)" % (active[0], active[2]))
    on_path = system_programs.which_on_path(compiler_names()[0])
    if on_path:
        found = _compiler_in(on_path.resolve().parent)  # a link into a package finds its std/
        if found is not None:
            return found
    for folder in _package_folders():
        found = _compiler_in(folder)
        if found is not None:
            return found
    return None


def _quote_argument(text):
    """`text` as one word of a command line, for a message."""
    if re.fullmatch(r"[A-Za-z0-9_./:\\@%+=,-]+", text):
        return text
    return '"%s"' % text if system_programs.IS_WINDOWS else "'%s'" % text.replace("'", "'\\''")


def compiler_or_die(option, use=""):
    """The Compiler that `locate_compiler` finds. `use` says in the refusal what needs one."""
    found = locate_compiler(option)
    if found is None:
        near = compiler_nearby()
        if near is not None:
            safe_files.die("no Rattle compiler found%s, and a package in %s is not started on its own, since a "
                           "project must not supply its own compiler: if you trust it, run again with "
                           "--compiler %s" % (use, near.exe.parent, _quote_argument(str(near.exe.parent))))
        name = compiler_names()[1] + (".zip" if system_programs.IS_WINDOWS else ".tar.gz")
        safe_files.die("no Rattle compiler found%s: download %s from %s, unpack it, and name its folder "
                       "with --compiler or $RATTLE_COMPILER (or leave it in ~/Downloads or ~/.rattle)%s"
                       % (use, name, RELEASES, "" if sys.platform in ("linux", "win32") else
                          "; there is none for this system yet, only for Linux and Windows on x86-64"))
    return found


def compiler_for_programs(option, use):
    """The compiler that builds doc tests, benchmarks and fuzz targets: the one that `build` takes."""
    compiler = compiler_or_die(option, use)
    if compiler.windows:
        safe_files.die("doc tests, benchmarks and fuzz targets are not built on Windows yet, only on Linux")
    return compiler
