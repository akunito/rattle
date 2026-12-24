# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""The names of the package files, and reading and writing them without following a link out of the project.

Owns: `die`, the manifest's name and size limits, sha256 of a file, `own_path` and `write_own`.
Never: what a manifest means (manifests, projects), or anything that starts a program.
"""

import hashlib
import json
import os
import re
import stat
import sys
import urllib.request
from pathlib import Path
from urllib.parse import urlsplit

VERSION = "0.1.0"
MANIFEST = "Rattle.json"
PROGRAM_MANIFEST = "Rattle.json"  # a program's dependency list shares the name
# The largest archive, in bytes. A package is source code. Mirrors crates.bzl.
MOST_BYTES = 32 << 20
# A package name: lowercase letters and digits, starting with a letter. What
# crates.bzl accepts. Dashes (the rattle-* repo convention) are refused there,
# so a package is named by its crate, not by its repo.
_NAME_OK = re.compile(r"^[a-z][a-z0-9]*\Z")  # `$` would let a last newline by
# Build wiring, in lowercase, the files crates.bzl's _sources refuses inside a
# crate folder (it regenerates the build file from the manifest, so a package
# carries none). Plus .git. Everything else is package content and goes in.
_SKIP = {"build", "build.bazel", "module.bazel", "module.bazel.lock", "repo.bazel",
         "workspace", "workspace.bazel", ".bazelversion", ".bazelrc", ".gitignore",
         ".git"}


def file_url_path(url):
    """The local path of a file:/// URL. Percent escapes are decoded, and on
    Windows `file:///C:/x` becomes `C:\\x`, not `/C:/x` (RFC 8089, appendix E.2)."""
    return urllib.request.url2pathname(urlsplit(url).path)


def die(msg):
    sys.exit("cargo rattle: %s" % msg)


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


# A project that was cloned or unpacked can bring links: what is written through one lands
# in another place of the user's disk, and what is read through one is not the project's.
# So a command writes below the project only where no link is on the way.

def is_link(path):
    """Whether `path` itself is a symbolic link, or a junction (Windows). A path that is not
    there is none."""
    try:
        found = os.lstat(path)
    except (FileNotFoundError, NotADirectoryError):
        return False
    return stat.S_ISLNK(found.st_mode) or getattr(found, "st_reparse_tag", 0) == 0xA0000003


def own_path(path, root, why="nothing is written through one: put a file or a folder of the "
             "project in its place"):
    """`path`, which has to be below `root`, or die if it or a folder between the two is a link."""
    path, at = Path(path), Path(root)
    for part in path.relative_to(root).parts:  # from the top, so nothing is asked through a link
        at = at / part
        if is_link(at):
            die("%s is a link, and %s" % (at, why))
    return path


def own_file(path, root):
    """`own_path` for a file that is about to be written: a pipe or a device is refused too."""
    own_path(path, root)
    if path.exists() and not path.is_file():
        die("%s is not a file, so it cannot be written" % path)
    return path


def write_own(path, root, text):
    """Write `text` (as UTF-8, with the line ends that it has) or bytes to a file of the project."""
    own_file(path, root)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text if type(text) is bytes else text.encode("utf-8"))


_IN_SOURCES = "a build reads only the files of the project: put what it leads to in its place"


def read_json(path):
    """What a JSON file holds, for a caller that says itself what is wrong with it."""
    with open(path, "rb") as f:
        return json.load(f)


def _json_object(path):
    """The JSON object at PATH, as every manifest is, or die with the file and what is wrong."""
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        die("%s is not valid JSON: %s" % (path, e))
    if type(data) is not dict:
        die("%s is not a JSON object" % path)
    return data
