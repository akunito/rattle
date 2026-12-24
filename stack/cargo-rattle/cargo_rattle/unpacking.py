# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""The archive of a dependency, fetched, checked and unpacked into a folder.

Owns: the check of its sha256 and of each path in it before anything is written.
Never: choosing the dependency, or keeping the copy (vendor).
"""

import hashlib
import io
import tempfile
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

from . import archive_reading, entries, git_packages, index_records, network, safe_files


def git_archive(name, entry):
    """The archive that a git entry names, as bytes: its folder in its commit, packed."""
    why = git_packages._git_entry_problem(entry)
    if why:
        raise index_records.Refusal("git-entry", why)
    folder = entry.get("folder", "")
    with tempfile.TemporaryDirectory(prefix="cargo-rattle-git-") as tmp:
        repo = git_packages._GitRepo(entry["git"], tmp)
        if repo.resolve(rev=entry["commit"]) != entry["commit"]:
            raise index_records.Refusal("git-entry", "its `commit` %s is not a commit" % entry["commit"])
        files = repo.files(entry["commit"])
        for at, manifest in repo.packages(files):
            if at == folder and manifest["name"] == name:
                return repo.archive(files, folder, manifest)
    raise index_records.Refusal("git-entry", "%s of the commit has no package %s" % (
        "the folder " + index_records.q(folder) if folder else "the root", name))


def _vendor_fetch(name, entry, archives, offline):
    """(bytes, None) of the archive that an entry names, or (None, why). The
    archive is taken from a `file:///` url, then from NAME-VERSION.zip in the
    `archives` folder, then downloaded (unless `offline`), with the limits of
    `fetch`, or for a git entry packed from its commit. Its sha256 has to be the entry's. Nothing is written."""
    why = entries._entry_problem(name, entry["version"])
    if why:
        return None, why
    git = "git" in entry
    url = entry["git"] if git else entry["url"]
    spelled = "%s-%s.zip" % (name, entry["version"])
    if url.startswith("file:///") and not git:
        source = Path(urllib.request.url2pathname(urllib.parse.urlparse(url).path))
    elif archives is not None and (archives / spelled).is_file():
        source = archives / spelled
    elif offline:
        return None, "its archive is not here and --offline allows no download of %s" % url
    elif git or url.startswith("https://"):
        source = None
    else:
        return None, "its url has to start with https:// or file:///, not %s" % index_records.q(url)
    try:
        if source is None:
            data = git_archive(name, entry) if git else network.fetch(url, safe_files.MOST_BYTES)
        elif source.stat().st_size > safe_files.MOST_BYTES:
            return None, "%s is over %d bytes" % (source.name, safe_files.MOST_BYTES)
        else:
            data = source.read_bytes()
    except index_records.Refusal as refusal:
        return None, "could not download %s: %s" % (url, refusal.detail)
    except OSError as e:
        return None, "could not read %s: %s" % (source, e)
    digest = hashlib.sha256(data).hexdigest()
    if digest != entry["sha256"]:
        return None, ("the archive has the sha256 %s, and the entry names %s"
                      % (digest, entry["sha256"]))
    return data, None


def _vendor_unpack(data, name, version, stage):
    """Check the archive as `publish` does (one top folder NAME-VERSION, safe
    names, no link, a manifest that says the same name and version) and write
    the files below that folder into `stage`. None, or why not."""
    try:
        manifest, files = archive_reading.read_archive(data)
    except index_records.Refusal as refusal:
        return "the archive is refused (%s): %s" % (refusal.code, refusal.detail)
    if manifest.get("name") != name or manifest.get("version") != version:
        return ("its manifest says %s %s, but the entry names %s %s"
                % (index_records.q(manifest.get("name")), index_records.q(manifest.get("version")), name, version))
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            for rel, info in files:
                target = stage.joinpath(*rel.split("/"))
                if ".." in target.parts or stage not in target.parents:  # the names are checked: never so
                    return "the entry %s leaves the folder of the package" % index_records.q(rel)
                target.parent.mkdir(parents=True, exist_ok=True)
                with open(target, "xb") as out:
                    out.write(archive_reading.entry_bytes(z, info))
    except archive_reading._ZIP_ERRORS as e:
        return "the archive cannot be read: %s" % e
    return None
