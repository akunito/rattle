# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Workspaces: the root, its members, and the choice of members for a command.

Owns: `workspace` in Rattle.json, and `-p`, `--workspace` and `--exclude`.
Never: building the members (building).
"""

import json
import os
import posixpath
import re
from pathlib import Path

from . import entries, index_records, safe_files

# Workspaces: several programs and packages that share one lock file, as in Cargo.
#
# The root of a workspace is a folder whose `Rattle.json` has the key `workspace`
# (`members`, and `exclude` and `default-members` as in Cargo's [workspace] table). Each
# member is a folder with a `Rattle.json` of its own, which is what Bazel reads: a program
# with `packages`, or a package. The root is only read by this command. crates.bzl refuses
# the key `workspace`, so a root that was a program too could not be built, and the root
# may therefore hold nothing but `workspace`. `Rattle.lock.json` is written at the root,
# for all members. A workspace has one version of each package, as a program does
# (rfcs/0157-packages.md, "Versions"): two members that list one package differently are
# refused.

WORKSPACE_KEYS = ("members", "exclude", "default-members")
_GLOB_CHARS = re.compile(r"[*?\[]")
_DRIVE = re.compile(r"[A-Za-z]:")


class Member:
    """One member of a workspace: its folder, its path from the root with slashes, and
    its manifest as a dictionary. `name` is the manifest's `name`, if it has one (a
    program has none), and `label` is what `-p` and messages call it."""

    def __init__(self, path, folder, data):
        self.path, self.folder, self.data = path, folder, data
        self.name = data["name"] if type(data.get("name")) is str else None
        self.label = self.name or path

    @property
    def manifest_path(self):
        return self.folder / safe_files.MANIFEST


class Workspace:
    def __init__(self, root, members, default, excluded):
        self.root, self.members = root, members
        self.default, self.excluded = default, excluded


def _json_object(path):
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        safe_files.die("%s is not valid JSON: %s" % (path, e))
    if type(data) is not dict:
        safe_files.die("%s is not a JSON object" % path)
    return data


def _member_pattern(text, key, where):
    """A path or glob of `workspace.KEY` in the form that Cargo's members have: relative,
    with slashes, and not leaving the root."""
    if type(text) is not str or not text:
        safe_files.die("`workspace.%s` of %s has to be a list of folder names, as text" % (key, where))
    parts = text.split("/")
    if text.startswith("/") or _DRIVE.match(text) or "\\" in text or "" in parts[:-1]:
        safe_files.die("`workspace.%s` of %s has %s, which is not a relative path with slashes"
                       % (key, where, index_records.q(text)))
    if ".." in parts:
        safe_files.die("`workspace.%s` of %s has %s, which leaves the folder of the workspace"
                       % (key, where, index_records.q(text)))
    return posixpath.normpath(text)


def _inside(root, folder, text):
    """`folder` (resolved), or die if it is not inside `root`: a member that is a link
    to some other place would put that place's files in the lock."""
    resolved = folder.resolve()
    if resolved != root and root not in resolved.parents:
        safe_files.die("the member %s is not inside the workspace folder %s (it resolves to %s)"
                       % (index_records.q(text), root, resolved))
    return resolved


def _expand(root, pattern, must_exist):
    """The folders that PATTERN names below ROOT, sorted. A pattern with `*`, `?` or `[`
    is a glob, and the folders it matches that hold no manifest are not members. A path
    without those has to be a folder with a manifest if `must_exist`."""
    if _GLOB_CHARS.search(pattern):
        hidden = any(part.startswith(".") for part in pattern.split("/"))
        found = []
        for path in sorted(root.glob(pattern)):
            parts = path.relative_to(root).parts
            if path.is_dir() and (hidden or not any(p.startswith(".") for p in parts)):
                found.append(path)
        return found
    folder = root / pattern
    if must_exist and not folder.is_dir():
        safe_files.die("the member %s is not a folder in %s" % (index_records.q(pattern), root))
    return [folder]


