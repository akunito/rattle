# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle build`, `check` and `run`: a package without Bazel.

Owns: starting the compiler, what is up to date, and target/.
Never: finding the compiler (compilers), or tests (test_command).
"""

import argparse
import hashlib
import hmac
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from . import (
    compilers,
    elf_symbols,
    marked_copy,
    projects,
    safe_files,
    system_programs,
    terminal,
    unit_tests,
    workspace,
)

# new, init, build, run, check, clean: from a downloaded compiler to a running program.
#
# This half needs no Bazel and no checkout of this repository. The compiler is a package that
# anyone can download: a folder with `rattle` (`rattle.exe` on Windows) and `std/`, the standard
# library already compiled (rattle/bootstrap/release.sh makes them). A project is a folder with a
# `Rattle.json` that `pack` already reads: `name`, `version` and `crates`, each crate with its
# `path` and its `deps` (the standard library's crates by name, and the crates of the package, or of
# the packages in `packages`, by name). A crate with `src/main.rt` (or `.rs`) is a program, one with
# `src/lib.rt` a library.
#
# Every build is `rattle build --unproved`: no contract is checked, because these packages hold no
# proofs of the standard library. `build` says so after each build. Where the output goes: `target/`
# beside `Rattle.json`, which `clean` removes. Nothing here uses a shell.


def run_compiler(command, cwd):
    """Run the compiler: (status, stdout, stderr). Ctrl+C stops it, and then this raises
    KeyboardInterrupt. Nothing goes through a shell."""
    try:
        proc = subprocess.Popen(command, cwd=str(cwd), stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    except OSError as e:
        safe_files.die("could not start the compiler %s: %s" % (command[0], e))
    try:
        out, err = proc.communicate(timeout=compilers._BUILD_SECONDS)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.communicate()
        safe_files.die("the compiler took more than %d seconds" % compilers._BUILD_SECONDS)
    except BaseException:  # Ctrl+C: the compiler has been sent it as well; make sure it ends
        proc.kill()
        proc.wait()
        raise
    return (proc.returncode, out.decode("utf-8", "replace"), err.decode("utf-8", "replace"))


def _rel(path, base):
    """`path` as text, from `base` when it is below it (the compiler runs in `base`)."""
    try:
        return Path(path).relative_to(base).as_posix()
    except ValueError:
        return str(path)


def _build_secret():
    """32 random bytes in ~/.rattle/build-key, made by the first build, or None if they cannot be
    kept. `target` can come with a project; a record in it counts only with this key in it."""
    try:
        file = Path.home() / ".rattle" / "build-key"
        if not file.is_file() or file.stat().st_size != 32:
            file.parent.mkdir(parents=True, exist_ok=True)
            handle, temp = tempfile.mkstemp(dir=str(file.parent), prefix=".build-key.", suffix=".tmp")
            try:  # mkstemp makes a file that only its owner reads
                with os.fdopen(handle, "wb") as f:
                    f.write(os.urandom(32))
                os.replace(temp, file)
            except BaseException:
                os.unlink(temp)
                raise
        secret = file.read_bytes()
    except (OSError, RuntimeError):
        return None
    return secret if len(secret) == 32 else None


class Build:
    """What one `build`, `run` or `check` knows: the project, the compiler and the options."""

    def __init__(self, args, mode):
        self.args, self.mode = args, mode
        self.quiet = getattr(args, "quiet", False)
        self.verbose = getattr(args, "verbose", False)
        self.release = getattr(args, "release", False)
        self.project = projects.load_project(args)
        self.compiler = compilers.compiler_or_die(getattr(args, "compiler", None))
        if self.release and self.compiler.windows:
            safe_files.die("--release is not available for Windows yet: the Windows compiler has only its "
                           "baseline code generator, and refuses -O3")
        self.profile = "release" if self.release else "debug"
        self.root, self.target = projects.target_root(self.project, args)
        self.out = safe_files.own_path(self.target / ("check" if mode == "check" else self.profile), self.root)
        self.started = time.monotonic()
        self.announced = []
        self.marked = set()  # the crates that have marks: see `Coverage`
        self.secret = _build_secret()

    # the options that every step of one build shares
    def libraries(self):
        return self.compiler.libraries()

    def target_flags(self):
        return ["--target", self.compiler.target] if self.compiler.windows else []

    def visible(self, crate):
        """The standard library crates that `crate` may name: its `deps` that are the library's
        and the usual ones (all of them on Windows, as the package's build.cmd gives them)."""
        usual = compilers._STD_PROGRAM if crate.kind == "bin" else compilers._STD_NEEDED
        wanted = list(self.libraries()) if self.compiler.windows else list(usual)
        wanted += [d for d in crate.deps if d in compilers._DOC_LIBRARIES and d not in wanted]
        return [lib for lib in wanted if lib in self.libraries()]

    def own_deps(self, crate):
        return [d for d in crate.deps if d in self.project.crates]

    def show(self, command):
        if self.verbose:
            print("     Running `%s`" % " ".join(command), file=sys.stderr)

    def compile(self, command):
        """Run one compiler command in the project's folder. Its messages are shown, but the note
        about proofs, which `NOT_PROVED` says once. True when it succeeded."""
        status, out, err = self.run(command)
        self.show_output(out, err)
        return status == 0

    def run(self, command, cwd=None):
        """Run one command and keep what it says: (status, stdout, stderr)."""
        self.show(command)
        return run_compiler(command, cwd or self.project.folder)

    def show_output(self, out, err):
        for text, stream in ((out, sys.stdout), (err, sys.stderr)):
            kept = [line for line in text.splitlines() if not compilers._COMPILER_NOTE.match(line)]
            if kept:
                print("\n".join(kept), file=stream)

    def path(self, path):
        return _rel(path, self.project.folder)

    def made(self, *names):
        """The path of a file that a build writes below `out`: never through a link."""
        return safe_files.own_file(self.out.joinpath(*names), self.root)

    def key_file(self, name):
        return self.made(".fingerprint", name)

    def seal(self, *parts):
        """What only a build of this user can write for these texts, or None without a key."""
        if self.secret is None:
            return None
        return hmac.new(self.secret, json.dumps(parts).encode("utf-8"), "sha256").hexdigest()

    def record(self, name, key, outputs):
        """The record of a finished step: its key and the bytes of all that it wrote."""
        return self.seal("made", name, key, [[p.name, safe_files.sha256_file(p)] for p in outputs])

    def is_fresh(self, name, key, outputs):
        """Whether an earlier build of this user made `outputs` from the same key, and they are
        unchanged. A `target` that someone else filled passes for nothing."""
        try:
            kept = self.key_file(name).read_bytes()
            made = self.record(name, key, outputs)
        except OSError:
            return False
        return made is not None and hmac.compare_digest(kept, made.encode("ascii"))

    def remember(self, name, key, outputs):
        made = self.record(name, key, outputs)
        if made is not None:
            safe_files.write_own(self.key_file(name), self.root, made)

    def key(self, order, extra):
        h = hashlib.sha256()
        for part in (self.compiler.identity(), self.profile, projects.source_digest(self.project, order),
                     json.dumps(extra)):
            h.update(part.encode("utf-8") + b"\0")
        return h.hexdigest()

    # one program, in one `rattle build`
    def build_program(self, crate):
        """Build the program `crate` and every crate below it. The program is made under a
        temporary name and moved into place when the compiler succeeds: a build that is stopped
        leaves no half of a file. Returns the program's path, or None for a failure."""
        order = projects.crate_order(self.project, [crate.name])
        suffix = ".exe" if self.compiler.windows else ""
        final = self.made(*crate.output[:-1], crate.output[-1] + suffix)
        part = self.made(".%s.part%s" % (crate.name, suffix))
        key = self.key(order, ["program", crate.name, self.path(crate.root)])
        if self.is_fresh(crate.name, key, [final]):
            return final
        final.parent.mkdir(parents=True, exist_ok=True)
        libraries = self.libraries()
        command = [str(self.compiler.exe), "build", "--unproved"]
        if self.compiler.windows:
            command += ["--baseline"] + self.target_flags()
        elif self.release:
            command += ["-O3"]
        if getattr(self.args, "jobs", None):
            command += ["--threads", str(self.args.jobs)]
        command += ["--crate-name", crate.name, "--output", self.path(part),
                    "--library-crates", ",".join(libraries)]
        command += ["%s=%s" % (lib, self.compiler.std / (lib + ".rti")) for lib in libraries]
        for name in order:
            member = self.project.crates[name]
            root = self.path(member.root)
            if "," in root:
                safe_files.die("the path %s has a comma, which the compiler reads as the end of a name" % root)
            command.append("%s=%s" % (name, ",".join([root] + self.visible(member)
                                                     + self.own_deps(member))))
        self.announce(order)
        foreign = self.known_foreign(crate, key)
        try:
            if foreign is None:
                status, out, err = self.run(command)
                found = next(filter(None, (m.search(err) for m in compilers._NEEDS_IMAGE)), None) \
                    if status != 0 else None
                if found is None:  # the usual way: nothing changes for a program with no foreign code
                    self.show_output(out, err)
                    if status != 0:
                        self.fail(crate)
                        return None
                else:
                    foreign = found.group(1).rpartition("::")[2]
            if foreign is not None:
                self.mark_foreign(crate, key, foreign)
                if not self.build_with_image(crate, order, part, foreign):
                    return None
            try:
                os.replace(part, final)
            except PermissionError:
                safe_files.die("cannot replace %s: is the program still running? Stop it and build again"
                               % self.path(final))
        finally:
            if part.exists():
                part.unlink()  # a stopped or failed build leaves no half of a program
        self.remember(crate.name, key, [final])
        return final

    # a program that calls the C library
    def foreign_marker(self, crate):
        return self.made(".fingerprint", crate.name + ".foreign")

    def known_foreign(self, crate, key):
        """The function through which an earlier build of this very source called foreign code, so
        that this build goes to the image route at once, or None."""
        try:
            first, _, function = self.foreign_marker(crate).read_text(encoding="utf-8").partition("\n")
        except (OSError, UnicodeDecodeError):
            return None
        sealed = self.seal("foreign", crate.name, key, function)
        return function if sealed is not None and hmac.compare_digest(
            first.encode("utf-8"), sealed.encode("ascii")) else None

    def mark_foreign(self, crate, key, function):
        sealed = self.seal("foreign", crate.name, key, function)
        if sealed is not None:
            safe_files.write_own(self.foreign_marker(crate), self.root, sealed + "\n" + function)

    def build_with_image(self, crate, order, part, function):
        """Link a program that calls foreign code, as the Bazel rules do: every crate's object (at -O3
        for --release), `imports` names the foreign functions, a C compiler links those with libc into
        an image, and `link --image` puts the program's code into it. Only libc is linked: no other C
        library, and no C source file of the project. True when `part` is written."""
        asked = "the program calls foreign code through `%s`" % function
        if self.compiler.windows:
            print("error: %s, so it needs an image, and `cargo rattle` makes none for Windows yet"
                  % asked, file=sys.stderr)
            return False
        cc = compilers.find_c_compiler()
        if cc is None:
            print("error: %s, so linking it needs a C compiler (`cc`, `gcc` or `clang`), and none "
                  "is in PATH\nhelp: install one (Debian and Ubuntu: `apt install gcc`; Fedora: "
                  "`dnf install gcc`; Alpine: `apk add gcc musl-dev`) and build again"
                  % asked, file=sys.stderr)
            return False
        terminal.say("Linking", "`%s` with libc through %s (%s)" % (crate.shown, cc.name, asked), self.quiet)
        if not self.steps(order, "object"):
            return False
        name, exe = crate.name, str(self.compiler.exe)
        objects = self.objects(order)
        if objects is None:
            return False
        common = self.link_options(crate)
        imports = self.made(".%s.imports.o" % name)
        image = self.made(".%s.image" % name)
        try:
            ok = self.compile([exe, "imports"] + common + ["--output", str(imports)] + objects)
            if ok:
                status, out, err = self.run([str(cc), "-o", str(image), str(imports), "-lc"], self.out)
                self.show_output(out, err)
                ok = status == 0
                if not ok:
                    print("error: %s could not link the foreign code of `%s` with libc\nhelp: only libc "
                          "is linked here; a program that needs another C library or C code of its "
                          "own cannot be built by `cargo rattle` yet" % (cc.name, name), file=sys.stderr)
            ok = ok and self.compile([exe, "link", "--unproved"] + common
                                     + ["--image", str(image), "--output", self.path(part)] + objects)
        finally:
            for file in (imports, image):
                if file.exists():
                    file.unlink()
        if not ok:
            self.fail(crate)
        return ok

    def objects(self, order):
        """The objects of these crates and of the standard library, or None if the package lacks one."""
        objects = [str(self.out / (n + ".rto")) for n in reversed(order)]
        objects += [str(self.compiler.std / (lib + ".rts")) for lib in self.libraries()]
        missing = [o for o in objects if not Path(o).is_file()]
        if missing:
            print("error: %s is missing from the compiler package" % missing[0], file=sys.stderr)
            return None
        return objects

    def link_options(self, crate):
        options = ["--library-crates", ",".join(self.libraries()), "--crate-name", crate.name]
        if getattr(self.args, "jobs", None):
            options += ["--threads", str(self.args.jobs)]
        return options

    def build_library(self, crate):
        """The crate for other crates, and what its `crate-type` asks for besides. True when it's all made."""
        if crate.crate_types != ("lib",):
            return self.build_for_c(crate)
        return self.steps(projects.crate_order(self.project, [crate.name]), "object")

    # a library that C links or loads
    def build_for_c(self, crate):
        """Write what `crate-type` asks for besides `lib`: `staticlib` is the compiler's `archive`, and
        `cdylib` is an image that the C compiler links as a shared object, with the crates' code put into
        it by `link --image`. Each file is made under a temporary name. True when all are written."""
        kinds = [k for k in crate.crate_types if k != "lib"]
        name, asked = crate.name, "`%s` has the `crate-type` %s" % (crate.name, ", ".join(kinds))
        if self.compiler.target != "x86_64-linux":
            print("error: %s, and the compiler makes a library for C only for x86-64 Linux yet, not "
                  "for %s" % (asked, self.compiler.target), file=sys.stderr)
            return False
        cc = compilers.find_c_compiler() if "cdylib" in kinds else None
        if "cdylib" in kinds and cc is None:
            print("error: %s, so linking it needs a C compiler (`cc`, `gcc` or `clang`), and none "
                  "is in PATH\nhelp: install one, or ask for \"staticlib\" alone, which needs none"
                  % asked, file=sys.stderr)
            return False
        order = projects.crate_order(self.project, [name])
        if not self.steps(order, "object"):
            return False
        objects = self.objects(order)
        if objects is None:
            return False
        final = {k: self.made("lib" + name + (".so" if k == "cdylib" else ".a")) for k in kinds}
        key = self.key(order, ["for C", name, kinds, str(cc)])
        if self.is_fresh(name + ".c", key, list(final.values())):
            return True
        exe, common = str(self.compiler.exe), self.link_options(crate)
        imports, script, image = (self.made(".%s.%s" % (name, end))
                                  for end in ("imports.o", "exports.map", "image"))
        parts = {k: self.made(".%s.part" % path.name) for k, path in final.items()}
        try:
            if not self.compile([exe, "imports"] + common + ["--output", str(imports)] + objects):
                self.fail(crate)
                return False
            exports = elf_symbols.exported_names(imports.read_bytes())
            if not exports:
                print("error: %s, and it exports nothing that C could call\nhelp: mark a function "
                      "`#[unsafe(no_mangle)] pub extern \"C\" fn`" % asked, file=sys.stderr)
                return False
            terminal.say("Linking", "`%s` for C (%s), with %d exported function%s"
                         % (name, ", ".join(p.name for p in final.values()), len(exports),
                            "" if len(exports) == 1 else "s"), self.quiet)
            ok = True
            if "cdylib" in kinds:
                safe_files.write_own(script, self.root, "{\n  global:\n%s  local: *;\n};\n"
                                     % "".join('    "%s";\n' % e for e in exports))
                # A thread runs Rattle code as it ends, so the library must not be unloaded.
                status, out, err = self.run(
                    [str(cc), "-shared", "-o", str(image), str(imports), "-Wl,-z,nodelete", "-Wl,-z,defs",
                     "-Wl,--version-script=%s" % script.name, "-lc"], self.out)
                self.show_output(out, err)
                ok = status == 0
                if not ok:
                    print("error: %s could not link the shared library of `%s` with libc\nhelp: only "
                          "libc is linked here; a library that needs another C library or C code of its "
                          "own cannot be a \"cdylib\" of `cargo rattle` yet" % (cc.name, name),
                          file=sys.stderr)
                ok = ok and self.compile([exe, "link", "--unproved"] + common + [
                    "--image", str(image), "--output", self.path(parts["cdylib"])] + objects)
            if ok and "staticlib" in kinds:
                ok = self.compile([exe, "archive", "--unproved"] + common
                                  + ["--output", self.path(parts["staticlib"])] + objects)
            if not ok:
                self.fail(crate)
                return False
            for kind, part in parts.items():
                os.replace(part, final[kind])
        finally:
            for file in (imports, script, image, *parts.values()):
                if file.exists():
                    file.unlink()
        self.remember(name + ".c", key, list(final.values()))
        return True

    # a library, or a check: the steps of the compiler, each crate after its dependencies
    def steps(self, order, upto):
        """Run `interface`, `bodies` and (for `upto` == "object") `object` for each crate.
        True when all succeeded."""
        for name in order:
            crate = self.project.crates[name]
            below = [n for n in projects.crate_order(self.project, [name]) if n != name]
            if not self.library(crate, name, crate.root, {n: n for n in below}, self.own_deps(crate),
                                [] if upto == "bodies" else [".rto"], self.key(below + [name], [upto, "steps"])):
                self.fail(crate)
                return False
        return True

    def interfaces(self, stems):
        """The options that name the interfaces of the standard library and of the files `stems`."""
        found = [str(self.compiler.std / lib) for lib in compilers._STD_NEEDED if lib in self.libraries()]
        found += [self.path(self.out / stem) for stem in stems]
        return [part for file in found
                for part in ("--interface", file + ".rti", "--codegen-interface", file + ".rtc")]

    def library(self, crate, stem, root, below, direct, objects, key, tests=()):
        """The steps for one crate, into files named `stem`. "below": {crate: its files' stem} of
        the crates below it, "direct": those that it names, "objects": the extension of its machine
        code, if that is wanted, "tests": `--tests` to keep its tests."""
        self.out.mkdir(parents=True, exist_ok=True)
        libs = self.libraries()
        std = self.compiler.std
        outs = {ext: self.made(stem + ext) for ext in [".rti", ".rtc", ".rtb", ".rtg"] + objects}
        if self.is_fresh(stem, key, list(outs.values())):
            return True
        if crate.name in self.project.crates:
            self.announce([crate.name])
        common = ["--library-crates", ",".join(libs), "--crate-name", crate.name] + self.target_flags()
        interfaces = self.interfaces([below[dep] for dep in direct])
        root = self.path(root)
        exe = str(self.compiler.exe)
        commands = [
            [exe, "interface"] + common + list(tests) + ["--output", self.path(outs[".rti"]),
                                                         "--codegen-output", self.path(outs[".rtc"])]
            + interfaces + [root],
            [exe, "bodies"] + common + list(tests) + ["--output", self.path(outs[".rtb"]),
                                                      "--export-output", self.path(outs[".rtg"])]
            + interfaces + [root]]
        if objects and self.compiler.windows:
            # the baseline generator, the only one for Windows, takes the crate's source
            commands.append([exe, "object", "--baseline"] + common
                            + ["--output", self.path(outs[objects[0]])] + interfaces + [root])
        elif objects:
            exports = [str(std / (lib + ".rtg")) for lib in libs]
            exports += [self.path(self.out / (n + ".rtg")) for n in below.values()]
            commands.append([exe, "object"] + common + (["-O3"] if self.release else [])
                            + ["--output", self.path(outs[objects[0]]), self.path(outs[".rtb"])] + exports)
        for command in commands:
            if not self.compile(command):
                return False
        self.remember(stem, key, list(outs.values()))
        return True

    # the tests of one crate, without Bazel: no verdict covers them
    def list_tests(self, crate):
        """[(id, name, how it has to end)] for each #[test] of `crate`, or None for a failure. How:
        "" for a test that returns, "ignored", or "panics" and maybe its message in hexadecimal."""
        if not self.below_tests(crate):
            return None
        self.announce([crate.name])
        out = self.made(crate.name + ".tests.txt")
        self.out.mkdir(parents=True, exist_ok=True)
        libs = self.libraries()
        command = [str(self.compiler.exe), "test-list", "--library-crates", ",".join(libs),
                   "--crate-name", crate.name, "--output", self.path(out)]
        status, shown, err = self.run(command + self.interfaces(self.own_deps(crate)) + [self.path(crate.root)])
        if status != 0 and err.strip() == "error: `%s` has no tests" % crate.name:
            return []
        self.show_output(shown, err)
        if status != 0:
            self.fail(crate)
            return None
        lines = [line.split(" ", 2) + [""] for line in out.read_text(encoding="utf-8").splitlines()]
        return [(number, name, end) for number, name, end, *_ in lines]

    def below_tests(self, crate):
        """The crates below `crate`, with the machine code that `rattle build` reads on x86-64."""
        for name in [n for n in projects.crate_order(self.project, [crate.name]) if n != crate.name]:
            dep = self.project.crates[name]
            under = {n: n for n in projects.crate_order(self.project, [name]) if n != name}
            if not self.library(dep, name, dep.root, under, self.own_deps(dep), [".rts"],
                                self.key(list(under) + [name], ["below tests"])):
                self.fail(dep)
                return False
        return True

    def build_tests(self, crate, kind="tests"):
        """Build the program that runs the tests of `crate`, or with "io_tests" those that have an
        `io` clause: one program cannot run both. Its argument is a test's id. Returns its path, or
        None for a failure. `list_tests` comes first: it builds the crates below."""
        order = projects.crate_order(self.project, [crate.name])
        stems = {n: n for n in order if n != crate.name}
        if not self.library(crate, crate.name + ".tests", crate.root, stems, self.own_deps(crate), [".rts"],
                            self.key(order, ["tests"]), ["--tests"]):
            self.fail(crate)
            return None
        stems[crate.name] = crate.name + ".tests"

        stem = "%s.run_%s" % (crate.name, kind)
        source = self.made(stem + ".rt")
        text = unit_tests._TEST_PROGRAM % (kind, " always io { ⊤ }" if kind == "io_tests" else "",
                                           "\n    let _end = ::%s::%s::End;" % (crate.name, marked_copy._COVER_MODULE)
                                           if crate.name in self.marked else "")
        safe_files.write_own(source, self.root, text)
        key = self.key(order, ["run", kind, text])
        runner = projects.Crate(unit_tests._TEST_CRATE, source, self.out, "bin", [], crate.package)
        program = self.made(stem)
        if not self.library(runner, stem, source, stems, [crate.name], [".rts"], key):
            return None
        if self.is_fresh(stem + ".program", key, [program]):
            return program
        libs = self.libraries()
        command = [str(self.compiler.exe), "build", "--unproved"] + (["-O3"] if self.release else [])
        if getattr(self.args, "jobs", None):
            command += ["--threads", str(self.args.jobs)]
        command += ["--crate-name", unit_tests._TEST_CRATE, "--output", self.path(program), "--library-crates", ",".join(libs)]
        command += ["%s=%s" % (lib, self.compiler.std / (lib + ".rti")) for lib in libs]
        for name in order:
            member = self.project.crates[name]
            command.append("%s=%s" % (name, ",".join([self.path(self.out / (stems[name] + ".rti"))]
                                                     + self.visible(member) + self.own_deps(member))))
        command.append("%s=%s" % (unit_tests._TEST_CRATE, ",".join([self.path(self.out / (stem + ".rti"))]
                                                                   + [l for l in compilers._STD_NEEDED if l in libs] + [crate.name])))
        if not self.compile(command):
            self.fail(crate)
            return None
        self.remember(stem + ".program", key, [program])
        return program

    def announce(self, names):
        """`Compiling` for each package that has a crate in `names`, once."""
        for package in self.project.packages:
            if any(self.project.crates[n].package is package for n in names) \
                    and package not in self.announced:
                self.announced.append(package)
                where = self.path(package.folder) if package.source == "path" else package.source
                shown = self.project.folder if package is self.project.package else where
                terminal.say("Checking" if self.mode == "check" else "Compiling",
                             "%s v%s (%s)" % (package.name, package.version, shown), self.quiet)

    def fail(self, crate):
        group = " (%s)" % crate.group if crate.group != "bin" else ""
        print("error: could not compile `%s`%s" % (crate.shown, group), file=sys.stderr)

    def finish(self):
        profile = "`release` profile [optimized]" if self.release else "`dev` profile"
        if self.mode == "check":
            profile = "`check`"
        terminal.say("Finished", "%s target(s) in %.2fs" % (profile, time.monotonic() - self.started),
                     self.quiet)
        print(compilers.NOT_CHECKED if self.mode == "check" else compilers.NOT_PROVED, file=sys.stderr)


def own_targets(project):
    """What the project's own package has to build: ({program: crate}, {example: crate}, [library])."""
    own = [c for c in project.crates.values() if c.package is project.package]
    return ({c.shown: c.name for c in own if c.kind == "bin" and c.group == "bin"},
            {c.shown: c.name for c in own if c.group == "example"},
            sorted(c.name for c in own if c.kind == "lib"))


def pick_targets(project, args, mode):
    """The crates to build: --bin NAME, --example NAME, --examples, --lib, or every library and
    program of the project's own package but its examples and tests."""
    programs, examples, libs = own_targets(project)
    bins = sorted(programs)
    if getattr(args, "bin", None):
        if args.bin not in programs:
            safe_files.die("no program named `%s`%s" % (args.bin, "; the programs are: " + ", ".join(bins)
                                                        if bins else " (this package has none)"))
        return [programs[args.bin]]
    if getattr(args, "example", None):
        if args.example not in examples:
            safe_files.die("no example named `%s`%s" % (args.example, "; the examples are: "
                                                        + ", ".join(sorted(examples)) if examples
                                                        else " (this package has no examples/NAME.rt)"))
        return [examples[args.example]]
    if getattr(args, "examples", False):
        if not examples:
            safe_files.die("this package has no examples (examples/NAME.rt)")
        return [examples[e] for e in sorted(examples)]
    if getattr(args, "lib", False):
        if mode == "run":
            safe_files.die("--lib has no program to run")
        if not libs:
            safe_files.die("this package has no library (a crate with src/lib.rt)")
        return libs
    if mode == "run":
        if not bins:
            safe_files.die("a package with no program cannot run: a crate with src/main.rt is a program, and so "
                           "is src/bin/NAME.rt; an example runs with --example NAME")
        if len(bins) > 1:
            safe_files.die("`cargo rattle run` could not determine which program to run: use --bin NAME; "
                           "the programs are: %s" % ", ".join(bins))
    names = [programs[b] for b in bins]
    return names if mode == "run" else names + libs


def build_jobs(args, mode):
    """A Build for each package that the command is about: the one that you are in, or the selected
    members of a workspace. All are read before the first is built."""
    here = projects.find_manifest(args.manifest_path).parent
    found = workspace.locate(here)
    if found is None:
        workspace.check_standalone_selection(here, args)
        return [Build(args, mode)]
    ws, current = found
    named = args.package or (current is not None and not args.workspace)
    jobs = []
    for member in workspace.select_members(ws, current, args):
        if "crates" not in member.data and not named:
            terminal.say("Skipping", "%s (it has no `crates`: Bazel builds it)" % member.label, args.quiet)
            continue
        options = argparse.Namespace(**dict(vars(args), manifest_path=str(member.manifest_path)))
        jobs.append(Build(options, mode))
    if not jobs:
        safe_files.die("none of the selected members of %s has `crates`, so there is nothing to build here: "
                       "Bazel builds them" % (ws.root / safe_files.MANIFEST))
    return jobs


def pick_in_members(jobs, args, mode):
    """[(Build, crates to build)]. With several members, those that have what the options name, and
    for `run` the only one that has it."""
    if len(jobs) > 1:
        def having(job):
            """The names of what this member has of the kind that was asked for."""
            programs, examples, libs = own_targets(job.project)
            if args.bin:
                return [args.bin] if args.bin in programs else []
            if args.example:
                return [args.example] if args.example in examples else []
            if args.lib:
                return libs
            if getattr(args, "examples", False):
                return sorted(examples)
            return sorted(programs) if mode == "run" else sorted(programs) + libs

        found = [(job, having(job)) for job in jobs]
        if not any(names for _, names in found):
            what = "a program named `%s`" % args.bin if args.bin \
                else "an example named `%s`" % args.example if args.example \
                else "a library" if args.lib else "an example" if mode != "run" else "a program"
            safe_files.die("none of the selected members has %s: %s"
                           % (what, ", ".join(job.project.package.name for job in jobs)))
        shown = ["%s (%s)" % (name, job.project.package.name) for job, names in found for name in names]
        if mode == "run" and len(shown) > 1 and not args.lib:
            safe_files.die("`cargo rattle run` could not determine which program to run: name its member with "
                           "-p, or use --bin NAME; the programs are: %s" % ", ".join(shown))
        jobs = [job for job, names in found if names]
    picked = [(job, pick_targets(job.project, args, mode)) for job in jobs]
    if mode == "build":
        _refuse_same_output(picked)
    return picked


def _refuse_same_output(picked):
    """Die when two members would write one file of the shared `target` from different sources: the
    second would silently replace the first."""
    seen = {}
    for job, wanted in picked:
        crates = job.project.crates
        for name in wanted:
            for made in [name] if crates[name].kind == "bin" else projects.crate_order(job.project, [name]):
                crate = crates[made]
                output = "/".join(crate.output) + (".rto" if crate.kind == "lib" else "")
                other = seen.setdefault(output.lower(), crate)
                if other.root != crate.root:
                    safe_files.die("%s and %s would both be built as %s: rename one, or build one member at a "
                                   "time with -p" % (other.root, crate.root, job.out / output))


def run_build(args, mode):
    """The part of build, run and check that they share. Returns (the last Build, its programs)."""
    terminal._safe_streams()
    picked = pick_in_members(build_jobs(args, mode), args, mode)
    for job, wanted in picked:
        programs = build_crates(job, wanted)
    picked[0][0].finish()  # it started first
    return job, programs


def build_crates(job, wanted):
    """Build (or check) the crates that `wanted` names, and return the programs among them. A
    failure ends the command."""
    try:
        if job.mode == "check":
            order = projects.crate_order(job.project, wanted)
            ok = job.steps(order, "bodies")
            programs = []
        else:
            ok, programs = True, []
            for name in wanted:
                crate = job.project.crates[name]
                if crate.kind == "bin":
                    made = job.build_program(crate)
                    ok = ok and made is not None
                    programs.append(made)
                else:
                    ok = job.build_library(crate) and ok
                if not ok:
                    break
    except KeyboardInterrupt:
        print("\ninterrupted", file=sys.stderr)
        sys.exit(compilers._BUILD_INTERRUPTED)
    if not ok:
        sys.exit(terminal.FAILED)
    return programs


def cmd_build(args):
    run_build(args, "build")


def cmd_check(args):
    run_build(args, "check")


def cmd_run(args):
    job, programs = run_build(args, "run")
    end_with(*start_program(job, programs[0], args.rest))


def start_program(job, program, rest):
    """Run a program that `job` built: (its exit status, its path as shown)."""
    shown = os.path.relpath(program) if system_programs._same_drive(program) else str(program)
    terminal.say("Running", "`%s`" % shown, job.quiet)
    try:
        proc = subprocess.Popen([str(program)] + list(rest))
    except OSError as e:
        safe_files.die("could not start %s: %s" % (program, e))
    while True:
        try:  # Ctrl+C reaches the program as well; it decides what to do, and so do we after it
            return proc.wait(), shown
        except KeyboardInterrupt:
            continue


def end_with(code, shown):
    """End this command as the program ended that it ran."""
    if code != 0:
        print("error: process didn't exit successfully: `%s` (%s)" % (shown, terminal.exit_text(code)),
              file=sys.stderr)
        sys.exit(code if 0 < code < 256 else terminal.FAILED)
