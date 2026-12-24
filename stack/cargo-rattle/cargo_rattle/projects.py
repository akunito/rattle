# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""A project on the disk: its package, its crates, its programs, and the packages it depends on.

Owns: `Project`, `Crate`, the build order, and what a build depends on (`source_digest`).
Never: starting a compiler (building).
"""

import hashlib
import io
import json
import os
import re
import shutil
import stat
import tempfile
import zipfile
from pathlib import Path

from . import (
    archive_reading,
    compilers,
    entries,
    index_records,
    pack,
    safe_files,
    terminal,
    unpacking,
    workspace,
)


def package_root(start):
    """The nearest folder at or above `start` that has a Rattle.json, or None."""
    for folder in [start] + list(start.parents):
        if (folder / safe_files.MANIFEST).is_file():
            return folder
    return None


class Crate:
    """One crate: its root file, its folder, `bin` or `lib`, and the crates it needs. A program
    that a folder of the package holds (`Extra`) has the same parts."""

    def __init__(self, name, folder, root, kind, deps, package):
        self.name, self.folder, self.root, self.kind = name, folder, root, kind
        self.deps, self.package = deps, package
        self.test_deps = []  # what only the package's own tests and examples may use besides
        self.group, self.shown = "bin", name  # what `--bin` picks, and the name that a user sees
        self.sources = folder / "src"  # every file below it counts for a build being fresh
        self.output = (name,)  # the program's place in the profile's folder
        self.crate_types = ("lib",)  # what a library becomes: also `cdylib` and `staticlib`, for C


class Extra(Crate):
    """A program of `src/bin/`, `examples/` or `tests/`: it is a crate of its own that sees the
    package's libraries from outside, so only what they make `pub`."""

    def __init__(self, name, shown, group, sources, root, deps, package):
        super().__init__(name, package.folder, root, "bin", deps, package)
        self.group, self.shown, self.sources = group, shown, sources
        self.output = (shown,) if group == "bin" else (group + "s", shown)


class Package:
    def __init__(self, name, version, folder, source):
        self.name, self.version, self.folder, self.source = name, version, folder, source


class Project:
    def __init__(self, folder, package):
        self.folder, self.package = folder, package
        self.packages = [package]  # the others first, the project's own last
        self.crates = {}
        self.workspace = None  # the Workspace that the project is a member of


def _crate_path(folder, text, where):
    if type(text) is not str or not text or text.startswith("/") or "\\" in text \
            or ":" in text or any(part in ("", "..") for part in text.split("/")):
        safe_files.die("%s needs a `path` inside its package, like \".\" or \"crates/util\", not %s"
                       % (where, index_records.q(text)))
    return folder if text == "." else folder.joinpath(*[p for p in text.split("/") if p != "."])


_CRATE_TYPES = ("lib", "cdylib", "staticlib")


def _crate_types(entry, kind, where):
    """The `crate-type` of a crate, in the order of _CRATE_TYPES. Without one, `lib` alone."""
    if "crate-type" not in entry:
        return ("lib",)
    types = entry["crate-type"]
    if type(types) is not list or not types or any(t not in _CRATE_TYPES for t in types):
        safe_files.die("`crate-type` of %s has to be a list of %s, not %s"
                       % (where, ", ".join("\"%s\"" % t for t in _CRATE_TYPES), json.dumps(types)))
    if kind == "bin":
        safe_files.die("%s has `crate-type` and a src/main: a library for C has no `main`, so move the "
                       "functions that C calls to a crate with src/lib.rt" % where)
    return tuple(t for t in _CRATE_TYPES if t in types)