def load_workspace(root):
    """The workspace whose root folder is ROOT, with its members found and checked, or die."""
    root = Path(root).resolve()
    where = str(root / safe_files.MANIFEST)
    data = _json_object(root / safe_files.MANIFEST)
    extra = sorted(set(data) - {"workspace"})
    if extra:
        safe_files.die("%s has %s next to `workspace`; the root of a workspace holds nothing else, "
                       "because crates.bzl refuses the key `workspace`: put a program or package in a "
                       "member folder" % (where, ", ".join("`%s`" % k for k in extra)))
    table = data["workspace"]
    if type(table) is not dict:
        safe_files.die("`workspace` of %s has to be an object" % where)
    for key in sorted(set(table) - set(WORKSPACE_KEYS)):
        safe_files.die("`workspace` of %s has the unknown key `%s`; it takes %s"
                       % (where, key, ", ".join("`%s`" % k for k in WORKSPACE_KEYS)))
    lists = {}
    for key in WORKSPACE_KEYS:
        value = table.get(key, [])
        if type(value) is not list:
            safe_files.die("`workspace.%s` of %s has to be a list" % (key, where))
        lists[key] = [_member_pattern(t, key, where) for t in value]
    if "members" not in table:
        safe_files.die("`workspace` of %s needs `members`, a list of folders or globs" % where)

    excluded = set()
    for pattern in lists["exclude"]:
        excluded.update(_inside(root, f, pattern) for f in _expand(root, pattern, False))
    seen, folders = {}, {}
    for pattern in lists["members"]:
        explicit = not _GLOB_CHARS.search(pattern)
        for folder in _expand(root, pattern, True):
            if not (folder / safe_files.MANIFEST).is_file():
                if explicit:
                    safe_files.die("the member %s has no %s" % (index_records.q(pattern), safe_files.MANIFEST))
                continue
            resolved = _inside(root, folder, pattern)
            if resolved == root:
                safe_files.die("the member %s is the root itself; the root of a workspace is not a "
                               "member" % index_records.q(pattern))
            if resolved in excluded:
                continue
            if explicit:
                if resolved in seen:
                    safe_files.die("the member %s is listed twice (as %s and as %s)"
                                   % (index_records.q(pattern), index_records.q(seen[resolved]), index_records.q(pattern)))
                seen[resolved] = pattern
            folders[resolved] = None
    members, names = [], {}
    for folder in sorted(folders):
        path = folder.relative_to(root).as_posix()
        data = _json_object(folder / safe_files.MANIFEST)
        if "workspace" in data:
            safe_files.die("the member %s has a `workspace` of its own; a workspace has one root"
                           % index_records.q(path))
        member = Member(path, folder, data)
        if member.name is not None:
            if member.name in names:
                safe_files.die("the members %s and %s are both named %s"
                               % (index_records.q(names[member.name]), index_records.q(path), index_records.q(member.name)))
            names[member.name] = path
        members.append(member)
    if not members:
        safe_files.die("the workspace of %s has no member: no folder of `members` has a %s"
                       % (where, safe_files.MANIFEST))
    by_path = {m.path: m for m in members}
    default = []
    for pattern in lists["default-members"]:
        if pattern not in by_path:
            safe_files.die("`default-members` of %s names %s, which is not a member" % (where, index_records.q(pattern)))
        default.append(by_path[pattern])
    return Workspace(root, members, default or members, excluded)


def find_workspace_root(folder):
    """The nearest folder at or above FOLDER whose manifest has `workspace`, or None. A
    manifest that cannot be read is passed over."""
    folder = Path(folder).resolve()
    for candidate in [folder] + list(folder.parents):
        path = candidate / safe_files.MANIFEST
        if not path.is_file():
            continue
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if type(data) is dict and "workspace" in data:
            return candidate
    return None


