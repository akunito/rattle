# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Making and changing Rattle.json: the manifest of a package, and a dependency entry in a program's.

Owns: the fields that are written.
Never: finding the package an entry names (add_dependency), or the graph (dependencies).
"""

import json
import re
import tomllib
from pathlib import Path

from . import safe_files


def crate_names_from_build(root):
    """The crate names a folder's BUILD.bazel declares (rattle_library/binary)."""
    build = root / "BUILD.bazel"
    if not build.exists():
        return []
    text = build.read_text(encoding="utf-8")
    return re.findall(r"rattle_(?:library|binary)\(\s*name\s*=\s*\"([^\"]+)\"", text)


def _package_table(t, path):
    """The `[package]` table of a rattle.toml read at PATH, or die."""
    pkg = t.get("package", {})
    if type(pkg) is not dict:
        safe_files.die("`package` of %s has to be a table" % path)
    return pkg


def package_manifest(folder):
    """The package's manifest. `Rattle.json` if the author wrote one; else a
    best-effort one synthesised from rattle.toml + BUILD.bazel, so an existing
    rattle-pm package can be packed today."""
    folder = Path(folder)
    bt = folder / safe_files.MANIFEST
    if bt.exists():
        return safe_files._json_object(bt), False
    rt = folder / "rattle.toml"
    if not rt.exists():
        safe_files.die("no %s and no rattle.toml in %s — write a %s (a package: its name, version and "
                       "crates)" % (safe_files.MANIFEST, folder, safe_files.MANIFEST))
    with open(rt, "rb") as f:
        t = tomllib.load(f)
    pkg = _package_table(t, rt)
    crates = {c: {"path": "."} for c in crate_names_from_build(folder)}
    # A package is named by its crate (a package name), not by its repo: the
    # repo may carry a dash (rattle-json), the crate may not (json). Prefer a
    # crate name when one exists and the repo name is not itself a package name.
    name = pkg.get("name")
    if name is None:
        name = folder.name
    if type(name) is not str:
        safe_files.die("`package.name` of %s has to be text" % rt)
    if not safe_files._NAME_OK.match(name):
        crate = next((c for c in sorted(crates) if safe_files._NAME_OK.match(c)), None)
        if crate is None:
            safe_files.die("package name %r is not a package name (lowercase letters and "
                           "digits, starting with a letter), and no crate in %s is either — "
                           "name the package by its crate, not by its repo"
                           % (name, folder))
        name = crate
    version = pkg.get("version")
    if version is None:
        version = "0.1.0"
    if type(version) is not str:
        safe_files.die("`package.version` of %s has to be text" % rt)
    if not crates:
        crates = {name: {"path": "."}}
    return {"name": name, "version": version, "crates": crates}, True


def read_program():
    """(./Rattle.json, what it holds, with an object `packages`) for `add`, or die. A file that
    is not there yet holds nothing."""
    prog = Path.cwd() / safe_files.PROGRAM_MANIFEST
    program = safe_files._json_object(prog) if prog.exists() else {}
    if type(program.setdefault("packages", {})) is not dict:
        safe_files.die("`packages` of %s has to be an object" % prog)
    return prog, program


def write_program_entry(name, entry):
    """Put `entry` into the `packages` of ./Rattle.json under `name`, as `add` does."""
    prog, program = read_program()
    program["packages"][name] = entry
    safe_files.write_own(prog, prog.parent, json.dumps(program, indent=2) + "\n")


def _text_field(manifest, key, where):
    value = manifest.get(key) if type(manifest) is dict else None
    if type(value) is not str or not value:
        safe_files.die("%s has no `%s`, or it is not a text" % (where, key))
    return value


def _manifest_requires(manifest, where):
    """`requires` of a manifest, as an object of version texts, or die."""
    requires = manifest.get("requires")
    if requires is not None and (
            type(requires) is not dict
            or any(type(v) is not str for v in requires.values())):
        safe_files.die("`requires` of %s has to be an object of version texts" % where)
    return requires
