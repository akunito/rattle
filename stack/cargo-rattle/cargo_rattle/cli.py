# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""cargo rattle — Rattle's package manager: the command half.

A package is a .zip archive of source files with a manifest, `Rattle.json`.
Nothing in it runs when it is fetched: Bazel reads the manifest as data, checks
the archive's sha256, and proves the crates from their source (rattle/bazel/
crates.bzl, by AlxcBTW). This command is the other half: it packs a folder
into the archive an author uploads, and adds an archive to a program by URL or, from
the index, by name (`cargo rattle add http`, rfcs/0157-packages.md, step 5).

  cargo rattle new PATH         start a package in a new folder (--lib for a library)
  cargo rattle init [PATH]      start a package in the folder you are in
  cargo rattle build            build the package with its dependencies (no proofs)
  cargo rattle run [-- ARGS]    build the program and run it
  cargo rattle check            check the package and make no program
  cargo rattle clean            remove target/
  cargo rattle pack [FOLDER]    make NAME-VERSION.zip from a folder; print its sha256
  cargo rattle add URL          download an archive, check its sha256, read the
                                manifest inside, and write the dependency entry
  cargo rattle add NAME[@VERSION]
                                write the entry that the index has for a package
  cargo rattle add --git URL [NAME]
                                use a package of a git repository, at the commit that
                                it has now, or --branch, --tag or --rev gives
  cargo rattle remove NAME...   take dependencies out of Rattle.json, as `cargo remove`
  cargo rattle add --path DIR   use the package in a folder, in place of any other
                                version of it
  cargo rattle proof-status     render the verdict table: what proved what
  cargo rattle metadata [FOLDER]
                                print the package and its dependencies as JSON,
                                from local files only
  cargo rattle tree [FOLDER]    print the dependency graph, as `cargo tree` does
  cargo rattle lock [FOLDER]    write Rattle.lock.json; --locked checks it is current
                                (one for a whole workspace, at its root)
  cargo rattle vendor [PATH]    copy the source of every dependency into PATH
                                (default: vendor), as `cargo vendor` does
  cargo rattle publish [FOLDER|ZIP|URL]
                                check a package against the rules of the index and
                                print the exact entry that the index expects
  cargo rattle yank NAME VERSION REASON      the entry that yanks a version
  cargo rattle yank NAME VERSION --undo      the entry that takes the yank back
  cargo rattle bench [FILTER]   time the programs in benches/, as `cargo bench` does
  cargo rattle test [FILTER]    run the rattle_test targets of this Bazel module
  cargo rattle install --path DIR
                                build the program of a Bazel module, install it into
                                ROOT/bin; --list shows what is installed
  cargo rattle uninstall NAME   remove a program that install put there
  cargo rattle toolchain install|link|list|default|show|which|uninstall
                                keep several compilers and choose one, as rustup does;
                                rattle-toolchain.toml pins one for a folder
  cargo rattle fuzz list|run|tmin   fuzz the programs in fuzz/fuzz_targets/, as `cargo fuzz` does

Short names for commands and other indexes (--registry NAME) are read from
`.rattle/config.toml`, as Cargo reads `.cargo/config.toml`.

Installed on PATH as `cargo-rattle`, Cargo runs it for `cargo rattle ...`, as it
does every `cargo-NAME` program, and passes `rattle` as the first argument.

