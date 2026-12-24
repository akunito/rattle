# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Reading the package each dependency entry names, from local files only.

Owns: the package's own fields and its edges to other packages.
Never: the network, or the whole graph (dependency_graph).
"""

import json
import urllib.parse
import urllib.request
from pathlib import Path

from . import archive_reading, entries, index_records, manifests, safe_files, version_numbers

# Reading a package and its dependencies, with no network. `metadata` prints
# what is read here as JSON, and `tree` draws it.
#
# The program's `Rattle.json` lists every package that the build needs, with a
# url and a sha256, or a local `path` (rfcs/0157-packages.md, "Versions"). A
# package's own manifest, inside its archive, says which packages it `requires`.
# Nothing is downloaded. A dependency's own manifest is read only when it is
# already on this machine: a `path` folder, a `file:///` archive, or an archive
# named NAME-VERSION.zip in the folder given by --archives. An archive is used
# only when its sha256 is the one that the entry names. Otherwise the package
# is listed from the program's entry alone, and its status says why.

METADATA_FORMAT_VERSION = 1
# What each status means when a dependency's own manifest is not read.
STATUS_NOTES = {
    "not-fetched": "not fetched",
    "sha256-mismatch": "the archive's sha256 is not the one in the entry",
    "unreadable": "the archive or its manifest could not be read",
}


def _posix(path):
    return Path(path).resolve().as_posix()


def _read_root_manifest(folder):
    """The manifest of FOLDER as a dictionary, and the file it came from."""
    if not folder.is_dir():
        safe_files.die("%s is not a folder" % folder)
    path = folder / safe_files.MANIFEST
    if path.exists():
        return safe_files._manifest_json(path), path
    if (folder / "rattle.toml").exists():
        return manifests.package_manifest(folder)[0], folder / "rattle.toml"
    safe_files.die("no %s and no rattle.toml in %s" % (safe_files.MANIFEST, folder))


def _package_info(manifest, where):
    """name, version, crates and requires of a package manifest, or die."""
    name, version = manifest.get("name"), manifest.get("version")
    if type(name) is not str or type(version) is not str:
        safe_files.die("%s needs a name and a version, both text" % where)
    crates = manifest.get("crates", {})
    requires = manifest.get("requires")
    if requires is not None and (
            type(requires) is not dict
            or any(type(v) is not str for v in requires.values())):
        safe_files.die("`requires` of %s has to be an object of version texts" % where)
    return {"name": name, "version": version,
            "crates": sorted(crates) if type(crates) is dict else [],
            "rattle": manifest.get("rattle"), "requires": requires}


def _archive_manifest(path, sha256):
    """(manifest, status, note) of a local archive whose hash has to be SHA256."""
    try:
        if path.stat().st_size > safe_files.MOST_BYTES:
            return None, "unreadable", "the archive is over %d bytes" % safe_files.MOST_BYTES
        if safe_files.sha256_file(path) != sha256:
            return None, "sha256-mismatch", "%s has another sha256" % path.name
        return archive_reading.read_archive_manifest(path.read_bytes()), "archive", None
    except index_records.Refusal as refusal:
        return None, "unreadable", "%s: %s" % (path.name, refusal.detail)
    except OSError as e:
        return None, "unreadable", "%s: %s" % (path.name, e)


def _load_dependency(name, entry, base, archives, problems):
    """One entry of the program's `packages`, with its own manifest if it is here."""
    if type(entry) is not dict or type(entry.get("version")) is not str:
        safe_files.die("the entry for %r in `packages` needs a `version` text" % name)
    info = {"name": name, "version": entry["version"], "source": None,
            "status": "not-fetched", "local_path": None, "manifest": None}
    if "path" in entry:
        folder = (base / str(entry["path"])).resolve()
        info["source"] = {"kind": "path", "path": entry["path"]}
        try:
            manifest = json.loads((folder / safe_files.MANIFEST).read_text(encoding="utf-8"))
            if type(manifest) is not dict:
                raise ValueError("not a JSON object")
            info.update(status="path", local_path=folder.as_posix(), manifest=manifest)
        except (OSError, ValueError) as e:
            info["status"] = "unreadable"
            problems.append({"package": name, "message": "%s in %s: %s"
                             % (safe_files.MANIFEST, folder.as_posix(), e)})
    elif entries._entry_source(entry) is not None:
        info["source"] = entries._entry_source(entry)
        url = entry.get("url", "")
        why = entries._entry_problem(name, entry["version"])
        if why:
            info["status"] = "unreadable"
            problems.append({"package": name, "message": why})
            candidate = None
        elif url.startswith("file:///"):
            candidate = Path(urllib.request.url2pathname(urllib.parse.urlparse(url).path))
        elif archives is not None:
            candidate = archives / ("%s-%s.zip" % (name, entry["version"]))
        else:
            candidate = None
        if candidate is not None and candidate.is_file():
            manifest, status, note = _archive_manifest(candidate, entry["sha256"])
            info.update(status=status, local_path=candidate.resolve().as_posix()
                        if status == "archive" else None, manifest=manifest)
            if note:
                problems.append({"package": name, "message": note})
    else:
        info["status"] = "unreadable"
        problems.append({"package": name, "message": entries.NO_SOURCE})
    manifest = info["manifest"]
    if manifest is not None and (manifest.get("name") != name
                                 or manifest.get("version") != entry["version"]):
        problems.append({"package": name, "message": "its manifest says %s %s, but the "
                         "entry names %s %s" % (manifest.get("name"), manifest.get("version"),
                                                name, entry["version"])})
        info.update(status="unreadable", manifest=None)
    return info


def _edges(requires, resolved):
    """The dependencies that `requires` names, as a sorted list."""
    edges = []
    for dep in sorted(requires):
        have = resolved.get(dep)
        edges.append({"name": dep, "req": requires[dep], "found": have is not None,
                      "compatible": version_numbers.version_satisfies(have["version"], requires[dep])
                      if have is not None else False})
    return edges