def _read_crates(project, package, manifest, manifest_file):
    crates = manifest.get("crates")
    if type(crates) is not dict or not crates:
        safe_files.die("`crates` of %s has to be an object with at least one crate" % manifest_file)
    for name in sorted(crates):
        where = "the crate `%s` of %s" % (name, manifest_file)
        entry = crates[name]
        if type(entry) is not dict or not compilers._CRATE_NAME.match(name):
            safe_files.die("%s has to be an object, named with lowercase letters, digits and `_`" % where)
        folder = _crate_path(package.folder, entry.get("path", "."), where)
        deps, test_deps = entry.get("deps", []), entry.get("test_deps", [])
        for key, names in (("deps", deps), ("test_deps", test_deps)):
            if type(names) is not list or any(type(d) is not str for d in names):
                safe_files.die("`%s` of %s has to be a list of crate names" % (key, where))
        source_files(folder / "src", package.folder)  # dies on a link or a pipe, before anything runs
        found = [(kind, folder / "src" / (kind_file + ext))
                 for kind, kind_file in (("bin", "main"), ("lib", "lib")) for ext in (".rt", ".rs")
                 if (folder / "src" / (kind_file + ext)).is_file()]
        if len({kind for kind, _ in found}) > 1:
            safe_files.die("%s has both src/main and src/lib: give the program a crate of its own" % where)
        if not found:
            safe_files.die("%s has no src/main.rt and no src/lib.rt in %s" % (where, folder))
        if name in project.crates:
            safe_files.die("two crates are named `%s` (%s and %s): a crate is known by its name alone"
                           % (name, project.crates[name].package.name, package.name))
        kind, root = found[0]
        project.crates[name] = Crate(name, folder, root, kind, deps, package)
        project.crates[name].test_deps = test_deps
        project.crates[name].crate_types = _crate_types(entry, kind, where)


_PROGRAM_NAME = re.compile(r"[A-Za-z][A-Za-z0-9_-]*\Z")


def program_files(folder, package):
    """[(name, file)] of the programs in a folder of a package, by name, as Cargo finds them:
    `NAME.rt` and `NAME/main.rt` (and `.rs`). Another folder holds modules that they share."""
    if not source_files(folder, package):  # dies on a link or a pipe
        return []
    found = {}
    for entry in sorted(folder.iterdir()):
        if entry.is_file() and entry.suffix in (".rt", ".rs"):
            name, files = entry.stem, [entry]
        elif entry.is_dir():
            name = entry.name
            files = [entry / ("main" + ext) for ext in (".rt", ".rs")
                     if (entry / ("main" + ext)).is_file()]
        else:
            continue
        for file in files:
            if not _PROGRAM_NAME.match(name):
                safe_files.die("%s: a program is named with letters, digits, `_` and `-`, and starts with "
                               "a letter" % file)
            if name.lower() in found:  # one file on a disk that ignores case
                safe_files.die("two programs are named `%s`: %s and %s" % (name, found[name.lower()][1], file))
            found[name.lower()] = (name, file)
    return sorted(found.values())


def _add_extras(project):
    """Add the programs of `src/bin/`, `examples/` and `tests/` of the project's own package. Each
    may use every library of the package, and what the package's crates name in their `deps`; a
    test or an example also what they name in `test_deps`, which no other crate sees."""
    package = project.package
    own = [c for c in project.crates.values() if c.package is package]
    # one that is only for C has its own allocator, and a program has one too
    libraries = sorted(c.name for c in own if c.kind == "lib" and "lib" in c.crate_types)
    others = {d for c in own for d in c.deps} - {c.name for c in own}
    deps = libraries + sorted(others)
    for_tests = deps + sorted({d for c in own for d in c.test_deps} - set(deps))
    folders = []
    for source in sorted({c.folder / "src" for c in own}):
        # a crate's own module `bin` is not a folder of programs
        if not any((source / file).is_file() for ext in (".rt", ".rs")
                   for file in ("bin" + ext, "bin/mod" + ext)):
            folders.append(("bin", source / "bin"))
    folders.append(("example", package.folder / "examples"))
    # with a build file, `tests/` is a Bazel package, whose `rattle_test` targets Bazel runs
    if not any((package.folder / "tests" / file).exists() for file in ("BUILD.bazel", "BUILD")):
        folders.append(("test", package.folder / "tests"))
    programs = {c.name.lower(): c.root for c in own if c.kind == "bin"}
    for group, folder in folders:
        # members share one `target`, and all their tests are built before the first one runs
        shared = group == "test" and project.workspace is not None
        for shown, root in program_files(folder, package.folder):
            if group == "bin":
                if shown.lower() in programs:
                    safe_files.die("two programs are named `%s`: %s and %s"
                                   % (shown, programs[shown.lower()], root))
                if shown.lower() in ("examples", "tests"):
                    safe_files.die("%s: `%s` is the name of a folder of the output" % (root, shown))
                programs[shown.lower()] = root
            # the compiler knows a crate by its name alone, and `examples/app.rt` may stand beside `app`
            name = "_".join([group] + [package.name] * shared + [shown.lower().replace("-", "_")])
            while name in project.crates:
                name += "_"
            crate = project.crates[name] = Extra(name, shown, group, folder, root,
                                                 deps if group == "bin" else for_tests, package)
            if shared:
                crate.output = ("tests", package.name, shown)


