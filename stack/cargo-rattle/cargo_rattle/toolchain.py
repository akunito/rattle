# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle toolchain`: several compilers side by side, and the one that is active.

Owns: ~/.rattle/toolchains, rattle-toolchain.toml, and `+NAME`.
Never: finding a compiler outside of those (compilers).
"""

import json
import lzma
import os
import re
import shutil
import sys
import tarfile
import tempfile
import tomllib
import urllib.error
import urllib.request
import zlib
from pathlib import Path

from . import index_records, network, safe_files

# toolchain: keep several compilers and pick one, as rustup does. A toolchain is
# the folder that --compiler names: `rattle` and `std/`. No compiler is published
# yet, so `install` takes an archive (a file or an https:// URL) with its sha256,
# and `link` takes a folder that you built. Nothing of an archive runs here; it is
# checked before anything is written, and the folder appears whole or not at all.

TOOLCHAIN_FILE = "rattle-toolchain.toml"  # rustup's is rust-toolchain.toml
TOOLCHAIN_RECORD = ".rattle-toolchain.json"  # in an installed toolchain: where it is from
TOOLCHAIN_FORMAT_VERSION = 1
MOST_TOOLCHAIN_ARCHIVE = 2 << 30  # bytes of an archive
MOST_TOOLCHAIN_UNPACKED = 8 << 30
MOST_TOOLCHAIN_ENTRIES = 100_000
_TOOLCHAIN_NAME = re.compile(r"[A-Za-z0-9](?:[A-Za-z0-9._-]{0,62}[A-Za-z0-9_-])?")
_plus_toolchain = None  # NAME of `cargo rattle +NAME ...`


def _toolchains_home():
    """~/.rattle, which holds toolchains/NAME and settings.toml, as ~/.rustup does."""
    try:
        return Path.home() / ".rattle"
    except RuntimeError as e:
        safe_files.die("no home folder, so no toolchains: %s" % e)


def _toolchain_name(name):
    if type(name) is not str or not _TOOLCHAIN_NAME.fullmatch(name) \
            or name.split(".")[0].lower() in index_records._WINDOWS_DEVICES:
        safe_files.die("%s cannot name a toolchain: use up to 64 letters, digits, dots, dashes and "
                       "underscores, with a letter or a digit first and no dot last" % index_records.q(name))
    return name


def toolchain_folder(name):
    return _toolchains_home() / "toolchains" / _toolchain_name(name)


def _sha256_flag(text, where):
    if type(text) is not str or not index_records._SHA256.fullmatch(text):
        safe_files.die("%s: a sha256 is 64 digits 0-9 and a-f, not %s" % (where, index_records.q(text)))
    return text


def _read_toml(path):
    try:
        if path.stat().st_size > index_records.MOST_FILE:
            raise ValueError("it is over %d bytes" % index_records.MOST_FILE)
        return tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        safe_files.die("%s cannot be read: %s" % (path, e))


def read_toolchain_file(start):
    """(path, channel, url, sha256) of the nearest rattle-toolchain.toml at or above the
    folder `start`, or None. A key that this tool does not know is refused: a pin that is
    only half followed is worse than none."""
    for folder in (start, *start.parents):
        path = folder / TOOLCHAIN_FILE
        if path.is_file():
            break
    else:
        return None
    data = _read_toml(path)
    pin = data.get("toolchain")
    if type(pin) is not dict or set(data) != {"toolchain"}:
        safe_files.die("%s has to hold one table, [toolchain]" % path)
    unknown = sorted(set(pin) - {"channel", "url", "sha256"})
    if unknown:
        safe_files.die("%s: %s is not supported; the keys are channel, url and sha256"
                       % (path, ", ".join(index_records.q(k) for k in unknown)))
    if "channel" not in pin:
        safe_files.die("%s: [toolchain] has no channel, the name of the toolchain" % path)
    if "sha256" in pin:
        _sha256_flag(pin["sha256"], path)
    if "url" in pin and (type(pin["url"]) is not str or "sha256" not in pin
                         or not pin["url"].startswith("https://")):
        safe_files.die("%s: url has to be an https:// address, with the sha256 of what it serves" % path)
    return path, _toolchain_name(pin["channel"]), pin.get("url"), pin.get("sha256")


def read_default_toolchain():
    path = _toolchains_home() / "settings.toml"
    if not path.exists():
        return None
    data = _read_toml(path)
    if set(data) - {"default_toolchain"}:
        safe_files.die("%s has a setting that this version does not know: %s"
                       % (path, ", ".join(index_records.q(k) for k in sorted(set(data) - {"default_toolchain"}))))
    name = data.get("default_toolchain")
    return None if name is None else _toolchain_name(name)


def write_default_toolchain(name):
    read_default_toolchain()  # refuses a file that is not ours to replace
    home = _toolchains_home()
    home.mkdir(parents=True, exist_ok=True)
    handle, temp = tempfile.mkstemp(dir=str(home), prefix=".settings.", suffix=".tmp")
    try:
        with os.fdopen(handle, "w", encoding="utf-8", newline="\n") as f:
            f.write("" if name is None else 'default_toolchain = "%s"\n' % _toolchain_name(name))
        os.replace(temp, home / "settings.toml")
    except BaseException:
        if os.path.exists(temp):
            os.unlink(temp)
        raise


def installed_toolchains():
    """The names in ~/.rattle/toolchains, sorted."""
    folder = _toolchains_home() / "toolchains"
    if not folder.is_dir():
        return []
    return sorted(p.name for p in folder.iterdir()
                  if _TOOLCHAIN_NAME.fullmatch(p.name) and (p.is_dir() or p.is_symlink()))


def installed_sha256(folder):
    """The sha256 of the archive that an installed toolchain came from, or None for one that
    was linked."""
    if folder.is_symlink():
        return None
    try:
        data = safe_files.read_json(folder / TOOLCHAIN_RECORD)
        if type(data) is not dict or data.get("format_version") != TOOLCHAIN_FORMAT_VERSION \
                or type(data.get("sha256")) is not str:
            raise ValueError("it is not a record of format_version %d" % TOOLCHAIN_FORMAT_VERSION)
    except (OSError, ValueError) as e:
        safe_files.die("%s cannot be used (%s); install the toolchain again with --force"
                       % (folder / TOOLCHAIN_RECORD, e))
    return data["sha256"]


def _compiler_problem(folder):
    """Why `folder` is not a compiler package, or None."""
    if not (folder / "rattle").is_file() or not (folder / "std" / "std.rti").is_file():
        return "it has no `rattle` and `std/std.rti`"
    if not os.access(folder / "rattle", os.X_OK):
        return "its `rattle` is not executable"
    return None


def active_toolchain(start):
    """(name, folder, why) of the compiler that a command run in `start` uses, or None.
    The order is rustup's: +NAME, the environment, the nearest rattle-toolchain.toml, the
    default. `name` is None for a folder from the environment."""
    pin = None
    if _plus_toolchain is not None:
        name, why = _plus_toolchain, "+%s on the command line" % _plus_toolchain
    elif os.environ.get("RATTLE_COMPILER"):
        return None, Path(os.environ["RATTLE_COMPILER"]), "$RATTLE_COMPILER"
    else:
        pin = read_toolchain_file(start)
        if pin:
            name, why = pin[1], str(pin[0])
        else:
            name, why = read_default_toolchain(), "default"
            if name is None:
                return None
    folder = toolchain_folder(name)
    if not folder.is_dir():
        safe_files.die("the toolchain %s (%s) is not installed; %s" % (name, why, (
            "`cargo rattle toolchain install` installs what the file names"
            if pin and pin[2] else "see `cargo rattle toolchain --help`")))
    if pin and pin[3] is not None:
        have = installed_sha256(folder)
        if have != pin[3]:
            safe_files.die("%s wants the toolchain %s with the sha256 %s, and the one here %s"
                           % (pin[0], name, pin[3], "was linked, so it has none" if have is None
                              else "has %s" % have))
    return name, folder, why


def _toolchain_download(url, file):
    """Write what an https:// URL serves to `file`, by the rules of `fetch`."""
    request = urllib.request.Request(url, headers={
        "User-Agent": "cargo-rattle/" + safe_files.VERSION, "Accept-Encoding": "identity"})
    size = 0
    try:
        with urllib.request.build_opener(network._Redirects).open(request, timeout=60) as reply, \
                open(file, "wb") as out:
            while True:
                part = reply.read(1 << 20)
                if not part:
                    return
                size += len(part)
                if size > MOST_TOOLCHAIN_ARCHIVE:
                    raise index_records.Refusal("dl-too-big", "%s has more than %d bytes"
                                                % (index_records.q(url, 80), MOST_TOOLCHAIN_ARCHIVE))
                out.write(part)
    except urllib.error.HTTPError as error:
        raise index_records.Refusal("dl-status", "%s answered %d" % (index_records.q(url, 80), error.code)) from None
    except (urllib.error.URLError, OSError, ValueError) as error:
        raise index_records.Refusal("dl-unreachable", "%s could not be read: %s"
                                    % (index_records.q(url, 80), getattr(error, "reason", error))) from None


