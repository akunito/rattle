# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle remove`: takes dependencies out of Rattle.json.

Owns: which manifest changes, and the names that are taken out.
Never: adding (add_dependency), or removing build output (clean_target).
"""

import json
from pathlib import Path

from . import dependency_graph, index_records, lockfile, safe_files, workspace


def _removal_manifest(args):
    """(manifest file, workspace or None) that `remove` changes: the one here, or that of
    the workspace member that `-p` names. One file, as `cargo remove` changes one."""
    here = Path.cwd()
    if not (here / safe_files.MANIFEST).is_file():
        safe_files.die("no %s in %s" % (safe_files.MANIFEST, here))
    found = workspace.locate(here)
    if found is None:
        name = safe_files._json_object(here / safe_files.MANIFEST).get("name")
        if args.package is not None and args.package != name:
            safe_files.die("no package %s here: %s is not in a workspace" % (index_records.q(args.package), here))
        return here / safe_files.MANIFEST, None
    ws, member = found
    if args.package is not None:
        member = next((m for m in ws.members if m.name == args.package), None) or \
            next((m for m in ws.members if m.path == args.package), None)
        if member is None:
            safe_files.die("no member %s in the workspace %s; its members are: %s"
                           % (index_records.q(args.package), ws.root, ", ".join(m.label for m in ws.members)))
    if member is None:
        safe_files.die("this is the root of a workspace, which lists no packages: name the member to "
                       "change with -p; its members are: %s" % ", ".join(m.label for m in ws.members))
    return member.manifest_path, ws


def cmd_remove(args):
    """Take packages out of `packages` and `requires`, or change nothing at all. An entry
    that another listed package needs stays, since a build would stop without it, and so does
    one that another member of the workspace needs and does not list: they have one lock."""
    path, ws = _removal_manifest(args)
    data = safe_files._json_object(path)
    packages, requires = data.get("packages", {}), data.get("requires", {})
    for key, value in (("packages", packages), ("requires", requires)):
        if type(value) is not dict:
            safe_files.die("`%s` of %s has to be an object" % (key, path))
    names = list(dict.fromkeys(args.name))
    absent = [n for n in names if n not in packages and n not in requires]
    if absent:
        listed = sorted(set(packages) | set(requires))
        safe_files.die("%s has no dependency %s; it lists %s. Nothing was changed"
                       % (path, ", ".join(index_records.q(n) for n in absent), ", ".join(listed) or "none"))

    # What each package that stays requires: from its own manifest if that is on this
    # machine, else from the lock file, if it is about the same version and source.
    archives = Path(args.archives) if args.archives else None
    old = lockfile._read_lock(lockfile.lock_folder(path.parent) / lockfile.LOCK_FILE)
    known = {p["name"]: p for p in old["packages"]} if old else None
    graph = lockfile._lock_from_graph(dependency_graph.read_graph(path.parent, archives), known, False)[0]
    needs = {p["name"]: p["requires"] for p in graph["packages"]}
    others = [m for m in ws.members if m.manifest_path != path] if ws else []
    elsewhere = {n for m in others for n in m.data.get("packages", {})}  # listed there too

    def users(name):
        """What still needs the entry `name` of this manifest when the entries `gone` are out."""
        found = sorted(p for p in packages if p not in gone and p != name
                       and name in (needs.get(p) or {}))
        for member in others if name not in elsewhere else ():
            if name in (member.data.get("requires") or {}):
                found.append("the member %s" % index_records.q(member.path))
            found += ["%s (which the member %s lists)" % (p, index_records.q(member.path))
                      for p in sorted(member.data.get("packages", {}))
                      if (p not in packages or p in gone) and name in (needs.get(p) or {})]
        return found

    # An entry stays while a package that stays needs it. Keeping one can keep another.
    gone = {n for n in names if n in packages}
    while True:
        kept = {n for n in gone if users(n)}
        if not kept:
            break
        gone -= kept
    # Only `requires` can lose a name that is still needed; with no such line there is
    # nothing to take away.
    stuck = [n for n in names if n not in gone and n not in requires]
    if stuck:
        safe_files.die("%d of these are still needed; remove what needs them too, or keep them. Nothing "
                       "was changed:\n%s" % (len(stuck), "\n".join(
                "  %s is required by %s" % (n, ", ".join(users(n))) for n in stuck)))

    lines = []
    for name in names:
        where = [k for k, has in (("packages", name in gone), ("requires", name in requires))
                 if has]
        lines.append("cargo rattle: removing %s from %s"
                     % (name, " and ".join("`%s`" % k for k in where)))
        if name in packages and name not in gone:
            lines.append("  it stays in `packages`: %s requires it" % ", ".join(users(name)))
    for name in gone:
        del packages[name]
    for name in names:
        requires.pop(name, None)
    freed = {d for n in gone for d in (needs.get(n) or {}) if d in packages}
    unknown = sorted(p for p in set(packages) | (elsewhere if (gone | freed) - elsewhere else set())
                     if needs.get(p) is None)
    if gone and unknown:
        lines.append("cargo rattle: warning: what %s requires is not known here, so it may "
                     "still need what was removed; --archives or `cargo rattle lock` can tell"
                     % ", ".join(unknown))
    unused = sorted(d for d in freed if d not in requires and not users(d))
    if unused and not unknown:
        lines.append("cargo rattle: note: no listed package requires %s any more; if you do "
                     "not use it either, remove it too" % ", ".join(unused))
    for line in lines:
        print(line)
    if args.dry_run:
        print("cargo rattle: warning: not writing %s, because of --dry-run" % safe_files.MANIFEST)
        return
    safe_files.write_own(path, ws.root if ws else path.parent, json.dumps(data, indent=2) + "\n")
    print("cargo rattle: wrote %s" % (path.relative_to(ws.root).as_posix() if ws else path.name))
    if gone:
        print("  take it out of `use_repo` in MODULE.bazel and out of `deps` too, if it is there")
    if old is not None:
        print("  %s is not changed: run `cargo rattle lock`" % lockfile.LOCK_FILE)