def locate(folder):
    """(workspace, member) when FOLDER is the root of a workspace (member None) or one of
    its members, and None when it is a program or package of its own. A folder below a
    workspace that is neither a member nor excluded is an error, as in Cargo."""
    folder = Path(folder).resolve()
    if not (folder / safe_files.MANIFEST).is_file():
        return None
    root = find_workspace_root(folder)
    if root is None:
        return None
    ws = load_workspace(root)
    if folder == root:
        return ws, None
    for member in ws.members:
        if member.folder == folder:
            return ws, member
    if any(folder == e or e in folder.parents for e in ws.excluded):
        return None
    safe_files.die("%s is below the workspace %s but is not one of its members: add it to `members`, "
                   "or to `exclude`" % (folder, ws.root / safe_files.MANIFEST))


def _describe(entry):
    return "%s from %s" % (entry.get("version", "?"), entries._entry_where(entry))


def workspace_packages(ws):
    """The `packages` of all members as one object, with each `path` made relative to the
    root. A package that two members list differently is an error, with every such package
    named."""
    merged, first, clashes = {}, {}, []
    for member in ws.members:
        listed = member.data.get("packages", {})
        if type(listed) is not dict:
            safe_files.die("`packages` of %s has to be an object" % member.manifest_path)
        for name in sorted(listed):
            entry = listed[name]
            if type(entry) is not dict or type(entry.get("version")) is not str:
                safe_files.die("the entry for %r in `packages` of %s needs a `version` text"
                               % (name, member.manifest_path))
            entry = dict(entry)
            if "path" in entry:
                try:
                    entry["path"] = Path(os.path.relpath(
                        (member.folder / str(entry["path"])).resolve(), ws.root)).as_posix()
                except ValueError:
                    safe_files.die("the `path` of %s in %s is on another drive than the workspace"
                                   % (name, member.manifest_path))
            if name not in merged:
                merged[name], first[name] = entry, member
            elif merged[name] != entry:
                clashes.append("%s: %s has %s, and %s has %s" % (
                    name, first[name].label, _describe(merged[name]), member.label,
                    _describe(entry)))
    if clashes:
        safe_files.die("the members disagree about %d package(s); a workspace has one version of each, "
                       "as a program does:\n%s" % (len(clashes), "\n".join("  " + c for c in clashes)))
    return merged


def select_members(ws, current, args):
    """The members that `--workspace`, `-p` and `--exclude` of ARGS name. With none of
    them: the member that you are in, and at the root the `default-members`."""
    def find(spec):
        for member in ws.members:
            if spec == member.name:
                return member
        for member in ws.members:
            if spec == member.path:
                return member
        safe_files.die("no member %s in the workspace %s; its members are: %s"
                       % (index_records.q(spec), ws.root, ", ".join(m.label for m in ws.members)))

    if args.exclude and not args.workspace:
        safe_files.die("--exclude needs --workspace")
    if args.workspace and args.package:
        safe_files.die("--workspace and --package cannot be used together")
    if args.package:
        chosen = list(dict.fromkeys(find(s) for s in args.package))
    elif args.workspace:
        left = {find(s) for s in args.exclude}
        chosen = [m for m in ws.members if m not in left]
    elif current is not None:
        chosen = [current]
    else:
        chosen = list(ws.default)
    if not chosen:
        safe_files.die("no member is left after --exclude")
    return chosen


def check_standalone_selection(folder, args):
    """Outside a workspace, `--workspace` is the program itself, and `-p NAME` has to name
    it; `--exclude` is as in a workspace."""
    if args.exclude and not args.workspace:
        safe_files.die("--exclude needs --workspace")
    if args.workspace and args.package:
        safe_files.die("--workspace and --package cannot be used together")
    if args.workspace and args.exclude:
        safe_files.die("--exclude names no member: %s is not in a workspace" % Path(folder).resolve())
    if args.package:
        path = Path(folder) / safe_files.MANIFEST
        if not path.is_file():
            safe_files.die("-p needs a %s in %s" % (safe_files.MANIFEST, Path(folder).resolve()))
        name = _json_object(path).get("name")
        for spec in args.package:
            if spec != name:
                safe_files.die("no package %s here: %s is not in a workspace, and its package is %s"
                               % (index_records.q(spec), Path(folder).resolve(),
                                  index_records.q(name) if type(name) is str else "not named"))