def _toolchain_path_ok(name):
    return (name and len(name) <= 1024 and not index_records._WINDOWS_CHARACTERS.search(name)
            and "\\" not in name and name.isprintable()
            and all(part not in ("", ".", "..") for part in name.split("/")))


def unpack_toolchain(archive, stage):
    """Write the files of a .tar.gz, .tar.xz or .tar.bz2 archive into the new folder `stage`.
    Only files and folders, each at a path below `stage`, each once: a link or a device is
    refused. Returns the compiler's folder: `stage`, or the one folder in it."""
    seen, total = set(), 0
    try:
        with tarfile.open(archive, "r:*") as tar:
            for count, member in enumerate(tar, 1):
                name = member.name.removeprefix("./")
                if member.isdir() and name in ("", "."):
                    continue
                if name.rpartition("/")[2].startswith("._"):
                    continue  # macOS's tar writes a file's attributes as an entry ._NAME
                if not _toolchain_path_ok(name):
                    raise ValueError("the entry %s has a path that is not allowed" % index_records.q(name))
                if not member.isdir() and (not member.isreg() or member.issparse()):
                    raise ValueError("the entry %s is not a plain file or a folder" % index_records.q(name))
                total += member.size
                if count > MOST_TOOLCHAIN_ENTRIES or total > MOST_TOOLCHAIN_UNPACKED:
                    raise ValueError("it has more than %d entries or %d bytes"
                                     % (MOST_TOOLCHAIN_ENTRIES, MOST_TOOLCHAIN_UNPACKED))
                target = stage / name
                if member.isdir():
                    target.mkdir(parents=True, exist_ok=True)
                    continue
                if name.lower() in seen:
                    raise ValueError("the entry %s is there twice" % index_records.q(name))
                seen.add(name.lower())
                target.parent.mkdir(parents=True, exist_ok=True)
                with tar.extractfile(member) as source, open(target, "xb") as out:
                    shutil.copyfileobj(source, out, 1 << 20)
                os.chmod(target, 0o755 if member.mode & 0o100 else 0o644)
    except (tarfile.TarError, OSError, ValueError, EOFError, lzma.LZMAError, zlib.error) as e:
        safe_files.die("the archive cannot be unpacked, and nothing was installed: %s" % e)
    inside = list(stage.iterdir())
    folder = inside[0] if len(inside) == 1 and inside[0].is_dir() else stage
    problem = _compiler_problem(folder)
    if problem:
        safe_files.die("the archive holds no compiler, and nothing was installed: %s" % problem)
    return folder


