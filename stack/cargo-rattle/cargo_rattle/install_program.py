# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle install` and `uninstall`: a program in ROOT/bin.

Owns: that folder and the record of what was installed.
Never: removing a file that the record doesn't name, or installing a compiler (toolchain).
"""

import json
import os
import re
import shutil
import sys
import tempfile
from pathlib import Path

from . import bazel, index_records, safe_files

# install: build a program and put it in a folder on PATH, as `cargo install`
# does. A Rattle program is a `rattle_binary` target of a Bazel module
# (rattle/bazel/rules.bzl), so `install --path DIR` runs `bazel build` on that
# target in DIR and copies the executable that Bazel made. The build proves the
# program as it always does; this command adds no way to build or to skip a proof.
# `install NAME` waits for an answer that the RFCs do not give:
# a package archive holds crates, no build file, and no word on which program it
# builds. The record of what is installed is ours (INSTALL_RECORD), because
# Cargo's own `.crates.toml` and `.crates2.json` belong to Cargo.

INSTALL_RECORD = ".rattle-install.json"
INSTALL_FORMAT_VERSION = 1
_BINARY_KIND = "_binary rule"  # also matches _hosted_binary and _conditional_binary
_HARNESS_ENDING = ("_harness",)  # `rattle_test` makes NAME_harness and NAME_io_harness
_BIN_NAME = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.+-]{0,63}")
_BIN_LABEL = re.compile(r"//([^:@\s]*):([^:@\s]+)")
MOST_RECORD_BYTES = 1 << 20


def install_root(flag, environ=None):
    """The folder that holds `bin/`: --root, else $CARGO_INSTALL_ROOT, else $CARGO_HOME,
    else ~/.cargo. (Cargo also reads `install.root` from its config; this does not.)"""
    environ = os.environ if environ is None else environ
    for text in (flag, environ.get("CARGO_INSTALL_ROOT"), environ.get("CARGO_HOME")):
        if text:
            return Path(text).expanduser().resolve()
    return (Path.home() / ".cargo").resolve()


def find_binary_targets(root):
    """The labels of the `rattle_binary` targets of a module that `install` may pick: not
    tagged `manual`, and not the harness of a `rattle_test`."""
    query = 'kind("%s", //...) except attr(tags, "manual", //...)' % _BINARY_KIND
    status, out = bazel.run_bazel(["query", "--output=label", query], root, capture=True)
    if status != 0:
        safe_files.die("`bazel query` failed (status %d), so the programs could not be listed" % status)
    labels = sorted({line.strip() for line in out.splitlines() if line.strip()})
    return [label for label in labels if not label.endswith(_HARNESS_ENDING)]


def pick_binary(labels, wanted, root):
    """The one label to build. `wanted` is None (the only program) or a target name."""
    if wanted is not None:
        labels = [label for label in labels if label.rpartition(":")[2] == wanted]
    if len(labels) == 1:
        return labels[0]
    if not labels:
        safe_files.die("no program%s in %s; one has a `rattle_binary` in its BUILD.bazel (a label such as "
                       "//pkg:name given to --bin is taken as it is)"
                       % (" named %s" % index_records.q(wanted) if wanted else "", root))
    safe_files.die("%d programs%s in %s, and install builds one: name it with --bin NAME, one of:\n%s"
                   % (len(labels), " named %s" % index_records.q(wanted) if wanted else "", root,
                      "\n".join("  " + label for label in labels)))


def _label_parts(label):
    found = _BIN_LABEL.fullmatch(label)
    if not found:
        safe_files.die("%s is not a label of the form //package:name" % index_records.q(label))
    return found.group(1), found.group(2)


def read_install_record(root):
    """The record of `root`: {bin name: {"package", "version", "path", "label"}}. A missing
    file is an empty record; one that is not ours is a refusal, never overwritten."""
    file = root / INSTALL_RECORD
    if not file.exists():
        return {}
    try:
        if file.stat().st_size > MOST_RECORD_BYTES:
            raise ValueError("it is over %d bytes" % MOST_RECORD_BYTES)
        data = json.loads(file.read_text(encoding="utf-8"))
        if type(data) is not dict or data.get("format_version") != INSTALL_FORMAT_VERSION \
                or type(data.get("installs")) is not dict:
            raise ValueError("it is not a record of format_version %d" % INSTALL_FORMAT_VERSION)
        for name, item in data["installs"].items():
            if not _BIN_NAME.fullmatch(name) or type(item) is not dict \
                    or type(item.get("path")) is not str or type(item.get("label")) is not str \
                    or not all(item.get(k) is None or type(item[k]) is str
                               for k in ("package", "version")):
                raise ValueError("the entry %s is not of the form that `install` writes" % index_records.q(name))
    except (OSError, ValueError) as e:
        safe_files.die("%s cannot be used (%s); move it away if you want a new record" % (file, e))
    return data["installs"]


def write_install_record(root, installs):
    """Write the record, whole, through a file of its own that replaces the old one."""
    text = json.dumps({"format_version": INSTALL_FORMAT_VERSION, "installs": installs},
                      indent=2, sort_keys=True) + "\n"
    root.mkdir(parents=True, exist_ok=True)
    handle, temp = tempfile.mkstemp(dir=str(root), prefix=".rattle-install.", suffix=".tmp")
    try:
        with os.fdopen(handle, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
        os.replace(temp, root / INSTALL_RECORD)
    except BaseException:
        if os.path.exists(temp):
            os.unlink(temp)
        raise


def _package_of(folder):
    """(name, version) from the Rattle.json in `folder`, each None if it has none."""
    try:
        data = safe_files.read_json(folder / safe_files.MANIFEST)
    except (OSError, ValueError):
        return None, None
    if type(data) is not dict:
        return None, None
    return tuple(data[k] if type(data.get(k)) is str else None for k in ("name", "version"))


def cmd_install(args):
    """`cargo rattle install --path DIR [--bin NAME] [--force] [--root DIR] [-- BAZEL-ARGS]`,
    and `install --list`."""
    root = install_root(args.root)
    if args.list:
        if args.crate or args.path or args.force or args.bin:
            safe_files.die("--list takes nothing else")
        for name, item in sorted(read_install_record(root).items()):
            version = " v" + item["version"] if item.get("version") else ""
            print("%s%s (%s)" % (name, version, item["path"]))
        return
    if args.crate and args.path:
        safe_files.die("give a package name or --path, not both")
    if args.crate:
        install_from_index(args.crate, args.version)
    if args.version:
        safe_files.die("--version names a version of a package of the index, and --path takes none")
    if not args.path:
        safe_files.die("nothing to install: give --path DIR (a Bazel module with a `rattle_binary`), or "
                       "NAME to install from the index (which does not work yet)")
    folder = Path(args.path).resolve()
    if not (folder / "MODULE.bazel").is_file():
        safe_files.die("%s has no MODULE.bazel: --path takes the folder of a Bazel module" % folder)

    extra = list(args.rest)
    if args.bin and _BIN_LABEL.fullmatch(args.bin):
        label = args.bin  # taken as it is, so a target tagged `manual` can be named
    else:
        label = pick_binary(find_binary_targets(folder), args.bin, folder)
    package, name = _label_parts(label)
    if not _BIN_NAME.fullmatch(name):
        safe_files.die("the program %s has a name that cannot be a file of bin/ (letters, digits, `_`, "
                       "`.`, `+` and `-`, at most 64, not starting with a symbol)" % index_records.q(name))
    bin_dir = root / "bin"
    dest = bin_dir / name
    record = read_install_record(root)
    if not args.force:
        if name in record:
            safe_files.die("%s is already installed (from %s); add --force to replace it"
                           % (name, record[name]["path"]))
        if dest.exists() or dest.is_symlink():
            safe_files.die("%s exists and was not installed by `cargo rattle`; add --force to replace it"
                           % dest)
    if dest.is_dir() and not dest.is_symlink():
        safe_files.die("%s is a folder" % dest)

    print("cargo rattle: building %s in %s" % (label, folder))
    status, _ = bazel.run_bazel(["build"] + extra + ["--", label], folder)
    if status != 0:
        safe_files.die("bazel build %s failed (status %d); nothing was installed" % (label, status))
    status, out = bazel.run_bazel(["info"] + extra + ["bazel-bin"], folder, capture=True)
    built = Path(out.strip()) / package / name if status == 0 and out.strip() else None
    if built is None or not built.is_file():
        safe_files.die("bazel built %s, but the program is not where `bazel info bazel-bin` says (%s)"
                       % (label, built))

    bin_dir.mkdir(parents=True, exist_ok=True)
    handle, temp = tempfile.mkstemp(dir=str(bin_dir), prefix="." + name + ".", suffix=".tmp")
    try:
        with os.fdopen(handle, "wb") as out_file, open(built, "rb") as source:
            shutil.copyfileobj(source, out_file)
        os.chmod(temp, 0o755)
        os.replace(temp, dest)
    except BaseException:
        if os.path.exists(temp):
            os.unlink(temp)
        raise
    package_name, version = _package_of(folder)
    record[name] = {"package": package_name, "version": version, "path": str(folder),
                    "label": label}
    write_install_record(root, record)
    print("cargo rattle: installed %s into %s" % (name, bin_dir))
    if not any(Path(p).resolve() == bin_dir for p in os.environ.get("PATH", "").split(os.pathsep)
               if p):
        print("cargo rattle: warning: %s is not in your PATH" % bin_dir, file=sys.stderr)


def install_from_index(name, version):
    """`install NAME[@VERSION]`: refused, with the reason."""
    if "@" in name:
        name, _, version = name.partition("@")
    if not safe_files._NAME_OK.match(name) or (version is not None and not index_records._VERS.fullmatch(version)):
        safe_files.die("%s is not a package name, or its version has not three numbers"
                       % index_records.q(name + ("@" + version if version else "")))
    safe_files.die("cannot install %s from the index yet: a package archive holds crates and no build "
                   "file, and nothing in rfcs/0157-packages.md says which program a package builds or "
                   "where its build file comes from (an open question of the RFC). Build it from a folder instead: "
                   "cargo rattle install --path DIR" % name)


def cmd_uninstall(args):
    """`cargo rattle uninstall NAME...`: remove programs that `install` put in bin/."""
    root = install_root(args.root)
    record = read_install_record(root)
    missing = [name for name in args.name if name not in record]
    if missing:
        safe_files.die("not installed by `cargo rattle` in %s: %s (see `install --list`); nothing was "
                       "removed" % (root, ", ".join(index_records.q(m) for m in missing)))
    for name in args.name:
        dest = root / "bin" / name
        if dest.is_dir() and not dest.is_symlink():
            safe_files.die("%s is a folder, not a program; it was left alone" % dest)
    for name in args.name:
        dest = root / "bin" / name
        try:
            dest.unlink()
        except FileNotFoundError:
            print("cargo rattle: %s was already gone" % dest, file=sys.stderr)
        del record[name]
        write_install_record(root, record)
        print("cargo rattle: removed %s" % name)
