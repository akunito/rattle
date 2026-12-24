# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""What is wrong with a dependency entry, and how an entry is named in a message.

Owns: the check of one entry's fields.
Never: opening what the entry points at.
"""

from . import index_records, safe_files


def _entry_problem(name, version):
    """Why an entry of `packages` cannot name an archive, or None. Its name and its version
    go into the name of a file, so no path may be made of them."""
    if safe_files._NAME_OK.fullmatch(name) and index_records._VERS.fullmatch(version):
        return None
    return ("a name has only lowercase letters and digits, and a version three numbers, as in "
            "1.2.3, not %r %r" % (name, version))


def _entry_where(entry):
    return _git_label(entry) if "git" in entry else entry.get("path") or entry.get("url") or "?"


def _entry_source(entry):
    """The source of an entry of `packages` that names an archive, as `metadata` and the lock
    file have it: a `url` and its sha256, or a `git` repository, a commit, the folder in it (if
    not the root) and the sha256 of the archive that they give. None for any other entry."""
    if type(entry.get("sha256")) is not str:
        return None
    if "git" not in entry:
        return {"kind": "url", "url": entry["url"], "sha256": entry["sha256"]} \
            if type(entry.get("url")) is str else None
    keys = [k for k in ("git", "commit", "folder") if k != "folder" or k in entry]
    if "url" in entry or any(type(entry.get(k)) is not str for k in keys):
        return None
    return {"kind": "git", **{k: entry[k] for k in keys}, "sha256": entry["sha256"]}


NO_SOURCE = "the entry has neither `path`, nor `url` with a `sha256`, nor `git` with a `commit` and a `sha256`"


def _git_label(entry):
    """URL#COMMIT (12 digits), and the folder, for a message."""
    return "%s#%s%s" % (entry["git"], str(entry.get("commit"))[:12],
                        " (%s)" % entry["folder"] if entry.get("folder") else "")