def install_toolchain(name, source, sha256, force):
    """Install the archive `source` (a path or an https:// URL) as `name`."""
    dest = toolchain_folder(name)
    if os.path.lexists(dest) and not force:
        safe_files.die("the toolchain %s is installed already; --force replaces it" % name)
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=str(dest.parent), prefix=".install-") as work:
        work = Path(work)
        if source.startswith("https://"):
            archive = work / "archive"
            print("cargo rattle: downloading %s" % source, file=sys.stderr)
            _toolchain_download(source, archive)
        else:
            archive = Path(source)
            if not archive.is_file():
                safe_files.die("%s is not a file, and an address has to start with https://" % index_records.q(source, 200))
        have = safe_files.sha256_file(archive)
        if have != sha256:
            safe_files.die("the archive has the sha256 %s, not %s; nothing was installed" % (have, sha256))
        (work / "new").mkdir()
        folder = unpack_toolchain(archive, work / "new")
        (folder / TOOLCHAIN_RECORD).write_text(json.dumps(
            {"format_version": TOOLCHAIN_FORMAT_VERSION, "sha256": sha256, "source": source},
            indent=2, sort_keys=True) + "\n", encoding="utf-8")
        if os.path.lexists(dest):  # --force; the old one goes with `work`
            os.rename(dest, work / "old")
        try:
            os.rename(folder, dest)
        except OSError:
            if os.path.lexists(work / "old"):
                os.rename(work / "old", dest)
            raise
    print("cargo rattle: installed the toolchain %s" % name)
    if read_default_toolchain() is None:  # as rustup does for the first one
        write_default_toolchain(name)
        print("cargo rattle: %s is the default now" % name)


