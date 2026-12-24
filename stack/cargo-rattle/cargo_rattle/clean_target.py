# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle clean`: removes target/.

Owns: the checks before anything is removed.
Never: another folder.
"""

import os
import shutil
import sys

from . import projects, safe_files, terminal, workspace


def cmd_clean(args):
    project = load_project_for_clean(args)
    root, target = projects.target_root(project, args)
    if args.release:
        target = safe_files.own_path(target, root) / "release"
    if not target.exists() and not target.is_symlink():
        terminal.say("Removed", "0 files", False)
        return
    files, size = 0, 0
    if target.is_symlink() or not target.is_dir():
        target.unlink()
    else:
        for path in target.rglob("*"):
            if path.is_file() and not path.is_symlink():
                files += 1
                size += path.stat().st_size
        if sys.version_info >= (3, 12):
            shutil.rmtree(target, onexc=_make_writable)
        else:
            shutil.rmtree(target, onerror=_make_writable)
    terminal.say("Removed", "%d file%s, %s total" % (files, "" if files == 1 else "s", _bytes(size)), False)


def load_project_for_clean(args):
    """`clean` needs only where the project is, so a broken `crates` does not stop it."""
    file = projects.find_manifest(getattr(args, "manifest_path", None))
    project = projects.Project(file.parent, projects.Package("", "", file.parent, "path"))
    found = None if args.target_dir else workspace.locate(file.parent)
    if found is not None:
        project.workspace = found[0]
    return project


def _make_writable(function, path, _error):
    """A read-only file (Windows keeps the flag on what it copies) must not stop `clean`."""
    os.chmod(path, 0o700)
    function(path)


def _bytes(count):
    for unit in ("B", "KiB", "MiB", "GiB"):
        if count < 1024 or unit == "GiB":
            return ("%d%s" % (count, unit)) if unit == "B" else "%.1f%s" % (count, unit)
        count /= 1024.0