def _holds_archive(folder, data):
    """Whether `folder` holds the files of the archive `data` and nothing else, none of them by a link."""
    try:
        files = archive_reading.read_archive(data)[1]
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            want = {rel: archive_reading.entry_bytes(z, info) for rel, info in files}
        have = {p.relative_to(folder).as_posix(): p for p in folder.rglob("*")
                if p.is_symlink() or not p.is_dir()}
        return not folder.is_symlink() and have.keys() == want.keys() \
            and all(not p.is_symlink() and p.read_bytes() == want[k] for k, p in have.items())
    except (OSError, index_records.Refusal, *archive_reading._ZIP_ERRORS):
        return False


def _put_away(path):
    """Remove what is at `path`, a link itself and not what it leads to."""
    if path.is_symlink() or path.is_file():
        path.unlink()
    elif path.exists():
        shutil.rmtree(path)


def _unpacked_package(name, entry, folder, args):
    """Make `folder` hold the archive that `entry` names by its url and sha256.

    Nothing in `target` is trusted: it may be left from another sha256, or have come with a cloned
    project. So the archive stays beside the folder, and each build checks its sha256 and that the
    folder holds its files; what differs is fetched and unpacked again."""
    archive = folder.with_name(folder.name + ".zip")
    try:
        data = archive.read_bytes()
    except OSError:
        data = b""
    fresh = hashlib.sha256(data).hexdigest() != entry["sha256"]
    if not fresh and _holds_archive(folder, data):
        return
    with tempfile.TemporaryDirectory(prefix="cargo-rattle-") as tmp:
        if fresh:
            data, why = unpacking._vendor_fetch(name, entry, None, getattr(args, "offline", False))
            if data is None:
                safe_files.die("the package `%s`: %s" % (name, why))
            terminal.say("Downloading", "%s v%s" % (name, entry["version"]), getattr(args, "quiet", False))
        stage = Path(tmp) / "stage"
        why = unpacking._vendor_unpack(data, name, entry["version"], stage)
        if why:
            safe_files.die("the package `%s`: %s" % (name, why))
        folder.parent.mkdir(parents=True, exist_ok=True)
        for old in (folder, archive):
            _put_away(old)
        shutil.move(str(stage), str(folder))
        archive.write_bytes(data)


