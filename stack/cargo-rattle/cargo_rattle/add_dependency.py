# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle add`: from a URL, a name of the index, or a folder.

Owns: choosing the source, and the entry it gives.
Never: git repositories (git_packages), downloading itself (network), or the rules of the index (index_records).
"""

import hashlib
import json
import os
import re
from pathlib import Path

from . import (
    archive_reading,
    entries,
    git_packages,
    index_records,
    manifests,
    network,
    package_index,
    safe_files,
    version_numbers,
    workspace,
)


def add_from_index(args):
    """`add NAME` and `add NAME@VERSION`: the entry is the index's record of the version,
    the newest one that is not yanked when none is named. The url and sha256 are the
    record's, so nothing is downloaded; `vendor` and the build check the archive against
    that sha256."""
    name, at, wanted = args.url.partition("@")
    if not index_records._INDEX_NAME.fullmatch(name) or (at and not index_records._VERS.fullmatch(wanted)):
        safe_files.die("add takes the archive's URL (https:// or file:///), or a package name from "
                       "the index, like `tiny` or `tiny@0.1.0`, not %r" % args.url)
    file = package_index.read_package(package_index.IndexSource(args.index), name)
    if file is None:
        raise index_records.Refusal("add-unknown", "the index has no package %s (`cargo rattle search` "
                                    "looks for one)" % index_records.q(name))
    if at:
        record = version_numbers._release(file, wanted)
        if record is None:
            raise index_records.Refusal("add-unknown", "%s has no version %s in the index (it has %s)"
                                        % (name, wanted, ", ".join(sorted(
                              (v for v in file.versions if type(v) is str and index_records._VERS.fullmatch(v)),
                              key=version_numbers._number))))
        if wanted in file.yanked:
            print("cargo rattle: warning: %s %s is yanked; a yanked version is not "
                  "recommended" % (name, wanted))
    else:
        usable = [v for v in file.versions if version_numbers._usable(file, v)]
        if not usable:
            raise index_records.Refusal("add-yanked", "every version of %s is yanked or unreadable; name "
                                        "one with %s@VERSION if you must" % (name, name))
        record = version_numbers._release(file, max(usable, key=version_numbers._number))
    entry = version_numbers._record_entry(record, name)
    requires = version_numbers._record_requires(record, name)
    manifests.write_program_entry(name, entry)
    print("cargo rattle: added %s %s, from the index" % (name, entry["version"]))
    print("  sha256: %s" % entry["sha256"])
    if requires:
        print("  note: it requires %s; `cargo rattle update` adds what is missing"
              % ", ".join("%s %s" % kv for kv in sorted(requires.items())))
    print("  wrote the entry into %s; nothing was downloaded, and `cargo rattle vendor` or "
          "the build checks the archive against this sha256" % safe_files.PROGRAM_MANIFEST)


def refuse_add_here():
    """`add` writes `packages` into the manifest here, and a workspace root holds only
    `workspace`: refuse that, and a manifest that cannot take an entry, before the package is
    fetched or the manifest is changed."""
    prog, program = manifests.read_program()
    if "workspace" in program:
        safe_files.die("%s is a workspace root: run `cargo rattle add` in a member folder" % prog)


def cmd_add_any(args):
    """`add`: an archive URL, a package name of the index, --path DIR, or --git URL."""
    if args.git is None and any(it is not None for it in (args.branch, args.tag, args.rev)):
        safe_files.die("--branch, --tag and --rev go with --git URL")
    if args.git is not None and args.path is not None:
        safe_files.die("add takes --git URL or --path DIR, and one of the two")
    if args.git is None and (args.url is None) == (args.path is None):
        safe_files.die("add takes the archive's URL, or --path DIR for a folder, and one of the two")
    refuse_add_here()
    if args.git is not None:
        return git_packages.add_from_git(args)
    if args.path is not None:
        return add_folder(args.path)
    if re.match(r"^(https://|file:///)", args.url):
        return cmd_add(args)
    return add_from_index(args)


def add_folder(given):
    """`add --path DIR`: the entry names a folder of this machine. `packages` is one list for
    the whole graph, so this replaces the package for everything that uses it, as `[patch]`
    does in Cargo. Bazel reads the folder's own Rattle.json, so the folder needs one."""
    here = Path.cwd().resolve()
    folder = Path(given).resolve()
    file = folder / safe_files.MANIFEST
    if folder == here:
        safe_files.die("%s is the folder of the program itself" % folder)
    if not file.is_file():
        safe_files.die("%s has no %s, which a build reads from a package's folder" % (folder, safe_files.MANIFEST))
    manifest = safe_files._json_object(file)
    name = manifests._text_field(manifest, "name", file)
    version = manifests._text_field(manifest, "version", file)
    if not safe_files._NAME_OK.match(name):
        safe_files.die("%s names the package %r; a build takes lowercase letters and digits, starting "
                       "with a letter" % (file, name))
    if type(manifest.get("crates")) is not dict or not manifest["crates"]:
        safe_files.die("%s has no `crates`, so it is not a package that a build can use" % file)
    try:
        # From the folder of the program's manifest, with `/`, as crates.bzl reads it.
        path = Path(os.path.relpath(folder, here)).as_posix()
    except ValueError:
        safe_files.die("%s is on another drive than %s, and an entry holds a relative path"
                       % (folder, here))

    prog, program = manifests.read_program()
    old = program["packages"].get(name)
    new = {"version": version, "path": path}
    if old == new:
        print("cargo rattle: %s %s is %s already" % (name, version, path))
        return
    behind = _others_in_workspace(here, folder, name, new, old is not None)
    program["packages"][name] = new
    safe_files.write_own(prog, prog.parent, json.dumps(program, indent=2) + "\n")
    print("cargo rattle: added %s %s (%s)" % (name, version, path))
    if type(old) is dict:
        print("  it replaces %s %s (%s) for every package that uses it"
              % (name, old.get("version"), entries._entry_where(old)))
        if "url" in old:
            print("  to go back: cargo rattle add %s" % old["url"])
        elif "git" in old:
            print("  to go back: cargo rattle add --git %s --rev %s %s"
                  % (old["git"], old.get("commit"), name))
    for member, listed in behind:
        print("  the member %s still has %s %s: add this folder there too, since a workspace has "
              "one version of each package" % (index_records.q(member.path), name, workspace._describe(listed)))
    print("  a build reads the folder as it is: there is no sha256 to check")


