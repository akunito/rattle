# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""The graph of a package or a workspace and everything it depends on.

Owns: walking it, and the refusal of a circle or of two versions.
Never: printing it (metadata, dependency_tree) or locking it (lockfile).
"""

from pathlib import Path

from . import dependencies, safe_files, workspace


def _workspace_graph(ws, current, archives):
    """What `read_graph` gives for a workspace: the packages of all members as one list,
    and each member's own direct dependencies. `root` is the member that you are in, or,
    at the root of the workspace, all of the members' dependencies together."""
    merged = workspace.workspace_packages(ws)
    problems = []
    loaded = {n: dependencies._load_dependency(n, merged[n], ws.root, archives, problems)
              for n in sorted(merged)}
    nodes = _nodes(loaded, problems)
    members = []
    for member in ws.members:
        data = member.data
        package = dependencies._package_info(data, member.manifest_path) \
            if "name" in data or "version" in data else None
        own = data.get("packages", {})
        members.append({"path": member.path, "name": member.name, "package": package,
                        "manifest_path": dependencies._posix(member.manifest_path),
                        "dependencies": _direct_edges(data, package, own, loaded,
                                                      member.manifest_path)})
    if current is not None:
        mine = next(m for m in members if m["path"] == current.path)
        root = {"manifest_path": mine["manifest_path"], "package": mine["package"],
                "dependencies": mine["dependencies"]}
    else:
        together = {}
        for member in members:
            for edge in member["dependencies"]:
                if edge["name"] not in together or together[edge["name"]]["req"] is None:
                    together[edge["name"]] = edge
        root = {"manifest_path": dependencies._posix(ws.root / safe_files.MANIFEST), "package": None,
                "dependencies": [together[n] for n in sorted(together)]}
    return {"format_version": dependencies.METADATA_FORMAT_VERSION, "root": root,
            "workspace": {"root": dependencies._posix(ws.root), "members": members,
                          "default_members": [m.path for m in ws.default]},
            "packages": nodes, "problems": problems}


def _nodes(loaded, problems):
    """The packages of `loaded` (name to `_load_dependency`'s answer) as the nodes that
    `metadata` prints: each with its crates and its dependencies, or None for both when
    its own manifest is not here."""
    nodes = []
    for name, info in loaded.items():
        manifest = info.pop("manifest")
        crates = requires = deps = None
        if manifest is not None:
            crates = sorted(manifest["crates"]) if type(manifest.get("crates")) is dict else []
            requires = manifest.get("requires") or {}
            if type(requires) is not dict or any(type(v) is not str for v in requires.values()):
                problems.append({"package": name, "message": "`requires` is not an object "
                                 "of version texts"})
                requires = {}
            deps = dependencies._edges(requires, loaded)
        info.update(crates=crates, dependencies=deps)
        nodes.append(info)
    return nodes


def _direct_edges(data, package, names, loaded, where):
    """The dependencies that the manifest `data` names itself: its `requires`, or, when
    it has none, every package in `names` (a program that lists no `requires` needs all
    of its packages)."""
    requires = package["requires"] if package else data.get("requires")
    if requires is None:
        return [{"name": n, "req": None, "found": True, "compatible": None}
                for n in sorted(names)]
    if type(requires) is dict and all(type(v) is str for v in requires.values()):
        return dependencies._edges(requires, loaded)
    safe_files.die("`requires` of %s has to be an object of version texts" % where)


def read_graph(folder, *archives):
    """The package in FOLDER, and every package of its `packages`, as a dictionary
    that `metadata` prints. Reads only local files, archives also from the folders
    `archives` (None is none). In a workspace, the graph of all of its members (see
    `_workspace_graph`)."""
    archives = [a for a in archives if a is not None]
    found = workspace.locate(folder or ".")
    if found is not None:
        return _workspace_graph(found[0], found[1], archives)
    folder = Path(folder or ".")
    data, manifest_path = dependencies._read_root_manifest(folder)
    packages = data.get("packages", {})
    if type(packages) is not dict:
        safe_files.die("`packages` of %s has to be an object" % manifest_path)
    problems = []
    loaded = {n: dependencies._load_dependency(n, packages[n], folder.resolve(), archives, problems)
              for n in sorted(packages)}
    nodes = _nodes(loaded, problems)
    package = None
    if "name" in data or "version" in data:
        package = dependencies._package_info(data, manifest_path)
    direct = _direct_edges(data, package, loaded, loaded, manifest_path)
    return {"format_version": dependencies.METADATA_FORMAT_VERSION,
            "root": {"manifest_path": dependencies._posix(manifest_path), "package": package,
                     "dependencies": direct},
            "packages": nodes, "problems": problems}
