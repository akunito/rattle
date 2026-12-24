# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Building one program of a package that isn't its own target: an example, a test, a benchmark.

Owns: the crates it needs, and the compiler's command line for them.
Never: `cargo rattle build` itself (building).
"""

from . import projects, safe_files

_DOC_BUILD_SECONDS = 600


def doc_crates(package):
    """(name, root file, direct dependencies) of each library crate of a package, by name."""
    manifest = safe_files.read_json(package / safe_files.MANIFEST)
    crates = manifest.get("crates") if type(manifest) is dict else None
    if type(crates) is not dict:
        return []
    found = []
    for name in sorted(crates):
        entry = crates[name] if type(crates[name]) is dict else {}
        folder = projects._crate_path(package, entry.get("path", "."), "the crate `%s` of %s"
                                      % (name, package / safe_files.MANIFEST))
        projects.source_files(folder / "src", package)  # dies on a link or a pipe
        root = next((folder / "src" / ("lib" + ext) for ext in (".rt", ".rs")
                     if (folder / "src" / ("lib" + ext)).is_file()), None)
        types = entry.get("crate-type")
        only_for_c = type(types) is list and "lib" not in types  # no program can use such a crate
        if root is not None and not only_for_c:
            deps = [d for d in entry.get("deps", []) if type(d) is str]
            found.append((name, root, deps))
    return found


def _crate_closure(name, crates):
    """`name` and the crates of the package below it, the ones that it needs first."""
    order = []

    def visit(crate):
        if crate in order:
            return
        for dep in crates[crate][1]:
            if dep in crates:
                visit(dep)
        order.append(crate)

    visit(name)
    return order


def build_command(compiler, crates, test, example, output):
    """The `rattle build` command line for one example. `crates` is {name: (root, deps)}."""
    needs = crates[test.crate][1]
    direct = [test.crate] + [d for d in needs if d in crates and d != test.crate]
    return app_command(compiler, crates, direct, example, output)


def app_command(compiler, crates, direct, example, output):
    """The `rattle build` command line for a program, `example`, that uses the crates `direct`
    of the package (each one's own crates below it are built first)."""
    libraries = compiler.libraries()
    command = [str(compiler.exe), "build", "--unproved", "--crate-name", "app",
               "--output", str(output), "--library-crates", ",".join(libraries)]
    command += ["%s=%s" % (lib, compiler.std / (lib + ".rti")) for lib in libraries]
    order = []
    for name in direct:
        order += [c for c in _crate_closure(name, crates) if c not in order]
    for crate in order:
        below = [d for d in crates[crate][1] if d in crates]
        command.append("%s=%s" % (crate, ",".join([str(crates[crate][0]), "core", "alloc", "std"]
                                                   + below)))
    command.append("app=%s" % ",".join([str(example), "core", "std"] + direct))
    return command
