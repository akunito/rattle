# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Settings of a person or a project: .rattle/config.toml, as Cargo has .cargo/config.toml.

Owns: that file's tables, the short names of commands, and the choice of an index.
Never: the file that pins a compiler (toolchain).
"""

import sys
import tomllib
from pathlib import Path
from pathlib import PureWindowsPath

from . import index_records, safe_files

# Settings: `.rattle/config.toml`, as Cargo has `.cargo/config.toml`. Read from the
# folder you are in and every folder above it, then from your home folder; the nearest
# file wins, key by key. It names other indexes and gives commands short names. A build
# never reads it: what it chooses ends up in Rattle.json, as a url and a sha256.

CONFIG_FILE = (".rattle", "config.toml")
# The tables that are read, and the keys of each (None: any name).
CONFIG_TABLES = {"alias": None, "registry": ("default",), "registries": None}


def config_files(folder, home):
    """The settings files that count in FOLDER, the nearest first."""
    folder = Path(folder).resolve()
    folders = [folder] + list(folder.parents)
    if home is not None and Path(home).resolve() not in folders:
        folders.append(Path(home).resolve())
    return [f for f in (d.joinpath(*CONFIG_FILE) for d in folders) if f.is_file()]


def _home():
    try:
        return Path.home()
    except RuntimeError:
        return None


class ProjectAlias(list):
    """The words of an alias from a settings file that is not in the home folder: it may have come
    with a project, so `check_alias` limits what it can stand for."""
    path = None


def check_alias(name, words):
    """Die when an alias of a project leaves the project, chooses the compiler that runs, sends
    something in the user's name, or changes what is installed. What the user types is theirs."""
    bad = words[0] if words[0] in ("install", "uninstall", "toolchain") else None
    for word in words:
        option, _, value = word.partition("=")
        place = PureWindowsPath(value if word.startswith("-") else word)  # reads both kinds of path
        if place.drive or place.root or ".." in place.parts or str(place).startswith("~") or \
                len(option) > 2 and any(o.startswith(option) for o in ("--compiler", "--submit")):
            bad = bad or word
    if bad is not None:
        safe_files.die("the alias `%s` of %s has %s: an alias that can come with a project may not name a place "
                       "outside it, a compiler, --submit, or a command that installs. Type the whole command, "
                       "or put the alias into .rattle/config.toml of your home folder" % (name, words.path, index_records.q(bad)))


def read_config(folder, home):
    """{"alias": {NAME: [ARG...]}, "registries": {NAME: INDEX}, "default": NAME or None}
    from the settings files of FOLDER, or die with the file and the key that is wrong. An
    unknown key gets a warning, as in Cargo."""
    config = {"alias": {}, "registries": {}, "default": None}
    own = None if home is None else Path(home).resolve().joinpath(*CONFIG_FILE)
    for path in config_files(folder, home):
        try:
            data = tomllib.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as e:
            safe_files.die("%s cannot be read as TOML: %s" % (path, e))
        for table, keys in sorted(CONFIG_TABLES.items()):
            if type(data.get(table, {})) is not dict:
                safe_files.die("`%s` of %s has to be a table" % (table, path))
            data.setdefault(table, {})
            if keys is not None:
                for key in sorted(set(data[table]) - set(keys)):
                    _config_warning(path, "%s.%s" % (table, key))
        for key in sorted(set(data) - set(CONFIG_TABLES)):
            _config_warning(path, key)
        for name, value in data["alias"].items():
            words = value.split() if type(value) is str else value
            if type(words) is not list or not words or any(type(w) is not str for w in words):
                safe_files.die("`alias.%s` of %s has to be a text or a list of texts, and not empty"
                               % (name, path))
            if name not in config["alias"]:
                config["alias"][name] = words if path == own else ProjectAlias(words)
                if path != own:
                    config["alias"][name].path = path
        for name, value in data["registries"].items():
            index = value.get("index") if type(value) is dict else None
            if type(index) is not str or not index:
                safe_files.die("`registries.%s` of %s needs an `index`, a text: a folder or an https:// "
                               "address" % (name, path))
            for key in sorted(set(value) - {"index"}):
                _config_warning(path, "registries.%s.%s" % (name, key))
            if "://" not in index:
                # From the folder that holds `.rattle`, as Cargo reads a path in its file.
                index = str(path.parent.parent / index)
            config["registries"].setdefault(name, index)
        default = data["registry"].get("default")
        if default is not None and type(default) is not str:
            safe_files.die("`registry.default` of %s has to be a text" % path)
        if config["default"] is None:
            config["default"] = default
    return config


def _config_warning(path, key):
    print("cargo rattle: warning: unused key %s in %s" % (index_records.q(key), path), file=sys.stderr)


def choose_index(args, config):
    """Sets `args.index` and `args.registry` for a command that reads an index: --index,
    else the index of --registry, else that of `registry.default`, else the public one."""
    if args.index is not None:
        if args.registry is not None:
            safe_files.die("--index and --registry cannot be used together")
        return
    name = args.registry if args.registry is not None else config["default"]
    if name is None:
        args.index = args.public_index
        return
    if name not in config["registries"]:
        safe_files.die("no registry %s: a .rattle/config.toml has to give its index, as [registries.%s] "
                       "index = \"...\"; known here: %s"
                       % (index_records.q(name), name, ", ".join(sorted(config["registries"])) or "none"))
    args.registry, args.index = name, config["registries"][name]


def expand_alias(argv, commands, aliases):
    """ARGV with an alias in the place of the command replaced by what it stands for. A
    command that exists is never replaced, so an alias cannot change what one does."""
    seen = []
    while argv and argv[0] not in commands and argv[0] in aliases:
        if argv[0] in seen:
            safe_files.die("the alias `%s` never ends in a command: %s"
                           % (seen[0], " -> ".join(seen + [argv[0]])))
        seen.append(argv[0])
        if isinstance(aliases[argv[0]], ProjectAlias):
            check_alias(argv[0], aliases[argv[0]])
        argv = aliases[argv[0]] + argv[1:]
    return argv