This module owns the arguments of every command, and `main`.
Never: what a command does; that is the module that the command's `cmd_` function is in.
"""

import argparse
import os
import sys
from pathlib import Path

from . import (
    add_dependency,
    bench,
    building,
    clean_target,
    coverage,
    dependency_tree,
    fuzz,
    fuzz_inputs,
    index_records,
    install_program,
    lockfile,
    metadata,
    new_package,
    pack,
    proof_status,
    publish,
    remove_dependency,
    safe_files,
    search_index,
    settings_file,
    test_command,
    toolchain,
    update_dependencies,
    vendor,
)


def run_refusals(fn, args):
    """Run a command; a Refusal ends it with its code and words."""
    try:
        fn(args)
    except index_records.Refusal as refusal:
        safe_files.die("refused (%s): %s" % (refusal.code, refusal.detail))


def _which_index(p, public):
    p.add_argument("--index", metavar="INDEX", help="the index: a folder (a checkout of "
                   "openrattleorg/crates-index) or an https:// address (default: %s)" % public)
    p.add_argument("--registry", metavar="NAME", help="the index that [registries.NAME] of a "
                   ".rattle/config.toml gives (default: its `registry.default`, if any)")
    p.set_defaults(public_index=public)


def _index_flags(p):
    _which_index(p, index_records.INDEX)
    p.add_argument("--owner", metavar="ID=LOGIN", help="your numeric GitHub id and login "
                   "(default: ask `gh api user`)")
    p.add_argument("--submit", action="store_true", help="open the pull request on the "
                   "index with your own `gh` login (without it nothing is sent)")


def _read_flags(p):
    p.add_argument("folder", nargs="?", help="a program or package folder (default: .)")
    p.add_argument("--archives", metavar="DIR", help="a folder that may hold the archives "
                   "of https:// dependencies, as NAME-VERSION.zip; one is used only when "
                   "its sha256 is the one in the entry")


def _select_flags(p):
    p.add_argument("--workspace", action="store_true", help="in a workspace, all of its "
                   "members")
    p.add_argument("-p", "--package", action="append", default=[], metavar="NAME",
                   help="in a workspace, this member, by its `name` or its path "
                        "(repeatable)")
    p.add_argument("--exclude", action="append", default=[], metavar="NAME",
                   help="with --workspace, leave this member out (repeatable)")


def _limit(text):
    try:
        number = int(text)
    except ValueError:
        number = 0
    if not 1 <= number <= search_index.MOST_LIMIT:
        raise argparse.ArgumentTypeError("has to be a number from 1 to %d" % search_index.MOST_LIMIT)
    return number


def main():
    ap = argparse.ArgumentParser(prog="cargo rattle", description=__doc__.split("\n")[0])
    ap.add_argument("--version", action="version", version="cargo rattle " + safe_files.VERSION)
    sub = ap.add_subparsers(dest="cmd", required=True)

    p = sub.add_parser("pack", help="make NAME-VERSION.zip from a folder; print its sha256")
    p.add_argument("folder", nargs="?", help="the package folder (default: .)")
    p.set_defaults(fn=pack.cmd_pack)

    p = sub.add_parser("add", help="add a dependency, from an archive URL, by its name in the "
                                   "index, or from a folder")
    p.add_argument("--path", metavar="DIR", help="use the package in this folder, for example "
                   "while you change it. An entry of that name is replaced, for every package "
                   "that uses it")
    p.add_argument("url", nargs="?", metavar="URL|NAME[@VERSION]",
                   help="the archive's URL (https:// or file:///), or the name of a package "
                        "of the index, with a version if you want one (default: the newest "
                        "that is not yanked); not with --path")
    p.add_argument("--git", metavar="URL", help="use a package of this git repository "
                   "(https://), by its NAME if there are several. The entry has the commit, "
                   "so it stays the same until you add it again")
    which = p.add_mutually_exclusive_group()
    which.add_argument("--branch", help="with --git: the newest commit of this branch "
                       "(default: that of the repository's own default branch)")
    which.add_argument("--tag", help="with --git: the commit of this tag")
    which.add_argument("--rev", metavar="COMMIT", help="with --git: this commit, or a ref by "
                       "its full name, like refs/pull/1/head")
    p.add_argument("--index", default=index_records.INDEX, help="for a name: the index, a folder (a "
                   "checkout of openrattleorg/crates-index) or an https:// address "
                   "(default: %(default)s)")
    p.set_defaults(fn=lambda a: run_refusals(add_dependency.cmd_add_any, a))

    p = sub.add_parser(
        "remove", help="remove dependencies from Rattle.json",
        description="Take each NAME out of the `packages` and the `requires` of "
                    "Rattle.json in this folder, as `cargo remove` does. An entry that "
                    "another listed package requires is not removed. If one NAME is "
                    "refused, nothing is written. Reads local files only.")
    p.add_argument("name", nargs="+", metavar="NAME", help="a package to remove")
    p.add_argument("-p", "--package", metavar="MEMBER", help="in a workspace, the member to "
                   "change, by its `name` or its path")
    p.add_argument("--dry-run", action="store_true", help="print what would change and "
                   "write nothing")
    p.add_argument("--archives", metavar="DIR", help="a folder that may hold the archives "
                   "of https:// dependencies, as NAME-VERSION.zip, to read what they "
                   "require; one is used only when its sha256 is the one in the entry")
    p.set_defaults(fn=remove_dependency.cmd_remove)

    p = sub.add_parser("proof-status", help="render the verdict table (what proved what)")
    p.add_argument("--json", action="store_true", help="machine-readable output")
    p.set_defaults(fn=proof_status.cmd_proof_status)

    p = sub.add_parser(
        "metadata", help="print the package and its dependencies as JSON",
        description="Print, as one line of JSON, the package in FOLDER (default: .) and "
                    "every package of its `packages`: name, version, url, sha256, and "
                    "where the archive is on this machine, if it is. Reads local files "
                    "only and never downloads. `format_version` is 1.")
    _read_flags(p)
    p.add_argument("--pretty", action="store_true", help="indent the JSON")
    p.set_defaults(fn=metadata.cmd_metadata)

    p = sub.add_parser(
        "tree", help="print the dependency graph",
        description="Print the dependency graph of the package or program in FOLDER "
                    "(default: .) the way `cargo tree` does. A package that is shown "
                    "again is marked (*). A package whose own manifest is not on this "
                    "machine is shown as a leaf, and says so. Reads local files only.")
    _read_flags(p)
    _select_flags(p)
    p.add_argument("--charset", choices=sorted(dependency_tree.TREE_CHARS), help="the lines to draw "
                   "with (default: utf8 if the output can show it)")
    p.set_defaults(fn=dependency_tree.cmd_tree)

    p = sub.add_parser(
        "lock", help="write Rattle.lock.json, or with --locked check that it is current",
        description="Write Rattle.lock.json beside Rattle.json: every package of "
                    "`packages` with its version, source and the packages it requires "
                    "(read from its archive, which is fetched as `vendor` does), after "
                    "checking that each requirement is met. With --locked nothing is "
                    "written or fetched: it fails unless the file agrees with "
                    "Rattle.json.")
    p.add_argument("folder", nargs="?", help="a program folder (default: .)")
    p.add_argument("--archives", metavar="DIR", help="a folder that may hold the archives "
                   "of https:// dependencies, as NAME-VERSION.zip; one is used before any "
                   "download, and only if its sha256 is the one in the entry")
    p.add_argument("--locked", action="store_true", help="change nothing; fail unless the "
                   "lock file agrees with Rattle.json")
    p.add_argument("--offline", action="store_true", help="never download: take an archive "
                   "from a file:/// url or --archives, and what is not there from the "
                   "old lock file")
    p.set_defaults(fn=lockfile.cmd_lock)

    p = sub.add_parser(
        "vendor", help="copy the source of every dependency into the repo",
        description="Copy the source of every package in the `packages` of Rattle.json "
                    "into PATH (default: vendor), one folder for each package, as `cargo "
                    "vendor` does. Each archive is checked against its sha256 and the "
                    "rules of the index first; if one fails, nothing is written. Prints, "
                    "on stdout, the `packages` to put in Rattle.json so that the build "
                    "takes each package from its folder and needs no network. Entries "
                    "with a `path` stay as they are.")
    p.add_argument("path", nargs="?", help="the folder to vendor into (default: vendor)")
    p.add_argument("--manifest-path", metavar="FILE", help="the Rattle.json to read "
                   "(default: ./Rattle.json)")
    p.add_argument("--archives", metavar="DIR", help="a folder that may hold the archives "
                   "of https:// dependencies, as NAME-VERSION.zip; one is used before any "
                   "download, and only if its sha256 is the one in the entry")
    p.add_argument("--offline", action="store_true", help="never download: take every "
                   "archive from a file:/// url or --archives")
    p.add_argument("--no-delete", action="store_true", help="keep the package folders "
                   "in PATH that no entry names")
    p.add_argument("--locked", action="store_true", help="refuse unless Rattle.lock.json "
                   "agrees with Rattle.json (see `lock --locked`)")
    p.add_argument("--frozen", action="store_true", help="--locked and --offline")
    p.set_defaults(fn=lambda a: run_refusals(vendor.cmd_vendor, a))

    p = sub.add_parser(
        "publish", help="check a package against the index's rules and print its entry",
        description="Pack FOLDER (or take a .zip that `pack` made, or download the "
                    "archive at an https:// URL), check it against the rules of the "
                    "package index, and print the exact line that the index expects. "
                    "Nothing is sent unless --submit is given.")
    p.add_argument("source", nargs="?", help="a package folder (default: .), the .zip "
                   "that `pack` made, or the https:// URL of the uploaded archive")
    p.add_argument("--url", help="where the archive is (or will be) uploaded: a release "
                   "asset, not GitHub's archive of a tag. Default: the release asset of "
                   "--repository on github.com")
    p.add_argument("--license", help="an SPDX expression, like Apache-2.0 (default: "
                   "`license` in rattle.toml)")
    p.add_argument("--description", help="at most 280 characters (default: rattle.toml)")
    p.add_argument("--repository", help="an https:// URL (default: rattle.toml)")
    _index_flags(p)
    p.set_defaults(fn=lambda a: run_refusals(publish.cmd_publish, a))

    for command, text in (("yank", "yank a version: the entry for the index"),
                          ("unyank", "take the yank of a version back")):
        p = sub.add_parser(command, help=text, description=text + ". Nothing is sent "
                           "unless --submit is given.")
        p.add_argument("name")
        p.add_argument("version")
        p.add_argument("reason", nargs="?", help="what people read: why it is yanked"
                       if command == "yank" else argparse.SUPPRESS)
        if command == "yank":
            p.add_argument("--undo", action="store_true", help="same as `unyank`")
        _index_flags(p)
        p.set_defaults(fn=lambda a: run_refusals(publish.cmd_yank, a))

    p = sub.add_parser(
        "test", help="run the tests of this package and of its Bazel module",
        description="Run the `rattle_test` targets of the Bazel module that you are in, with "
                    "`bazel test`, then each program of the package's `tests/` folder, which passes "
                    "when it ends with status 0, then the doc tests. Arguments after `--` go to Bazel. Unlike `cargo test`, FILTER "
                    "picks test targets (a substring of the label), not single tests: Rattle's "
                    "harness cannot run one test alone.")
    p.add_argument("filter", nargs="?", help="only the test targets whose label has this text")
    p.add_argument("--target", action="append", default=[], metavar="LABEL",
                   help="run this test target (repeatable) instead of looking for them")
    p.add_argument("--test", action="append", default=[], metavar="NAME",
                   help="run only the program tests/NAME.rt (repeatable; no Bazel)")
    p.add_argument("--no-run", action="store_true",
                   help="build the tests (which proves them if the crate is proved), do not run")
    _select_flags(p)
    p.add_argument("--doc", action="store_true",
                   help="run only the doc tests: the examples in the `///` and `//!` comments of "
                        "the package's libraries (no Bazel)")
    p.add_argument("--no-doc", action="store_true",
                   help="do not run the doc tests after the test targets")
    p.add_argument("--compiler", metavar="DIR",
                   help="the folder with `rattle` and `std/` that builds the doc tests "
                        "(default: the one that `build` takes)")
    p.add_argument("-j", "--jobs", type=int, default=min(4, os.cpu_count() or 1), metavar="N",
                   help="build this many doc tests at once (default: %(default)s)")
    p.set_defaults(fn=test_command.cmd_test)

    p = sub.add_parser(
        "bench", help="time the programs in benches/, as `cargo bench` and criterion do",
        description="Build each program of the `benches/` folder of the package that you are in "
                    "(benches/NAME.rt, or benches/NAME/main.rt) against its libraries, run it a "
                    "few times to warm up, then time --sample-size runs and print criterion's "
                    "lines: the time with its 95%% confidence interval, the change against the "
                    "last run (saved under target/rattle-bench), and the outliers. One run of "
                    "the whole program is one sample. Nothing is proved.")
    p.add_argument("filter", nargs="?", help="only the benchmarks whose name has this text")
    p.add_argument("--bench", action="append", default=[], metavar="NAME",
                   help="only this bench target (repeatable; * and ? match, as Cargo's does)")
    p.add_argument("--no-run", action="store_true", help="build the benchmarks, do not run them")
    p.add_argument("--sample-size", type=int, default=20, metavar="N",
                   help="runs to time, at least %d (default: %%(default)s)" % bench._BENCH_LEAST_SAMPLES)
    p.add_argument("--warm-up-time", type=float, default=1.0, metavar="SECONDS",
                   help="run the program for this long before timing, at least once "
                        "(default: %(default)s)")
    p.add_argument("--compiler", metavar="DIR",
                   help="the folder with `rattle` and `std/` that builds the benchmarks "
                        "(default: the one that `build` takes)")
    p.set_defaults(fn=bench.cmd_bench)

    p = sub.add_parser(
        "fuzz", help="feed the fuzz targets generated inputs, as `cargo fuzz` does",
        description="Fuzz the programs in fuzz/fuzz_targets/ of the package that you are in. "
                    "Each reads one input from the file named by its first argument.")
    fz = p.add_subparsers(dest="fuzz_cmd", required=True)
    q = fz.add_parser("list", help="the names of the fuzz targets")
    q.set_defaults(fn=fuzz.cmd_fuzz_list)
    q = fz.add_parser("run", help="run a target on generated inputs until one crashes it")
    q.add_argument("target")
    q.add_argument("path", nargs="*", help="a file: run it alone (a replay); a folder: more seed "
                   "inputs")
    q.add_argument("--runs", type=int, metavar="N", help="stop after N runs (default: go on)")
    q.add_argument("--max-total-time", type=float, metavar="SECONDS", help="stop after this long")
    q.add_argument("--max-len", type=int, default=fuzz._FUZZ_MAX_LEN, metavar="N",
                   help="the longest input (default: %(default)s)")
    q.add_argument("--seed", type=int, metavar="N", help="the same seed gives the same run, if "
                   "the target is deterministic")
    q.add_argument("--timeout", type=float, default=fuzz._FUZZ_TIMEOUT, metavar="SECONDS",
                   help="one run that takes longer is a crash (default: %(default)s)")
    q.add_argument("--no-coverage", action="store_true", help="do not look at which statements an "
                   "input reaches, only at the exit status and the output")
    q.add_argument("--compiler", metavar="DIR", help="the folder with `rattle` and `std/` "
                   "(default: the one that `build` takes)")
    q.set_defaults(fn=fuzz.cmd_fuzz_run)
    q = fz.add_parser("tmin", help="shrink a crashing input")
    q.add_argument("target")
    q.add_argument("file", help="the crashing input")
    q.add_argument("--runs", type=int, default=fuzz_inputs._FUZZ_TMIN_RUNS, metavar="N",
                   help="the most attempts (default: %(default)s)")
    q.add_argument("--timeout", type=float, default=fuzz._FUZZ_TIMEOUT, metavar="SECONDS")
    q.add_argument("--compiler", metavar="DIR", help="the folder with `rattle` and `std/` "
                   "(default: the one that `build` takes)")
    q.set_defaults(fn=fuzz.cmd_fuzz_tmin)

    p = sub.add_parser(
        "update", help="take newer versions of the packages, within their bounds",
        description="Move the packages in the `packages` of Rattle.json to the newest "
                    "version of the index that is compatible with the one in the entry "
                    "(the same first number, or the same first two while it is 0), that "
                    "is not yanked, and that meets every `requires`; then write "
                    "Rattle.lock.json. With NAME, only those packages move, and others "
                    "move only as far as they must. Reads what a version requires from "
                    "the index, and downloads no archive.")
    p.add_argument("package", nargs="*", metavar="NAME", help="update only these packages "
                   "(default: all)")
    p.add_argument("-p", "--package", dest="spec", action="append", default=[],
                   metavar="NAME", help="same as NAME (the spelling of `cargo update -p`)")
    p.add_argument("--manifest-path", metavar="FILE", help="the Rattle.json to read "
                   "(default: ./Rattle.json)")
    p.add_argument("--precise", metavar="VERSION", help="with one NAME, set the package to "
                   "this version (it may be older, or yanked)")
    p.add_argument("--recursive", action="store_true", help="with NAME, update the packages "
                   "that NAME needs too")
    p.add_argument("--dry-run", action="store_true", help="say what would change, and "
                   "write nothing")
    _which_index(p, index_records.INDEX)
    p.set_defaults(fn=lambda a: run_refusals(update_dependencies.cmd_update, a))

    p = sub.add_parser(
        "search", help="search the package index by name and description",
        description="List the packages of the index whose name or description has every "
                    "word of QUERY (ignoring case), the best match first, as `name = "
                    "\"version\"    # description`. An index at an address is searched "
                    "through the search.json of its site; a folder, through its package "
                    "files.")
    p.add_argument("query", nargs="*", help="words to look for (default: every package)")
    p.add_argument("--limit", type=_limit, default=search_index.LIMIT, metavar="N",
                   help="show at most N packages, from 1 to %d (default: %%(default)s)"
                        % search_index.MOST_LIMIT)
    _which_index(p, search_index.SEARCH_INDEX)
    p.set_defaults(fn=lambda a: run_refusals(search_index.cmd_search, a))

    p = sub.add_parser(
        "install", help="build a program of a Bazel module and install it",
        description="Build the `rattle_binary` of the Bazel module in --path with `bazel "
                    "build` and copy the executable into ROOT/bin, as `cargo install` does. "
                    "ROOT is --root, else $CARGO_INSTALL_ROOT, else $CARGO_HOME, else "
                    "~/.cargo. What is installed is written to ROOT/.rattle-install.json. "
                    "Arguments after `--` go to Bazel. Installing a package of the index "
                    "by NAME does not work yet.")
    p.add_argument("crate", nargs="?", metavar="NAME[@VERSION]", help="a package of the "
                   "index (refused for now: no RFC says what a package builds)")
    p.add_argument("--path", metavar="DIR", help="the folder of a Bazel module that has a "
                   "`rattle_binary`")
    p.add_argument("--version", dest="version", metavar="VERSION", help=argparse.SUPPRESS)
    p.add_argument("--bin", metavar="NAME", help="the program to build: a target name, or "
                   "a label //package:name (needed when the module has several)")
    p.add_argument("--root", metavar="DIR", help="install into DIR/bin")
    p.add_argument("-f", "--force", action="store_true", help="replace a program that is "
                   "installed already")
    p.add_argument("--list", action="store_true", help="list what `install` put in ROOT/bin, "
                   "and build nothing")
    p.set_defaults(fn=install_program.cmd_install)

    p = sub.add_parser(
        "uninstall", help="remove programs that `install` put in ROOT/bin",
        description="Remove the named programs from ROOT/bin and from ROOT/.rattle-install.json. "
                    "Only a program that `install` recorded is removed.")
    p.add_argument("name", nargs="+", help="a program, as `install --list` shows it")
    p.add_argument("--root", metavar="DIR", help="the root that `install` used")
    p.set_defaults(fn=install_program.cmd_uninstall)

    p = sub.add_parser(
        "new", help="make a new package in a new folder",
        description="Make the folder PATH and write a package in it: Rattle.json, src/main.rt "
                    "(or src/lib.rt with --lib) with a function that has a contract, and a "
                    ".gitignore. The package is named after the folder unless --name says "
                    "otherwise: lowercase letters and digits, starting with a letter.")
    p.add_argument("path", help="the new folder")
    p.add_argument("--name", help="the package's name (default: the folder's name)")
    kind = p.add_mutually_exclusive_group()
    kind.add_argument("--bin", action="store_true", help="a program (the default)")
    kind.add_argument("--lib", action="store_true", help="a library")
    p.set_defaults(fn=new_package.cmd_new)

    p = sub.add_parser(
        "init", help="make a package in the folder you are in",
        description="Write what `new` writes into PATH (default: the current folder), and keep "
                    "the files that are there already.")
    p.add_argument("path", nargs="?", help="the folder (default: .)")
    p.add_argument("--name", help="the package's name (default: the folder's name)")
    kind = p.add_mutually_exclusive_group()
    kind.add_argument("--bin", action="store_true", help="a program (the default)")
    kind.add_argument("--lib", action="store_true", help="a library")
    p.set_defaults(fn=new_package.cmd_init)

    def build_flags(p, programs=True):
        _select_flags(p)
        p.add_argument("-r", "--release", action="store_true",
                       help="build with every optimization pass (-O3); not for Windows yet")
        if programs:
            one = p.add_mutually_exclusive_group()
            one.add_argument("--bin", metavar="NAME", help="only this program: a crate with "
                             "src/main.rt, or src/bin/NAME.rt")
            one.add_argument("--example", metavar="NAME", help="only examples/NAME.rt")
            if programs != "run":
                one.add_argument("--examples", action="store_true", help="only the examples")
            one.add_argument("--lib", action="store_true", help="only the libraries")
        p.add_argument("--manifest-path", metavar="FILE", help="the Rattle.json to read "
                       "(default: the nearest one, here or above)")
        p.add_argument("--target-dir", metavar="DIR", help="where the output goes "
                       "(default: target, beside Rattle.json; in a workspace, beside its root's)")
        p.add_argument("--compiler", metavar="PATH", help="the folder of a compiler package "
                       "(`rattle` and `std/`), or its `rattle` (default: $RATTLE_COMPILER, the "
                       "`rattle` on PATH, then a package in ~/Downloads, ~/.rattle or beside "
                       "this script)")
        p.add_argument("--offline", action="store_true", help="download no package")
        p.add_argument("-q", "--quiet", action="store_true", help="print only errors and the "
                       "note that nothing was proved")
        p.add_argument("-v", "--verbose", action="store_true", help="print each compiler command")
        p.add_argument("-j", "--jobs", type=int, metavar="N", help="the compiler's threads "
                       "(default: one for each processor)")

    p = sub.add_parser(
        "build", help="build the package and its dependencies, with no proofs",
        description="Build the programs and libraries of the package, with the crates they need "
                    "in the right order, into target/debug (target/release with --release). "
                    "Nothing is proved: the compiler packages hold no proofs, and the build "
                    "says so. A build whose sources did not change is not run again.")
    build_flags(p)
    p.set_defaults(fn=building.cmd_build)

    p = sub.add_parser(
        "run", help="build a program and run it",
        description="Build the package's program, as `build` does, and run it. Arguments after "
                    "`--` go to the program, whose exit status is this command's.")
    build_flags(p, "run")
    p.set_defaults(fn=building.cmd_run)

    p = sub.add_parser(
        "coverage", help="run a program or the tests and show which lines ran",
        description="Copy the package's own crates into target/coverage, put a mark before each "
                    "statement and match arm of the copy, build and run it, and print which lines ran. A "
                    "line counts when one of those starts on it, and it ran when all of them did. "
                    "With --counts or --lcov you also see how often. "
                    "Nothing is proved. Arguments after `--` go to the program, whose exit status is "
                    "this command's. With --test they choose tests by parts of their names.")
    build_flags(p, programs=False)
    p.add_argument("--bin", metavar="NAME", help="the program to run, or with --test to test")
    p.add_argument("--test", action="store_true",
                   help="run the #[test] functions of the package's crates, not a program")
    p.add_argument("--counts", action="store_true",
                   help="also print the source, with how often each line ran")
    p.add_argument("--lcov", metavar="FILE", help="also write the lines and their counts to FILE as lcov does")
    p.set_defaults(fn=coverage.cmd_coverage)

    p = sub.add_parser(
        "check", help="read the package and check its types, and make no program",
        description="Check the package and its dependencies as far as the compiler can without "
                    "making a program, into target/check. Nothing is proved.")
    build_flags(p)
    p.set_defaults(fn=building.cmd_check)

    p = sub.add_parser(
        "clean", help="remove the target folder",
        description="Remove target, or with --release only target/release. The members of a "
                    "workspace share one, so this removes what was built for all of them.")
    p.add_argument("-r", "--release", action="store_true", help="remove only target/release")
    p.add_argument("--manifest-path", metavar="FILE", help="the Rattle.json to read")
    p.add_argument("--target-dir", metavar="DIR", help="the output folder to remove")
    p.set_defaults(fn=clean_target.cmd_clean)

    p = sub.add_parser(
        "toolchain", help="install, link, list and choose compilers, as rustup does",
        description="Keep several compilers in ~/.rattle/toolchains and choose one. A command that "
                    "needs a compiler (build, run, check, test --doc, bench, coverage, fuzz) "
                    "takes --compiler, else +NAME (cargo rattle +NAME bench), else $RATTLE_COMPILER, else the channel of the nearest "
                    "rattle-toolchain.toml, else the default. No compiler is published yet, so "
                    "`install` takes an archive and `link` a folder that you built. Bazel does not "
                    "read any of this: a module's build uses the compiler that the module names.")
    tc = p.add_subparsers(dest="toolchain_cmd", required=True)
    q = tc.add_parser("install", help="install a compiler from an archive, or the pinned one",
                      description="Install ARCHIVE as the toolchain NAME, after checking its sha256. "
                                  "With no NAME, install what the nearest rattle-toolchain.toml "
                                  "pins by its url and sha256.")
    q.add_argument("name", nargs="?", metavar="NAME")
    q.add_argument("archive", nargs="?", metavar="ARCHIVE", help="a .tar.gz, .tar.xz or .tar.bz2 "
                   "with `rattle` and `std/`: a file or an https:// URL")
    q.add_argument("--sha256", metavar="HEX", help="the sha256 of ARCHIVE (required with it)")
    q.add_argument("--force", action="store_true", help="replace a toolchain of that name")
    q.set_defaults(fn=lambda a: run_refusals(toolchain.cmd_toolchain_install, a))
    q = tc.add_parser("link", help="use a compiler folder that you built, under a name")
    q.add_argument("name", metavar="NAME")
    q.add_argument("folder", metavar="DIR", help="the folder with `rattle` and `std/`; it stays "
                   "where it is")
    q.set_defaults(fn=toolchain.cmd_toolchain_link)
    q = tc.add_parser("uninstall", help="remove toolchains (of a linked one, only the link)")
    q.add_argument("name", nargs="+", metavar="NAME")
    q.set_defaults(fn=toolchain.cmd_toolchain_uninstall)
    q = tc.add_parser("list", help="the installed toolchains")
    q.set_defaults(fn=toolchain.cmd_toolchain_list)
    q = tc.add_parser("default", help="show the default toolchain, or set it to NAME")
    q.add_argument("name", nargs="?", metavar="NAME")
    q.set_defaults(fn=toolchain.cmd_toolchain_default)
    q = tc.add_parser("show", help="the toolchain that is active here, and why")
    q.set_defaults(fn=toolchain.cmd_toolchain_show)
    q = tc.add_parser("which", help="the path of the active `rattle`")
    q.set_defaults(fn=toolchain.cmd_toolchain_which)

    argv = sys.argv[1:]
    # Cargo runs `cargo-rattle rattle ARGS` for `cargo rattle ARGS`; run by
    # hand, it gets ARGS alone.
    if argv[:1] == ["rattle"]:
        argv = argv[1:]
    toolchain._plus_toolchain = None
    if argv and argv[0].startswith("+"):  # `cargo rattle +NAME ...`, as rustup's cargo has
        toolchain._plus_toolchain, argv = toolchain._toolchain_name(argv[0][1:]), argv[1:]
    if argv and not argv[0].startswith("-") and argv[0] not in sub.choices:
        argv = settings_file.expand_alias(argv, sub.choices, settings_file.read_config(Path.cwd(), settings_file._home())["alias"])
    rest = []
    if argv[:1] in (["test"], ["install"], ["run"], ["coverage"]) and "--" in argv:  # what follows `--` is for Bazel (`run`, `coverage`: the program)
        cut = argv.index("--")
        argv, rest = argv[:cut], argv[cut + 1:]
    args = ap.parse_args(argv)
    args.rest = rest
    if "public_index" in args:
        settings_file.choose_index(args, settings_file.read_config(Path.cwd(), settings_file._home()) if args.index is None else None)
    if toolchain._plus_toolchain is not None and getattr(args, "compiler", None):
        safe_files.die("+%s and --compiler both name a compiler; give one" % toolchain._plus_toolchain)
    args.fn(args)
