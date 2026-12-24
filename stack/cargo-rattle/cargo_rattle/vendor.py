# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle vendor`: a copy of the source of every dependency.

Owns: that folder and its checksum file.
Never: fetching or unpacking (unpacking).
"""

import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

from . import dependencies, entries, lockfile, pack, safe_files, unpacking, workspace

# Vendoring: `cargo rattle vendor` copies the source of every package in the
# program's `packages` into one folder, so that a build needs no network. Like
# `cargo vendor`, it writes the folder and prints on stdout what to put in the
# build's own settings; its messages go to stderr. Everything is read, checked
# and unpacked into a scratch folder first, and nothing in the vendor folder is
# touched until every package has passed.

VENDOR_FOLDER = "vendor"
# Cargo's file in each vendored folder: {"files": {PATH: sha256}, "package": sha256 of
# the archive}. It marks a folder as written by `vendor`, as it does in `cargo vendor`,
# so that only such a folder is replaced or removed.
CHECKSUM_FILE = ".cargo-checksum.json"


def _write_checksum(folder, package_sha256):
    """Write CHECKSUM_FILE into `folder`: the sha256 of every file in it, by its path
    from `folder` with slashes, and the archive's sha256, as `cargo vendor` does."""
    files = {p.relative_to(folder).as_posix(): safe_files.sha256_file(p)
             for p in folder.rglob("*") if p.is_file()}
    (folder / CHECKSUM_FILE).write_text(
        json.dumps({"files": files, "package": package_sha256}, sort_keys=True,
                   separators=(",", ":")), encoding="utf-8")


def _same_files(a, b):
    """Whether folders `a` and `b` hold the same files with the same bytes."""
    def files(root):
        return {p.relative_to(root).as_posix(): p for p in root.rglob("*") if p.is_file()}
    left, right = files(a), files(b)
    return left.keys() == right.keys() and all(
        left[k].read_bytes() == right[k].read_bytes() for k in left)


def no_program_manifest(given, path):
    """Why a command that reads a program's Rattle.json cannot: `given` is --manifest-path."""
    if given is None:
        return ("there is no %s in this folder (%s): run the command in the folder of your "
                "program, where `cargo rattle add` makes one, or name the file with "
                "--manifest-path" % (safe_files.MANIFEST, Path.cwd()))
    return "--manifest-path has to be a %s that exists, not %s" % (safe_files.MANIFEST, path)