def _others_in_workspace(here, folder, name, new, replaces):
    """[(member, its entry)] of the other members of the workspace whose entry for the package
    `name` is not the same as `new`, the one for `folder`. Die if one takes it from another place,
    unless `new` replaces an entry: members that share a package can only change it in turn."""
    found = workspace.locate(here)
    if found is None:
        return []
    ws, current = found
    entries = [(m, workspace._member_packages(ws, m).get(name)) for m in ws.members if m is not current]
    new = dict(new, path=Path(os.path.relpath(folder, ws.root)).as_posix())
    behind = [(m, listed) for m, listed in entries if listed not in (None, new)]
    clashes = [(m, listed) for m, listed in behind if listed.get("path") != new["path"]]
    if clashes and not replaces:
        safe_files.die("%s, and a workspace has one version of each package, so %s %s cannot be added here: "
                       "change theirs first. Nothing was changed" % (", and ".join(
                "the member %s has %s %s" % (index_records.q(m.path), name, workspace._describe(listed))
                for m, listed in clashes), name, workspace._describe(new)))
    return behind


def cmd_add(args):
    url = args.url
    if not re.match(r"^(https://|file:///)", url):
        safe_files.die("add takes the archive's URL (https:// or file:///), not %r — an "
                       "index comes later, so until then give the URL, not a name" % url)
    if url.startswith("file:///"):
        path = Path(safe_files.file_url_path(url))
        try:
            if path.stat().st_size > safe_files.MOST_BYTES:
                safe_files.die("the archive is %d bytes; a package can have %d"
                               % (path.stat().st_size, safe_files.MOST_BYTES))
            data = path.read_bytes()
        except OSError as e:
            safe_files.die("could not read %s: %s" % (url, e))
    else:
        # fetch has a time limit and a size limit, and says why a download failed.
        try:
            data = network.fetch(url, safe_files.MOST_BYTES)
        except index_records.Refusal as refusal:
            safe_files.die("refused (%s): %s" % (refusal.code, refusal.detail))
    digest = hashlib.sha256(data).hexdigest()
    # The rules that `publish` and `vendor` apply, so that `add` does not write an entry
    # that `vendor` would refuse: one top folder NAME-VERSION, names that no system reads
    # differently, no link, a manifest of the right form.
    try:
        manifest = archive_reading.read_archive_manifest(data)
    except index_records.Refusal as refusal:
        safe_files.die("refused (%s): %s" % (refusal.code, refusal.detail))
    name, version = manifest.get("name"), manifest.get("version")
    if not name or not version:
        safe_files.die("the manifest inside has no name/version")
    problem = entries._entry_problem(name, version)
    if problem:
        safe_files.die("the manifest inside names %s %s, and %s" % (index_records.q(name), index_records.q(version), problem))

    manifests.write_program_entry(name, {"version": version, "url": url, "sha256": digest})
    print("cargo rattle: added %s %s" % (name, version))
    print("  sha256: %s" % digest)
    print("  wrote the entry into %s; Bazel fetches the archive and checks the"
          " hash at build time, so nothing here has to be believed" % safe_files.PROGRAM_MANIFEST)