def _package_entry(project, name, entry, args):
    """Make the package that an entry of `packages` names available, and read its crates."""
    if type(entry) is not dict or type(entry.get("version")) is not str:
        safe_files.die("the entry for %r in `packages` needs a `version` text" % name)
    if "path" in entry:
        folder = (project.folder / str(entry["path"])).resolve()
        source = "path"
    elif entries._entry_source(entry) is not None:
        # Both go into a path.
        why = entries._entry_problem(name, entry["version"])
        if why:
            safe_files.die("the entry for %r in `packages`: %s" % (name, why))
        root, target = target_root(project, args)
        folder = safe_files.own_path(target / "packages", root) / ("%s-%s" % (name, entry["version"]))
        source = entries._git_label(entry) if "git" in entry else entry["url"]
        _unpacked_package(name, entry, folder, args)
    else:
        safe_files.die("the package `%s`: %s" % (name, entries.NO_SOURCE))
    file = folder / safe_files.MANIFEST
    try:
        manifest = json.loads(file.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        safe_files.die("the package `%s`: %s is not readable: %s" % (name, file, e))
    if type(manifest) is not dict or manifest.get("name") != name \
            or manifest.get("version") != entry["version"]:
        safe_files.die("the package `%s` %s: %s says another name or version"
                       % (name, entry["version"], file))
    package = Package(name, entry["version"], folder, source)
    project.packages.insert(len(project.packages) - 1, package)
    _read_crates(project, package, manifest, file)


def find_manifest(manifest_path):
    if manifest_path:
        file = Path(manifest_path)
        if file.name != safe_files.MANIFEST or not file.is_file():
            safe_files.die("--manifest-path has to be a %s that exists, not %s" % (safe_files.MANIFEST, manifest_path))
        return file.parent.resolve() / safe_files.MANIFEST  # its own folder, also when the manifest is a link
    folder = package_root(Path.cwd().resolve())
    if folder is None:
        safe_files.die("could not find `%s` in %s or any parent folder: `cargo rattle new NAME` starts a "
                       "package" % (safe_files.MANIFEST, Path.cwd()))
    return folder / safe_files.MANIFEST


def target_root(project, args):
    """(root, folder of the output): below `root` no link is followed. The folder that
    --target-dir names is the user's choice and may be a link; the project's `target` may not.
    The members of a workspace share the `target` beside its root's manifest, as Cargo's do."""
    if getattr(args, "target_dir", None):
        folder = pack.named_folder(args.target_dir)
        return folder, folder
    root = project.folder if project.workspace is None else project.workspace.root
    return root, root / "target"


def load_project(args):
    file = find_manifest(getattr(args, "manifest_path", None))
    try:
        manifest = json.loads(file.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        safe_files.die("%s is not readable: %s" % (file, e))
    if type(manifest) is not dict:
        safe_files.die("%s is not a JSON object" % file)
    name, version = manifest.get("name"), manifest.get("version")
    if "crates" not in manifest:
        safe_files.die("%s has no `crates`: it is a program's list of packages, which Bazel builds, and "
                       "`cargo rattle build` builds a package (`cargo rattle new NAME` writes one)" % file)
    if type(name) is not str or type(version) is not str or not safe_files._NAME_OK.match(name):
        safe_files.die("%s needs a `name` (lowercase letters and digits) and a `version`, both text" % file)
    project = Project(file.parent, Package(name, version, file.parent, "path"))
    found = workspace.locate(file.parent)
    if found is not None:
        project.workspace = found[0]
        workspace.workspace_packages(project.workspace)  # one version of each package, as the lock has
    packages = manifest.get("packages", {})
    if type(packages) is not dict:
        safe_files.die("`packages` of %s has to be an object" % file)
    for dep in sorted(packages):
        _package_entry(project, dep, packages[dep], args)
    _read_crates(project, project.package, manifest, file)
    for crate in project.crates.values():
        # the tests of another package do not run here, so what they need may be missing
        for dep in crate.deps + (crate.test_deps if crate.package is project.package else []):
            if dep in project.crates:
                if project.crates[dep].kind != "lib":
                    safe_files.die("the crate `%s` needs `%s`, which is a program, not a library"
                                   % (crate.name, dep))
                if "lib" not in project.crates[dep].crate_types:
                    safe_files.die("the crate `%s` needs `%s`, whose `crate-type` is only for C: add \"lib\" "
                                   "to it" % (crate.name, dep))
            elif dep not in compilers._DOC_LIBRARIES:
                safe_files.die("the crate `%s` needs `%s`, which is neither a crate of this project nor of the "
                               "standard library (%s)" % (crate.name, dep, ", ".join(compilers._DOC_LIBRARIES)))
    _add_extras(project)
    return project


def crate_order(project, wanted):
    """The crates that `wanted` names and the crates below them, each after its dependencies."""
    order, active = [], []

    def visit(name):
        if name in order:
            return
        if name in active:
            safe_files.die("the crates need each other in a circle: %s"
                           % " -> ".join(active[active.index(name):] + [name]))
        active.append(name)
        for dep in project.crates[name].deps:
            if dep in project.crates:
                visit(dep)
        active.pop()
        order.append(name)

    for name in wanted:
        visit(name)
    return order


def source_files(folder, root):
    """{path below `folder`: file} for every file there, or die on a link and on what is neither a
    file nor a folder: through a link a file from another place gets into a build, and a pipe never
    ends. Nothing is opened here. `root`: the package, down from which no link is followed."""
    safe_files.own_path(folder, root, safe_files._IN_SOURCES)
    found, todo = {}, [folder] if folder.is_dir() else []
    while todo:
        for path in todo.pop().iterdir():
            if path.name.startswith(".#") and safe_files.is_link(path) and not path.exists():
                continue  # Emacs's mark for a file that is being changed: it leads to no file
            safe_files.own_path(path, folder, safe_files._IN_SOURCES)
            mode = os.lstat(path).st_mode
            if stat.S_ISDIR(mode):
                todo.append(path)
            elif stat.S_ISREG(mode):
                found[path.relative_to(folder).as_posix()] = path
            else:
                safe_files.die("%s is neither a file nor a folder, so it cannot be a source" % path)
    return found


def source_digest(project, order):
    """One hash of the sources of these crates: every file below each crate's `src/` (for a program
    of `examples/` or `tests/`, below that folder)."""
    h = hashlib.sha256()
    for name in order:
        crate = project.crates[name]
        h.update(("crate %s %s\n" % (name, crate.kind)).encode("utf-8"))
        for name, path in sorted(source_files(crate.sources, crate.package.folder).items()):
            h.update(name.encode("utf-8") + b"\0")
            h.update(safe_files.sha256_file(path).encode("ascii"))
    return h.hexdigest()
