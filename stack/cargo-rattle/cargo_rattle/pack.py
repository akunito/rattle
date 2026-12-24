# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle pack`: a folder becomes NAME-VERSION.zip.

Owns: which files go in, and the archive's bytes.
Never: reading an archive somebody else made (archive_reading), or sending one (publish).
"""

import json
import os
import re
import zipfile
from pathlib import Path

from . import manifests, safe_files


def _skip(path, folder):
    rel = path.relative_to(folder)
    if ".git" in rel.parts:
        return True
    if path.suffix == ".bzl":
        return True
    if rel.parts[0] == "target" and len(rel.parts) > 1:
        return True  # what `bench` writes (and, as in `cargo package`, no build output ships)
    return path.name.lower() in safe_files._SKIP


def named_folder(text):
    """The folder that an argument names, resolved. A relative one is a place in the current
    folder, so no link may be on the way to it; an absolute one is taken as it is."""
    if not os.path.isabs(text):
        here = Path.cwd()
        path = Path(os.path.normpath(here / text))
        if here in path.parents:
            safe_files.own_path(path, here, "a command writes only below the current folder there: name the "
                                "folder that it leads to by its absolute path")
    return Path(text).resolve()


def write_package_zip(out, manifest, members):
    """Write the archive of a package to `out`, a path or an open file: the manifest at the root of
    the one top folder, NAME-VERSION, where the build reads it, then each (path, bytes) of
    `members`. The bytes depend on these and on nothing else (see `pack_folder`)."""
    top = "%s-%s" % (manifest["name"], manifest["version"])
    first = (safe_files.MANIFEST, (json.dumps(manifest, indent=2) + "\n").encode("utf-8"))
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as z:
        for entry, data in [first, *members]:
            info = zipfile.ZipInfo(top + "/" + entry, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_STORED
            info.external_attr = 0o644 << 16
            info.create_system = 3  # Unix, whatever system packs: Windows writes 0 here
            z.writestr(info, data)


def pack_folder(folder):
    """Make NAME-VERSION.zip in the current folder from a package folder.
    Returns (archive path, manifest, whether the manifest was synthesised)."""
    folder = Path(folder or ".")
    if not folder.is_dir():
        safe_files.die("%s is not a folder" % folder)
    manifest, synth = manifests.package_manifest(folder)
    name = manifest.get("name")
    version = manifest.get("version")
    if not name or not version or type(name) is not str or type(version) is not str:
        safe_files.die("the manifest needs a name and a version, both as texts")
    if not safe_files._NAME_OK.fullmatch(name):
        safe_files.die("package name %r is not a package name (lowercase letters and "
                       "digits, starting with a letter) — name the package by its crate, "
                       "not by its repo" % name)
    # The version is part of the archive's file name, so it is checked before anything is
    # written: a `/` in it would make the name a path. Whether it is three numbers is the
    # index's rule (`vers-form`), which `publish` reports.
    if not re.fullmatch(r"[0-9A-Za-z._+-]+", version):
        safe_files.die("version %r is not a version: it has to be three numbers, like 0.1.0, and no "
                       "slash, space or other character that a file name cannot have" % version)
    top = "%s-%s" % (name, version)
    out = Path(top + ".zip")
    safe_files.own_file(Path.cwd() / out, Path.cwd())
    in_package = "a package holds files and folders only: put what it leads to in its place"
    safe_files.own_path(folder / safe_files.MANIFEST, folder, in_package)

    # The bytes of an archive depend on the folder's contents and on nothing else:
    # not on the files' times or modes (a fresh checkout has new times, and Windows
    # has no mode), nor on the order in which this system lists a folder (Windows
    # sorts paths without regard to case), nor on the system that packs, nor on the
    # zlib that Python was built with (the files are stored, not deflated: their
    # compressed bytes would differ from one zlib to another). So the same sources
    # give the same sha256 on every machine: you can pack once, upload, and have
    # `publish --submit` pack again and find the same file, and anyone can pack the
    # commit and compare. A source archive is small, and the cap below is on the
    # stored size, which is what a user downloads.
    members = []
    for path in folder.rglob("*"):
        if _skip(path, folder) or path == folder / safe_files.MANIFEST:
            continue  # the manifest is written first, from what we just read
        if path.parent == folder and safe_files.is_link(path) and (
                path.name == "target" or path.name.startswith("bazel-")):
            continue  # build output, which is no part of a package: Bazel makes these links
        safe_files.own_path(path, folder, in_package)
        if path.is_dir():
            continue
        if not path.is_file():  # reading a pipe would never end
            safe_files.die("%s is neither a file nor a folder, and a package holds nothing else" % path)
        # The archive being written, and an earlier one of this package beside it,
        # are no part of the package: packing "." in the package folder would
        # otherwise put the archive inside itself.
        if path.resolve() == out.resolve() or (
                path.parent == folder and path.suffix == ".zip"
                and path.name.startswith(name + "-")):
            continue
        members.append((path.relative_to(folder).as_posix(), path))
    members.sort()

    write_package_zip(out, manifest, [(rel, path.read_bytes()) for rel, path in members])

    size = out.stat().st_size
    if size > safe_files.MOST_BYTES:
        safe_files.die("%s is %d bytes; a package can have %d" % (out, size, safe_files.MOST_BYTES))
    return out, manifest, synth


def cmd_pack(args):
    out, manifest, synth = pack_folder(args.folder)
    size = out.stat().st_size
    digest = safe_files.sha256_file(out)
    if synth:
        print("cargo rattle: synthesised a %s from rattle.toml (crates: %s)"
              % (safe_files.MANIFEST, ", ".join(sorted(manifest["crates"]))))
    print("cargo rattle: wrote %s (%d bytes)" % (out, size))
    print("  sha256: %s" % digest)
    print("  upload it to a release, then: cargo rattle add <its-url>")