def cmd_toolchain_install(args):
    if args.name is None:
        pin = read_toolchain_file(Path.cwd().resolve())
        if pin is None:
            safe_files.die("no %s in %s or above it; or give NAME ARCHIVE --sha256 HEX"
                           % (TOOLCHAIN_FILE, Path.cwd()))
        if args.sha256:
            safe_files.die("--sha256 belongs to an ARCHIVE; %s has its own" % pin[0])
        path, name, source, sha256 = pin
        folder = toolchain_folder(name)
        if folder.is_dir() and not args.force \
                and (sha256 is None or installed_sha256(folder) == sha256):
            print("cargo rattle: the toolchain %s is installed (unchanged)" % name)
            return
        if source is None:
            safe_files.die("%s names the toolchain %s and no url to install it from" % (path, name))
    else:
        if args.archive is None:
            safe_files.die("no compiler is published by name yet: give the archive too, as "
                           "`toolchain install NAME ARCHIVE --sha256 HEX`, or link a folder that you "
                           "built with `toolchain link NAME DIR`")
        if args.sha256 is None:
            safe_files.die("--sha256 is required: the hash that whoever made the archive gives you")
        name, source = args.name, args.archive
        sha256 = _sha256_flag(args.sha256, "--sha256")
    install_toolchain(name, source, sha256, args.force)


def cmd_toolchain_link(args):
    dest, folder = toolchain_folder(args.name), Path(args.folder).resolve()
    problem = _compiler_problem(folder)
    if problem:
        safe_files.die("%s is not a compiler package: %s" % (folder, problem))
    if os.path.lexists(dest):
        safe_files.die("the toolchain %s is installed already; uninstall it first" % args.name)
    dest.parent.mkdir(parents=True, exist_ok=True)
    try:
        dest.symlink_to(folder, target_is_directory=True)
    except OSError as e:
        safe_files.die("could not link %s to %s: %s" % (dest, folder, e))
    print("cargo rattle: linked the toolchain %s to %s" % (args.name, folder))


def cmd_toolchain_uninstall(args):
    names = list(dict.fromkeys(args.name))
    missing = [n for n in names if not os.path.lexists(toolchain_folder(n))]
    if missing:
        safe_files.die("not installed: %s; nothing was removed" % ", ".join(missing))
    for name in names:
        folder = toolchain_folder(name)
        if folder.is_symlink():
            folder.unlink()  # the link; the folder that you built stays
        else:
            # Renamed first, so a removal that is cut short leaves no half toolchain.
            with tempfile.TemporaryDirectory(dir=str(folder.parent), prefix=".remove-") as work:
                os.rename(folder, Path(work) / "old")
        print("cargo rattle: removed the toolchain %s" % name)
        if read_default_toolchain() == name:
            write_default_toolchain(None)
            print("cargo rattle: there is no default toolchain now", file=sys.stderr)


def cmd_toolchain_list(_args):
    default, names = read_default_toolchain(), installed_toolchains()
    if not names:
        print("no installed toolchains")
    for name in names:
        folder = toolchain_folder(name)
        print(name + (" (default)" if name == default else "")
              + (" -> %s" % os.readlink(folder) if folder.is_symlink() else ""))


def cmd_toolchain_default(args):
    if args.name is None:
        name = read_default_toolchain()
        if name is None:
            safe_files.die("no default toolchain is set")
        print(name)
        return
    if not toolchain_folder(args.name).is_dir():
        safe_files.die("the toolchain %s is not installed" % args.name)
    write_default_toolchain(args.name)
    print("cargo rattle: %s is the default now" % args.name)


def _active_or_die():
    active = active_toolchain(Path.cwd().resolve())
    if active is None:
        safe_files.die("no toolchain is chosen: no +NAME, $RATTLE_COMPILER, %s or default" % TOOLCHAIN_FILE)
    problem = _compiler_problem(active[1])
    if problem:
        safe_files.die("%s (%s) is not a compiler package: %s" % (active[1], active[2], problem))
    return active


def cmd_toolchain_show(_args):
    name, folder, why = _active_or_die()
    print("%s (%s)" % (name or folder, why))


def cmd_toolchain_which(_args):
    print(_active_or_die()[1].resolve() / "rattle")
