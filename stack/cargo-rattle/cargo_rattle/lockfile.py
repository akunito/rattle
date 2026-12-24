# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Rattle.lock.json: written by `cargo rattle lock`, checked by `--locked`.

Owns: the file's format and the comparison with the graph.
Never: choosing newer versions (update_dependencies).
"""

import json
import tempfile
from pathlib import Path

from . import dependency_graph, index_records, safe_files, unpacking, version_numbers, workspace

# The lock file: `cargo rattle lock` writes `Rattle.lock.json` beside the
# program's `Rattle.json`, and `--locked` checks that the two still agree.
#
# `packages` in `Rattle.json` is what a build reads, and it already pins each
# package by version and sha256 (rfcs/0157-packages.md, "Versions"). It cannot
# hold more: `crates.bzl` refuses any other key. What it lacks is the part that
# is only in the archives: which packages each one `requires`. The lock file
# records that, so that the graph and its check need no archive. A build never
# reads the lock file, so a wrong lock cannot change a build; it can only make
# `--locked` refuse.

LOCK_FILE = "Rattle.lock.json"
LOCK_FORMAT_VERSION = 1


def _lock_problems(lock):
    """What is wrong with the choice of versions in LOCK, as the build sees it: a
    required package that is not listed, or listed with a version too old."""
    versions = {p["name"]: p["version"] for p in lock["packages"]}
    problems = []
    holders = [("the program", lock["requires"])] if not lock.get("members") else []
    holders += [("the member %s" % index_records.q(m["path"]), m["requires"]) for m in lock.get("members", [])]
    holders += [(p["name"], p["requires"]) for p in lock["packages"]]
    for holder, requires in holders:
        for dep, want in sorted(requires.items()):
            if dep not in versions:
                problems.append("%s requires %s %s, and `packages` has no %s"
                                % (holder, dep, want, dep))
            elif version_numbers.version_satisfies(versions[dep], want) is not True:
                problems.append("%s requires %s %s, and `packages` lists %s"
                                % (holder, dep, want, versions[dep]))
    return problems


def _lock_from_graph(graph, known, comparing):
    """(lock, names) from a graph of `read_graph`: the lock as a dictionary, and the
    names of the packages whose `requires` are unknown, because their archive is
    not here and `known` (a lock read earlier, or None) does not have them. When
    `comparing`, a package of `known` with another version or source is not
    unknown: the comparison reports that change, and what it requires is not asked."""
    packages, unknown = [], []
    for node in graph["packages"]:
        requires = None
        if node["dependencies"] is not None:
            requires = {e["name"]: e["req"] for e in node["dependencies"]}
        else:
            old = (known or {}).get(node["name"])
            old_source = old.get("source") if old is not None else None
            # The sha256 fixes the archive, so what it requires is fixed with it: a
            # moved archive (another url, the same bytes) keeps its entry.
            same = old is not None and old.get("version") == node["version"] \
                and type(old_source) is dict \
                and old_source.get("kind") == node["source"].get("kind") \
                and old_source.get("kind") != "path" \
                and old_source.get("sha256") == node["source"].get("sha256")
            if old is not None and (same or comparing) and type(old.get("requires")) is dict:
                requires = old["requires"]
            else:
                unknown.append(node["name"])
        packages.append({"name": node["name"], "version": node["version"],
                         "source": node["source"], "requires": requires})
    wanted = {e["name"]: e["req"] for e in graph["root"]["dependencies"]
              if e["req"] is not None}
    lock = {"format_version": LOCK_FORMAT_VERSION, "requires": wanted}
    if "workspace" in graph:
        # One lock for the workspace: what each member requires, since there is no program.
        lock["requires"] = {}
        lock["members"] = [
            {"path": m["path"], "requires": {e["name"]: e["req"] for e in m["dependencies"]
                                             if e["req"] is not None}}
            for m in sorted(graph["workspace"]["members"], key=lambda m: m["path"])]
    lock["packages"] = packages
    return lock, unknown


def _read_lock(path):
    """The lock file at PATH as a dictionary, or die. None if there is none."""
    if not path.is_file():
        return None
    try:
        lock = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        safe_files.die("%s is not valid JSON: %s; run `cargo rattle lock` to write it again"
                       % (path, e))
    if type(lock) is not dict or lock.get("format_version") != LOCK_FORMAT_VERSION:
        safe_files.die("%s is not a lock file of format_version %d, which is the one this command "
                       "reads" % (path, LOCK_FORMAT_VERSION))
    if type(lock.get("packages")) is not list or type(lock.get("requires")) is not dict \
            or any(type(p) is not dict or type(p.get("name")) is not str
                   for p in lock["packages"]) \
            or ("members" in lock and (type(lock["members"]) is not list or any(
                type(m) is not dict or type(m.get("path")) is not str
                or type(m.get("requires")) is not dict for m in lock["members"]))):
        safe_files.die("%s is not a lock file that this command wrote; run `cargo rattle lock` to "
                       "write it again" % path)
    return lock


def _lock_differences(old, new):
    """Lines that say how the lock file OLD differs from the lock NEW that the
    manifest gives. Empty when they are the same."""
    lines = []
    if old["requires"] != new["requires"]:
        lines.append("the program's `requires` is %s in the lock, and %s in %s"
                     % (json.dumps(old["requires"], sort_keys=True),
                        json.dumps(new["requires"], sort_keys=True), safe_files.MANIFEST))
    old_members = {m["path"]: m for m in old.get("members", [])}
    new_members = {m["path"]: m for m in new.get("members", [])}
    for path in sorted(new_members.keys() - old_members.keys()):
        lines.append("the member %s is in the workspace and not in the lock" % index_records.q(path))
    for path in sorted(old_members.keys() - new_members.keys()):
        lines.append("the member %s is in the lock and not in the workspace" % index_records.q(path))
    for path in sorted(old_members.keys() & new_members.keys()):
        if old_members[path]["requires"] != new_members[path]["requires"]:
            lines.append("the member %s: `requires` is %s in the lock, and %s in its %s"
                         % (index_records.q(path), json.dumps(old_members[path]["requires"], sort_keys=True),
                            json.dumps(new_members[path]["requires"], sort_keys=True), safe_files.MANIFEST))
    have = {p["name"]: p for p in old["packages"]}
    want = {p["name"]: p for p in new["packages"]}
    for name in sorted(want.keys() - have.keys()):
        lines.append("%s is in %s and not in the lock" % (name, safe_files.MANIFEST))
    for name in sorted(have.keys() - want.keys()):
        lines.append("%s is in the lock and not in %s" % (name, safe_files.MANIFEST))
    for name in sorted(want.keys() & have.keys()):
        for key in ("version", "source", "requires"):
            if have[name].get(key) != want[name][key]:
                lines.append("%s: %s is %s in the lock, and %s in %s"
                             % (name, key, json.dumps(have[name].get(key), sort_keys=True),
                                json.dumps(want[name][key], sort_keys=True),
                                "its archive" if key == "requires" else safe_files.MANIFEST))
    return lines


def _fresh_lock(folder, archives, offline, fetch, known, comparing=False):
    """The lock that the manifest in FOLDER gives, or die with every reason it can't be
    made. With `fetch`, an archive that is not here is taken as `vendor` takes it
    (a download, unless `offline`). `known`: the lock file now on disk, for what no
    archive here can say."""
    problems = []
    with tempfile.TemporaryDirectory() as tmp:
        graph = dependency_graph.read_graph(folder, archives)
        if fetch:
            staged = False
            for node in graph["packages"]:
                if node["status"] != "not-fetched" or node["source"]["kind"] == "path":
                    continue
                entry = {**node["source"], "version": node["version"]}
                body, why = unpacking._vendor_fetch(node["name"], entry, archives, offline)
                if body is None:
                    # Offline, the old lock may still say what is required.
                    if not (offline and known is not None):
                        problems.append("%s: %s" % (node["name"], why))
                    continue
                (Path(tmp) / ("%s-%s.zip" % (node["name"], node["version"]))
                 ).write_bytes(body)
                staged = True
            if staged:
                graph = dependency_graph.read_graph(folder, archives, Path(tmp))
    problems += ["%s: %s" % (p["package"], p["message"]) for p in graph["problems"]]
    lock, unknown = _lock_from_graph(graph, known, comparing)
    for name in unknown:
        if not any(p.startswith(name + ":") for p in problems):
            problems.append("%s: its archive is not here, so what it requires is "
                            "not known" % name)
    if not problems:
        problems = _lock_problems(lock)
    if problems:
        safe_files.die("the packages cannot be locked; %d problem(s):\n%s"
                       % (len(problems), "\n".join("  " + p for p in problems)))
    return lock


def lock_folder(folder):
    """The folder that holds the lock file for FOLDER: the root of its workspace, or
    FOLDER itself."""
    found = workspace.locate(folder or ".")
    return found[0].root if found is not None else Path(folder or ".").resolve()


def _lock_text(lock):
    return json.dumps(lock, indent=2) + "\n"


def check_locked(folder, archives):
    """Die unless the lock file beside the manifest in FOLDER agrees with it. Reads
    local files only: what an archive that is not here requires is taken from the
    lock, which its sha256 makes safe (an archive that is here is read, and has to
    agree)."""
    path = lock_folder(folder) / LOCK_FILE
    old = _read_lock(path)
    if old is None:
        safe_files.die("--locked needs %s, and there is none in %s; run `cargo rattle lock` first"
                       % (LOCK_FILE, path.parent))
    known = {p["name"]: p for p in old["packages"]}
    new = _fresh_lock(folder, archives, True, False, known, True)
    differences = _lock_differences(old, new)
    if differences:
        safe_files.die("%s is out of date, and --locked does not change it; run `cargo rattle "
                       "lock`:\n%s" % (path, "\n".join("  " + d for d in differences)))
    return path


def cmd_lock(args):
    folder = Path(args.folder or ".")
    archives = Path(args.archives) if args.archives else None
    if args.locked:
        path = check_locked(folder, archives)
        print("cargo rattle: %s is up to date" % path.name)
        return
    path = lock_folder(folder) / LOCK_FILE
    old = _read_lock(path) if (args.offline and path.is_file()) else None
    known = {p["name"]: p for p in old["packages"]} if old else None
    lock = _fresh_lock(folder, archives, args.offline, True, known)
    text = _lock_text(lock)
    safe_files.own_file(path, path.parent)
    if path.is_file() and path.read_text(encoding="utf-8") == text:
        print("cargo rattle: %s is unchanged (%d package(s))" % (path.name, len(lock["packages"])))
        return
    safe_files.write_own(path, path.parent, text)
    print("cargo rattle: wrote %s (%d package(s))" % (path.name, len(lock["packages"])))