def cmd_vendor(args):
    manifest_file = Path(args.manifest_path or safe_files.MANIFEST)
    if manifest_file.name != safe_files.MANIFEST or not manifest_file.is_file():
        safe_files.die(no_program_manifest(args.manifest_path, manifest_file))
    base = manifest_file.parent.resolve()  # its own folder, also when the manifest is a link
    found = workspace.locate(base)
    if found is not None:
        # All members, one folder: the paths are those from the root of the workspace.
        ws, members = found[0], found[0].members
        packages, root = workspace.workspace_packages(ws), ws.root
    else:
        data, _ = dependencies._read_root_manifest(base)
        packages, root = data.get("packages", {}), base
        members = None
        if type(packages) is not dict:
            safe_files.die("`packages` of %s has to be an object" % manifest_file)
    out = pack.named_folder(args.path or VENDOR_FOLDER)
    archives = Path(args.archives) if args.archives else None
    offline = args.offline or args.frozen
    if args.locked or args.frozen:
        lockfile.check_locked(base, archives)

    problems, kept, todo = [], [], []
    for name in sorted(packages):
        entry = packages[name]
        if not safe_files._NAME_OK.match(name):
            problems.append((name, "that is not a package name (lowercase letters and "
                             "digits, starting with a letter)"))
        elif type(entry) is not dict or type(entry.get("version")) is not str:
            problems.append((name, "the entry needs a `version` text"))
        elif "path" in entry:
            folder = (root / str(entry["path"])).resolve()
            kept.append((name, entry, folder))
        elif entries._entry_source(entry) is not None:
            todo.append((name, entry))
        else:
            problems.append((name, entries.NO_SOURCE))
    if out.exists() and not out.is_dir():
        safe_files.die("%s is not a folder" % out)
    # A vendored folder may not be, or hold, a package that is a `path` already.
    for name, _entry in todo:
        dest = out / name
        if (dest.exists() or dest.is_symlink()) and (
                dest.is_symlink() or not (dest / CHECKSUM_FILE).is_file()):
            problems.append((name, "%s exists and was not written by `cargo rattle "
                             "vendor`; move it away" % dest))
        for other, _e, folder in kept:
            if dest == folder or dest in folder.parents or folder in dest.parents:
                problems.append((name, "its folder %s and the `path` package %s are the "
                                 "same folder or one holds the other" % (dest, other)))

    done = {}
    with tempfile.TemporaryDirectory() as tmp:
        for name, entry in todo:
            if any(p[0] == name for p in problems):
                continue
            body, why = unpacking._vendor_fetch(name, entry, archives, offline)
            if body is not None:
                stage = Path(tmp) / "stage" / name
                stage.mkdir(parents=True)
                why = unpacking._vendor_unpack(body, name, entry["version"], stage)
                if why is None:
                    _write_checksum(stage, entry["sha256"])
            if why is not None:
                problems.append((name, why))
            else:
                done[name] = stage
        if problems:
            safe_files.die("nothing was vendored; %d of %d package(s) could not be:\n%s"
                           % (len({p[0] for p in problems}), len(packages),
                              "\n".join("  %s: %s" % p for p in problems)))

        out.mkdir(parents=True, exist_ok=True)
        for name, stage in sorted(done.items()):
            dest = out / name
            if dest.is_dir() and _same_files(stage, dest):
                state = "unchanged"
            else:
                state = "updated" if dest.exists() else "vendored"
                if dest.is_dir():
                    shutil.rmtree(dest)  # it has CHECKSUM_FILE: `vendor` wrote it
                shutil.copytree(stage, dest)
            print("cargo rattle: %s %s %s" % (state, name, packages[name]["version"]),
                  file=sys.stderr)

    # Like `cargo vendor`, a run makes the folder match the program: a folder that
    # `vendor` wrote (it has CHECKSUM_FILE) and that no entry names, nor any `path`
    # entry points into, is left over and goes. Nothing else in `PATH` is touched.
    if not args.no_delete:
        keep = set(packages) | {f.relative_to(out).parts[0] for _n, _e, f in kept
                                if f != out and out in f.parents}
        for child in sorted(out.iterdir()):
            if child.name not in keep and child.is_dir() and not child.is_symlink() \
                    and (child / CHECKSUM_FILE).is_file():
                shutil.rmtree(child)
                print("cargo rattle: removed %s (no entry names it)" % child.name,
                      file=sys.stderr)

    # What to put in the build's Rattle.json in place of `packages`: the entries
    # that were archives now name their folder. Bazel then fetches nothing.
    def snippet_for(listed, from_folder):
        try:
            where = {name: Path(os.path.relpath(out / name, from_folder)).as_posix()
                     for name in done}
        except ValueError:
            safe_files.die("the vendor folder and %s are on different drives" % manifest_file)
        return {name: ({"version": entry["version"], "path": where[name]} if name in done
                       else entry) for name, entry in listed.items()}

    if members is None:
        print(json.dumps({"packages": snippet_for(packages, base)}, indent=2))
    else:
        # One vendor folder for all members, and each member's own `packages` to change.
        print(json.dumps({"members": {m.path: {"packages": snippet_for(
            m.data.get("packages", {}), m.folder)} for m in members}}, indent=2))
    print("cargo rattle: vendored %d package(s) into %s; put the `packages` printed on "
          "stdout in place of the one in %s, and the build needs no network"
          % (len(done), out, manifest_file), file=sys.stderr)
