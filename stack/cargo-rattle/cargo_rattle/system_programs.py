# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""The programs and paths of the system this runs on.

Owns: finding a program on PATH, never in the current folder, and the drives of Windows.
Never: which compiler is right (compilers).
"""

import os
from pathlib import Path

IS_WINDOWS = os.name == "nt"


def which_on_path(name, runnable=False):
    """`name` in a folder of PATH, as an absolute path. `shutil.which` also looks in the current
    folder on Windows, and in a relative or empty entry of PATH on every system: a project
    could then supply the program. Only an absolute entry counts here. With `runnable`, a file
    that this user may not start is passed over."""
    for entry in os.environ.get("PATH", "").split(os.pathsep):
        entry = entry.strip('"')
        if not entry or not os.path.isabs(entry):
            continue
        candidate = Path(entry) / name
        if candidate.is_file() and (not runnable or os.access(candidate, os.X_OK)):
            return candidate
    return None


def program_on_path(name):
    """The program `name` (`gh`, `bazel`) by `which_on_path`, as text, or None. A bare name
    is never given to the system to look up."""
    if IS_WINDOWS and not name.lower().endswith(".exe"):
        name += ".exe"
    found = which_on_path(name, runnable=True)
    return None if found is None else str(found)


def _same_drive(path):
    return not IS_WINDOWS or os.path.splitdrive(path)[0].lower() == os.path.splitdrive(os.getcwd())[0].lower()
