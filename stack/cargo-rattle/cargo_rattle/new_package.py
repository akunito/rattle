# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle new` and `init`: the first files of a package.

Owns: those files and which names are refused.
Never: writing over a file that is there.
"""

import json
import re
from pathlib import Path

from . import compilers, pack, safe_files, terminal

MAIN_RT = """\
// `requires` and `ensures` are the contract of `double`. A build with proofs checks it.
// `cargo rattle build` does not, and says so.
#[total]
fn double(x: u8) -> u8
    requires { x < 128 }
    ensures { result \u2261 x + x }
{
    x + x
}

fn main() {
    println!("Hello, Rattle! Twice 21 is {}.", double(21));
}
"""
LIB_RT = """\
// `requires` and `ensures` are the contract of `double`. A build with proofs checks it.
// `cargo rattle build` does not, and says so.
#[total]
pub fn double(x: u8) -> u8
    requires { x < 128 }
    ensures { result \u2261 x + x }
{
    x + x
}
"""
GITIGNORE = "/target\n"


def package_name_problem(name):
    """Why `name` is not a package name, or None."""
    if safe_files._NAME_OK.match(name) and name not in compilers._DOC_LIBRARIES:
        return None
    if name in compilers._DOC_LIBRARIES:
        return "`%s` is a crate of the standard library" % name
    guess = re.sub(r"[^a-z0-9]", "", name.lower())
    hint = " (try `%s`)" % guess if safe_files._NAME_OK.match(guess) and guess not in compilers._DOC_LIBRARIES else ""
    return ("`%s` is not a package name: use lowercase letters and digits, starting with a "
            "letter%s" % (name, hint))


def _write_new(folder, name, library):
    """Write the files of a new package into `folder`, and leave alone what is there."""
    manifest = folder / safe_files.MANIFEST
    if manifest.exists():
        safe_files.die("%s is a package already (%s exists)" % (folder, safe_files.MANIFEST))
    source = folder / "src" / ("lib.rt" if library else "main.rt")
    other = folder / "src" / ("main.rt" if library else "lib.rt")
    for file in (other, other.with_suffix(".rs")):
        if file.exists():
            safe_files.die("%s is there already, so this cannot be a %s" % (file, "library" if library else "program"))
    text = json.dumps({"name": name, "version": "0.1.0",
                       "crates": {name: {"path": ".", "deps": ["std"]}}}, indent=2) + "\n"
    files = [(manifest, text)]
    if not source.exists() and not source.with_suffix(".rs").exists():
        files.append((source, LIB_RT if library else MAIN_RT))
    ignore = folder / ".gitignore"
    if not ignore.exists():
        files.append((ignore, GITIGNORE))
    elif GITIGNORE.strip() not in ignore.read_text(encoding="utf-8").split():
        old = ignore.read_text(encoding="utf-8")
        files.append((ignore, old + ("" if old.endswith("\n") or not old else "\n") + GITIGNORE))
    for file, _content in files + [(source, "")]:  # all, before the first is written
        safe_files.own_file(file, folder)
    (folder / "src").mkdir(parents=True, exist_ok=True)
    for file, content in files:  # LF on every system: the same bytes everywhere
        safe_files.write_own(file, folder, content)
    terminal.say("Created", "%s `%s` package" % ("library" if library else "binary (application)", name), False)


def cmd_new(args):
    folder = Path(args.path)
    if folder.exists():
        safe_files.die("destination `%s` already exists: use `cargo rattle init` to make a package in it"
                       % folder)
    name = args.name or folder.resolve().name
    problem = package_name_problem(name)
    if problem:
        safe_files.die(problem + ("" if args.name else "; name it with --name"))
    folder.mkdir(parents=True)
    _write_new(folder, name, args.lib)


def cmd_init(args):
    folder = pack.named_folder(args.path or ".")
    if not folder.is_dir():
        safe_files.die("%s is not a folder" % folder)
    name = args.name or folder.name
    problem = package_name_problem(name)
    if problem:
        safe_files.die(problem + ("" if args.name else "; name it with --name"))
    library = args.lib
    if not args.lib and not args.bin:
        # No flag: go by the folder. A lone src/lib.* makes a library; a lone src/main.*, or
        # neither, a program (as in Cargo); both is refused by _write_new.
        def has(stem):
            return any((folder / "src" / (stem + ext)).is_file() for ext in (".rt", ".rs"))
        library = has("lib") and not has("main")
    _write_new(folder, name, library)
