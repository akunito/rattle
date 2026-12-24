# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle update`: newer versions for the entries of Rattle.json.

Owns: the choice for the whole graph, and the change of the manifest.
Never: comparing two versions (version_numbers).
"""

import json
from pathlib import Path

from . import (
    dependencies,
    dependency_graph,
    entries,
    index_records,
    lockfile,
    package_index,
    safe_files,
    vendor,
    version_numbers,
    workspace,
)

# update: take newer versions of the packages in `packages`, as `cargo update`
# does. `Rattle.json` is the lock (rfcs/0157-packages.md, "Versions"), so the
# command rewrites the `version`, `url` and `sha256` of the entries that move,
# and then `Rattle.lock.json`. What a version requires is read from the index
# (its records hold `requires`, built from the archive's own manifest), so no
# archive is downloaded. A version is "within bounds" when it is compatible with
# the one in the entry: the same first number, or the same first two if that is 0
# (the RFC's rule, `version_satisfies`). A newer first number is a decision for
# the author: change `requires` and `packages` by hand.


class _Resolver:
    """Chooses the version of every package that `update` ends with.

    `movable` are the packages that the index knows at their current version and sha256
    (name -> version); `fixed` are all others of `packages`: a `path` package, one that
    the index does not have, or one whose sha256 is not the index's (name -> (version,
    requires)). `targets` are the movable packages that are to be set to the newest
    version within bounds, `pins` those that are set to one version (`--precise`). Every
    other movable package stays, unless a package that moves needs a newer one: then it
    moves to the least version that meets the need (the RFC's rule), and a package that
    nobody lists yet is added at that version.

    A requirement is only ever a least version, so raising a package never breaks another
    requirement of it, but it may add new ones. That is repeated until nothing changes. If
    a requirement cannot be met within bounds (the other package is fixed, or its newer
    versions have another first number), the version that asks for it is not taken, and
    the next older one is tried."""

    def __init__(self, known, root, movable, fixed, targets, pins):
        self.known, self.root = known, root
        self.movable, self.fixed = dict(movable), dict(fixed)
        self.targets, self.pins = set(targets), dict(pins)
        self.excluded = set()
        self.added = set()

    def newest(self, name):
        """Newest version that `name` may move to, within bounds (the current one if none)."""
        file = self.known.package(name)
        current = self.movable[name]
        better = [v for v in file.versions if version_numbers._usable(file, v) and version_numbers._number(v) > version_numbers._number(current)
                  and version_numbers.version_satisfies(v, current) is True and (name, v) not in self.excluded]
        return max(better, key=version_numbers._number) if better else current

    def requires(self, name, vers):
        if name in self.fixed:
            return self.fixed[name][1]
        return version_numbers._record_requires(version_numbers._release(self.known.package(name), vers), name)

    def settle(self, chosen):
        """Raise packages until every requirement is met. None when done, else (holder,
        reason): a holder, as (name, version) or None for the program, whose requirement
        cannot be met."""
        while True:
            holders = [(None, self.root)] + [
                ((n, v), r) for n, (v, r) in sorted(self.fixed.items())] + [
                ((n, v), self.requires(n, v)) for n, v in sorted(chosen.items())]
            changed = False
            for holder, requires in holders:
                for dep, want in sorted(requires.items()):
                    have = chosen.get(dep) or (self.fixed[dep][0] if dep in self.fixed else None)
                    if have is not None and version_numbers.version_satisfies(have, want) is True:
                        continue
                    who = "the program" if holder is None else "%s %s" % holder
                    if dep in self.fixed or dep in self.pins:
                        return holder, "%s requires %s %s, and %s stays at %s" % (
                            who, dep, want, dep, have)
                    file = self.known.package(dep) if index_records._INDEX_NAME.fullmatch(dep) else None
                    if file is None:
                        return holder, "%s requires %s %s, which the index does not have" % (
                            who, dep, want)
                    fits = [v for v in file.versions if version_numbers._usable(file, v)
                            and (dep, v) not in self.excluded
                            and version_numbers.version_satisfies(v, want) is True
                            and (have is None or version_numbers._same_line(v, have))]
                    if not fits:
                        return holder, ("%s requires %s %s, and no version of %s meets that "
                                        "and is compatible with the %s that is listed or "
                                        "chosen" % (who, dep, want, dep, have))
                    if dep not in self.movable:
                        self.added.add(dep)
                    chosen[dep] = min(fits, key=version_numbers._number)
                    changed = True
            if not changed:
                return None

    def run(self):
        """{name: version} for every movable and added package."""
        while True:
            self.added = set()
            chosen = {}
            for name, current in self.movable.items():
                if name in self.pins:
                    chosen[name] = self.pins[name]
                elif name in self.targets:
                    chosen[name] = self.newest(name)
                else:
                    chosen[name] = current
            blame = self.settle(chosen)
            if blame is None:
                return chosen
            holder, why = blame
            if holder is None or holder[0] not in self.targets or holder[0] in self.pins \
                    or holder[1] == self.movable[holder[0]]:
                raise index_records.Refusal("update-conflict", why)
            self.excluded.add(holder)


def _closure(names, requires_of):
    """`names` and everything they need, directly or not."""
    seen, todo = set(), sorted(names)
    while todo:
        name = todo.pop()
        if name not in seen:
            seen.add(name)
            todo.extend(requires_of(name))
    return seen


class _Known:
    """The package files of the index that `update` reads, each once."""

    def __init__(self, index):
        self.index, self.files = index, {}

    def package(self, name):
        if name not in self.files:
            self.files[name] = package_index.read_package(self.index, name) \
                if index_records._INDEX_NAME.fullmatch(name) else None
        return self.files[name]


def _workspace_root_requires(graph):
    """What the members of a workspace need together: for each package the greatest least
    version that any member asks for, or die if two members ask for versions that no one
    version meets."""
    asked = {}
    for member in graph["workspace"]["members"]:
        for edge in member["dependencies"]:
            if edge["req"] is not None:
                asked.setdefault(edge["name"], {})[member["path"]] = edge["req"]
    root = {}
    for dep, who in sorted(asked.items()):
        top = max(who.values(), key=lambda v: version_numbers._number(v) if index_records._VERS.fullmatch(v) else (-1,))
        keeper = next(path for path, want in sorted(who.items()) if want == top)
        for path, want in sorted(who.items()):
            if index_records._VERS.fullmatch(top) and index_records._VERS.fullmatch(want) and not version_numbers._same_line(top, want):
                safe_files.die("the members need %s in versions that no one version meets: %s asks for "
                               "%s, and %s asks for %s" % (dep, index_records.q(path), want, index_records.q(keeper), top))
        root[dep] = top
    return root


def _member_updates(ws, old_packages, new_packages, new_nodes):
    """(path, new data) of each member whose `packages` the update changes: an entry that
    moved is replaced, and a package that is new and that the member's packages need,
    directly or not, is added."""
    requires = {n["name"]: [d["name"] for d in n["dependencies"]] for n in new_nodes}
    writes = []
    for member in ws.members:
        listed = member.data.get("packages", {})
        if type(listed) is not dict:
            continue
        changed = dict(listed)
        for name, entry in listed.items():
            if "path" not in entry and new_packages.get(name) not in (None, old_packages[name]):
                changed[name] = new_packages[name]
        todo, reached = sorted(listed), set()
        while todo:
            name = todo.pop()
            if name not in reached:
                reached.add(name)
                todo.extend(requires.get(name, []))
        for name in sorted(reached - listed.keys()):
            if name in new_packages and name not in old_packages:
                changed[name] = new_packages[name]
        if changed != listed:
            writes.append((member.manifest_path, {**member.data, "packages": changed}))
    return writes


def plan_update(folder, index, names, precise, recursive):
    """What `update` does to the program, or the workspace, in FOLDER, as (writes, lock,
    lines): the manifests to write, each as (path, dictionary), the new Rattle.lock.json as
    a dictionary, and the messages. Reads the index and local files, and writes nothing."""
    found = workspace.locate(folder)
    if found is not None:
        ws = found[0]
        data, packages = None, workspace.workspace_packages(ws)
    else:
        ws = None
        data, _ = dependencies._read_root_manifest(folder)
        if not (folder / safe_files.MANIFEST).is_file():
            safe_files.die("there is no %s in %s, and `update` has nothing to write to"
                           % (safe_files.MANIFEST, folder))
        packages = data.get("packages", {})
        if type(packages) is not dict:
            safe_files.die("`packages` of %s has to be an object" % safe_files.MANIFEST)
    graph = dependency_graph.read_graph(folder, None)
    lock_path = lockfile.lock_folder(folder) / lockfile.LOCK_FILE
    old_lock = lockfile._read_lock(lock_path)
    lines = []
    for name in names:
        if name not in packages:
            safe_files.die("%s is not in the `packages` of %s" % (name, safe_files.MANIFEST))
    known = _Known(index)
    nodes = {node["name"]: node for node in graph["packages"]}
    movable, fixed, stays = {}, {}, {}
    for name in sorted(packages):
        entry, node = packages[name], nodes[name]
        file = known.package(name) if "url" in entry and safe_files._NAME_OK.match(name) else None
        record = version_numbers._release(file, entry["version"]) if file is not None else None
        if record is not None and record.get("sha256") == entry.get("sha256") \
                and index_records._VERS.fullmatch(entry["version"]):
            movable[name] = entry["version"]
            continue
        if node["dependencies"] is not None:
            requires = {e["name"]: e["req"] for e in node["dependencies"]}
        else:
            old = ({p["name"]: p for p in old_lock["packages"]} if old_lock else {}).get(name)
            if old is None or old.get("version") != node["version"] \
                    or old.get("source") != node["source"] or type(old.get("requires")) is not dict:
                safe_files.die("%s: what it requires is not known: it is not in the index with this "
                               "version and sha256, and its archive is not here (`cargo rattle lock` "
                               "reads it)" % name)
            requires = old["requires"]
        fixed[name] = (entry["version"], requires)
        if "path" in entry:
            stays[name] = "a path dependency"
        elif "git" in entry:
            stays[name] = "a git dependency: `cargo rattle add --git` moves it"
        elif file is None:
            stays[name] = "not in the index"
        elif record is None:
            stays[name] = "its version is not in the index"
        else:
            stays[name] = "its sha256 is not the index's for this version"
        if name in names or (not names and "path" not in entry):
            lines.append("cargo rattle: %s stays at %s (%s)" % (name, entry["version"],
                                                                stays[name]))

    if precise is not None:
        name = names[0]
        if name in fixed:
            safe_files.die("%s cannot be set to a version: %s" % (name, stays[name]))
        file = known.package(name)
        if not index_records._VERS.fullmatch(precise) or version_numbers._release(file, precise) is None:
            safe_files.die("the index has no version %s of %s" % (precise, name))
        if not version_numbers._same_line(precise, movable[name]):
            safe_files.die("%s %s is not compatible with %s, which the entry has: another first number "
                           "is a change of `requires` and `packages` by hand" % (name, precise, movable[name]))
        if precise in file.yanked:
            lines.append("cargo rattle: warning: %s %s is yanked; a yanked version is "
                         "not recommended" % (name, precise))
        pins = {name: precise}
    else:
        pins = {}
    targets = set(names) & movable.keys() if names else set(movable)
    if recursive:
        def needs(name):
            if name in fixed:
                return fixed[name][1]
            return version_numbers._record_requires(version_numbers._release(known.package(name), movable[name]), name)
        targets = _closure(targets, lambda n: [d for d in needs(n) if d in movable or d in fixed]
                           ) & movable.keys()

    if ws is not None:
        root = _workspace_root_requires(graph)
    else:
        root = {e["name"]: e["req"] for e in graph["root"]["dependencies"]
                if e["req"] is not None}
    resolver = _Resolver(known, root, movable, fixed, targets, pins)
    chosen = resolver.run()

    new_packages = dict(packages)
    for name in sorted(chosen):
        vers = chosen[name]
        record = version_numbers._release(known.package(name), vers)
        if name in movable:
            if vers != movable[name]:
                new_packages[name] = version_numbers._record_entry(record, name)
                lines.append("cargo rattle: updating %s %s -> %s" % (name, movable[name], vers))
        else:
            new_packages[name] = version_numbers._record_entry(record, name)
            lines.append("cargo rattle: adding %s %s" % (name, vers))
    for name in sorted(targets - pins.keys()):
        file = known.package(name)
        later = [v for v in file.versions if version_numbers._usable(file, v) and version_numbers._number(v) > version_numbers._number(chosen[name])]
        if later:
            lines.append("cargo rattle: %s stays at %s (latest: %s, which is not within bounds)"
                         % (name, chosen[name], max(later, key=version_numbers._number)))
    if not any(l.startswith(("cargo rattle: updating", "cargo rattle: adding")) for l in lines):
        lines.append("cargo rattle: nothing to update")

    # What an update stops needing stays in `packages`: a program that lists no `requires`
    # needs all its packages, and `update` never takes an entry away.
    if root:
        def needed(versions):
            def below(n):
                if n in fixed:
                    return fixed[n][1]
                return version_numbers._record_requires(version_numbers._release(known.package(n), versions[n]), n)
            return _closure([r for r in root if r in versions],
                            lambda n: [d for d in below(n) if d in versions])
        before = needed({**movable, **{n: v for n, (v, _r) in fixed.items()}})
        after = needed({**chosen, **{n: v for n, (v, _r) in fixed.items()}})
        for name in sorted(before - after):
            lines.append("cargo rattle: note: %s is no longer required by the program or by any "
                         "package; it stays in `packages`" % name)

    new_nodes = []
    for name in sorted(new_packages):
        entry = new_packages[name]
        if "path" in entry:
            source = {"kind": "path", "path": entry["path"]}
        else:
            source = entries._entry_source(entry)
        if name in fixed:
            requires = fixed[name][1]
        else:
            requires = version_numbers._record_requires(version_numbers._release(known.package(name), entry["version"]), name)
        new_nodes.append({"name": name, "version": entry["version"], "source": source,
                          "dependencies": [{"name": d, "req": requires[d]}
                                           for d in sorted(requires)]})
    shaped = {"packages": new_nodes, "root": graph["root"]}
    if ws is not None:
        shaped["workspace"] = graph["workspace"]
    lock, _ = lockfile._lock_from_graph(shaped, None, False)
    problems = lockfile._lock_problems(lock)
    if problems:
        safe_files.die("the updated packages would not meet their requirements; nothing was changed:\n%s"
                       % "\n".join("  " + p for p in problems))
    if ws is not None:
        return _member_updates(ws, packages, new_packages, new_nodes), lock, lines
    return ([(folder / safe_files.MANIFEST, {**data, "packages": new_packages})]
            if new_packages != packages else []), lock, lines


def cmd_update(args):
    manifest_file = Path(args.manifest_path or safe_files.MANIFEST)
    if manifest_file.name != safe_files.MANIFEST or not manifest_file.is_file():
        safe_files.die(vendor.no_program_manifest(args.manifest_path, manifest_file))
    folder = manifest_file.parent.resolve()  # its own folder, also when the manifest is a link
    names = list(dict.fromkeys(args.package + args.spec))
    if args.precise is not None and (len(names) != 1 or args.recursive):
        safe_files.die("--precise needs exactly one NAME, and cannot be used with --recursive")
    if args.recursive and not names:
        safe_files.die("--recursive needs at least one NAME: without one, every package is updated")
    writes, lock, lines = plan_update(folder, package_index.IndexSource(args.index), names,
                                      args.precise, args.recursive)
    for line in lines:
        print(line)
    if args.dry_run:
        print("cargo rattle: warning: not writing %s or %s, because of --dry-run"
              % (safe_files.MANIFEST, lockfile.LOCK_FILE))
        return
    path = lockfile.lock_folder(folder) / lockfile.LOCK_FILE
    for file in [file for file, _data in writes] + [path]:  # all, before the first is changed
        safe_files.own_file(file, path.parent)
    for file, data in writes:
        safe_files.write_own(file, path.parent, json.dumps(data, indent=2) + "\n")
        print("cargo rattle: wrote %s" % file.relative_to(path.parent).as_posix())
    text = lockfile._lock_text(lock)
    if path.is_file() and path.read_text(encoding="utf-8") == text:
        print("cargo rattle: %s is unchanged (%d package(s))" % (lockfile.LOCK_FILE, len(lock["packages"])))
    else:
        safe_files.write_own(path, path.parent, text)
        print("cargo rattle: wrote %s (%d package(s))" % (lockfile.LOCK_FILE, len(lock["packages"])))
