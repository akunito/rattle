# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle publish` and `yank`: a change to the index.

Owns: who the author is, the plan of the change, and sending it as a pull request.
Never: the rules of a record (index_records).
"""

import base64
import hashlib
import json
import re
import subprocess
import sys
import time
import tomllib
from pathlib import Path

from . import (
    archive_reading,
    index_records,
    manifests,
    network,
    pack,
    package_index,
    safe_files,
    system_programs,
)

# Publishing: the author's side of the package index
# (rfcs/0554-package-index.md). `publish` and `yank` build the exact line that
# the index expects and check it against the rules of the index's validator
# (.github/scripts/crate_index.py) before anything leaves the machine. They
# change nothing outside the current folder unless `--submit` is given. The
# rules are copied from the validator; tests/fixtures hold its vectors.


def run_gh(args, stdin=None):
    """Run `gh` (the user's own login) and return its output. Only `--submit` and
    the question who you are call it."""
    program = system_programs.program_on_path("gh")
    if program is None:
        raise index_records.Refusal("gh-missing", "the GitHub command line, `gh`, is not on PATH; "
                                    "install it and sign in with `gh auth login`")
    try:
        done = subprocess.run([program] + list(args), input=stdin, capture_output=True,
                              text=True, encoding="utf-8", timeout=120)
    except subprocess.TimeoutExpired:
        raise index_records.Refusal("gh-failed", "`gh %s` took more than two minutes"
                                    % " ".join(args[:2])) from None
    if done.returncode != 0:
        raise index_records.Refusal("gh-failed", "`gh %s` failed: %s"
                                    % (" ".join(args[:2]), (done.stderr or "").strip()[:300]))
    return done.stdout


def identity(owner_flag):
    """(numeric id, login) of the author: from --owner ID=LOGIN, or from `gh api
    user` (a read). None if neither works."""
    if owner_flag:
        found = re.fullmatch(r"([0-9]{1,16})=(%s)" % index_records._LOGIN.pattern, owner_flag)
        if not found:
            raise index_records.Refusal("owners-form", "--owner has to be ID=LOGIN, your numeric GitHub "
                                        "id and your login, like 1000001=someone")
        return int(found.group(1)), found.group(2)
    try:
        user = json.loads(run_gh(["api", "user"]))
        return int(user["id"]), str(user["login"])
    except (index_records.Refusal, ValueError, KeyError, TypeError):
        return None


class Plan:
    """One change to one package file of the index: the lines that are added at the
    end of it, and what to say when it is sent."""

    def __init__(self, name, what, old, records, notes, checked):
        self.name, self.title = name, what
        self.path = package_index.package_path(name)
        self.old = old  # bytes of the file in the index, or None for a new package
        self.lines = [index_records.dumps_record(it) for it in records]
        self.notes, self.checked = notes, checked
        self.new = (old or b"") + "".join(l + "\n" for l in self.lines).encode("utf-8")
        if len(self.new) > index_records.MOST_FILE:
            raise index_records.Refusal("file-size", "%s would have more than %d bytes"
                                        % (self.path, index_records.MOST_FILE))
        for line in self.lines:
            if len(line.encode("utf-8")) > index_records.MOST_RECORD:
                raise index_records.Refusal("record-size", "a record is longer than %d bytes" % index_records.MOST_RECORD)
        self.branch = re.sub(r"[^a-z0-9]+", "-", what.lower()).strip("-")


def _must_own(package, name, who, notes, checked):
    if who is None:
        notes.append("your GitHub id is not known, so ownership of %s is not checked here: "
                     "the bot checks it (sign in with `gh auth login`, or give --owner "
                     "ID=LOGIN)" % name)
        return
    if who[0] not in package.owner_ids():
        raise index_records.Refusal("owner-author", "you (%s, id %d) are not an owner of %s; its owners "
                                    "are %s" % (who[1], who[0], name, package.owner_names()))
    checked.append("you (%s) are an owner of %s" % (who[1], name))


# Whether crates.bzl takes `requires` and a `deps` entry for a crate of another
# package. It takes neither today (`_LATER`, and `_dep`, which knows only a crate of
# the package itself and of Rattle's library), so a package that uses another cannot
# be built, and the index must not hold one. Step 3 of the RFC for packages makes this
# True; then the rest of the rules for `requires` (it exists, it is not yanked) apply.
CRATES_BZL_TAKES_OTHER_PACKAGES = False
_NOT_LIBRARY = frozenset(["antt", "cargo", "rattle"])  # reserved, but no crate of the library


def refuse_other_packages(manifest, reserved):
    """Refuse a manifest that crates.bzl refuses for naming another package."""
    if manifest.get("requires"):
        raise index_records.Refusal("requires-unsupported", "the manifest has `requires`, which crates.bzl "
                                    "refuses until step 3 of the RFC for packages lands, so nobody could "
                                    "build this package. Take `requires` out of the manifest")
    own = set(manifest["crates"])
    library = set(reserved) - _NOT_LIBRARY
    for crate, settings in manifest["crates"].items():
        if type(settings) is not dict:
            continue
        if "crate-type" in settings:
            raise index_records.Refusal("crate-type", "the crate %s has `crate-type`, which crates.bzl refuses, so "
                                        "nobody could build this package with Bazel. Keep the library for C in a "
                                        "package of its own, which is not published" % index_records.q(crate))
        for key in ("deps", "test_deps"):
            for dep in settings.get(key, []) if type(settings.get(key, [])) is list else []:
                if dep not in own and dep not in library:
                    raise index_records.Refusal("deps-other-package", "`%s` of the crate %s names %s, which "
                                                "is neither a crate of this package nor of Rattle's library; "
                                                "crates.bzl refuses a crate of another package until step 3 "
                                                "of the RFC for packages lands" % (key, index_records.q(crate), index_records.q(dep)))


def plan_publish(index, archive, manifest, *, url, license, description, repository, who):
    """Check a new version against the rules of the index and make its change."""
    name, vers = manifest["name"], manifest["version"]
    record = index_records.build_version(manifest, url=url, sha256=archive["sha256"], size=archive["size"],
                                         license=license, description=description, repository=repository)
    notes = []
    checked = ["the record is valid, and is the one that the validator builds from the "
               "manifest in the archive",
               "the names in the archive follow V5 (one top folder, nothing that Windows "
               "or Bazel reads otherwise)"]
    if not CRATES_BZL_TAKES_OTHER_PACKAGES:
        refuse_other_packages(manifest, package_index.read_reserved(index))
    hosts = package_index.read_hosts(index)
    host = url.split("/")[2]
    if host not in hosts:
        raise index_records.Refusal("url-host", "the host %s of the url is not in hosts.txt of the index "
                                    "(%s): a download may only ask those, and a maintainer adds a host "
                                    "by pull request" % (index_records.q(host), ", ".join(hosts)))
    checked.append("the host %s is in hosts.txt" % host)
    package = package_index.read_package(index, name)
    records = []
    if package is None:
        names = index.names()
        warning = index_records.check_new_name(name, names or [], package_index.read_reserved(index))
        if warning:
            notes.append(warning)
        checked.append("the name %s is free%s" % (name, "" if names is not None else (
            " (whether it looks like another name is the bot's to judge: an address "
            "has no list of files)")))
        if who is None:
            raise index_records.Refusal("owner-author", "a new name needs your GitHub id and login for "
                                        "the `owners` line: sign in with `gh auth login`, or give "
                                        "--owner ID=LOGIN")
        records.append(index_records.build_owners(*who))
        notes.append("the first version of a name makes you its owner (%s, id %d)"
                     % (who[1], who[0]))
    else:
        if vers in package.versions:
            raise index_records.Refusal("version-duplicate", "%s %s is in the index already, and a "
                                        "version never changes: publish a new version number"
                                        % (name, vers))
        _must_own(package, name, who, notes, checked)
        checked.append("%s %s is not in the index yet" % (name, vers))
    for dep, want in record["requires"].items():
        other = package_index.read_package(index, dep)
        if other is None or want not in other.versions:
            raise index_records.Refusal("requires-unknown", "`requires` asks for %s of %s, which the "
                                        "index does not have" % (index_records.q(want), index_records.q(dep)))
        if want in other.yanked:
            raise index_records.Refusal("requires-yanked", "`requires` asks for %s of %s, which is yanked"
                                        % (index_records.q(want), index_records.q(dep)))
    if record["requires"]:
        checked.append("every `requires` exists in the index and is not yanked")
    records.append(record)
    return Plan(name, "Add %s %s" % (name, vers), package.data if package else None,
                records, notes, checked)


def plan_yank(index, name, vers, reason, undo, who):
    """Check a yank (or its undoing) and make its change."""
    if not index_records._INDEX_NAME.fullmatch(name):
        raise index_records.Refusal("name-form", "%s is not a package name" % index_records.q(name))
    record = index_records.build_unyank(vers) if undo else index_records.build_yank(vers, reason)
    package = package_index.read_package(index, name)
    if package is None:
        raise index_records.Refusal("yank-unknown", "the index has no package %s" % index_records.q(name))
    if vers not in package.versions:
        raise index_records.Refusal("yank-unknown", "%s has no version %s in the index (it has %s)" % (
            name, index_records.q(vers), ", ".join(sorted(package.versions)) or "none"))
    if undo and vers not in package.yanked:
        raise index_records.Refusal("yank-state", "%s %s is not yanked, so there is nothing to undo"
                                    % (name, vers))
    if not undo and vers in package.yanked:
        raise index_records.Refusal("yank-state", "%s %s is yanked already" % (name, vers))
    notes = ["locks that name %s %s go on building; `add` and `update` skip a yanked "
             "version" % (name, vers)]
    checked = ["the record is valid",
               "%s %s is %s in the index" % (name, vers, "yanked" if undo else "not yanked")]
    _must_own(package, name, who, notes, checked)
    what = "%s %s %s" % ("Unyank" if undo else "Yank", name, vers)
    return Plan(name, what, package.data, [record], notes, checked)


def submit_steps(plan):
    return [
        "fork %s to your account (an existing fork is used)" % index_records.INDEX_REPO,
        "make the branch %s in your fork, from the main of %s" % (plan.branch, index_records.INDEX_REPO),
        "write %s there: the file as it is now, with the line%s above at its end"
        % (plan.path, "s" if len(plan.lines) > 1 else ""),
        "open a pull request into %s titled %s" % (index_records.INDEX_REPO, json.dumps(plan.title)),
    ]


def pull_request_body(plan):
    return "\n".join(
        ["This changes one file of the index, `%s`. It adds %s at the end:" % (
            plan.path, "these lines" if len(plan.lines) > 1 else "this line"),
         "", "```"] + plan.lines + ["```", "",
         "`cargo rattle` checked the record against the rules of the index before it "
         "opened this pull request."]) + "\n"


def submit(plan, sleep=time.sleep):
    """Open the pull request, with the user's own `gh` login. A file of the index
    that changed since the plan was made is never overwritten."""
    api = "repos/" + index_records.INDEX_REPO
    fork = json.loads(run_gh(["api", "-X", "POST", api + "/forks"]))
    owner, full = fork["owner"]["login"], fork["full_name"]
    for _ in range(20):  # a new fork takes a moment
        try:
            run_gh(["api", "repos/" + full])
            break
        except index_records.Refusal:
            sleep(3)
    else:
        raise index_records.Refusal("gh-failed", "the fork %s did not appear" % full)
    main_sha = run_gh(["api", api + "/git/ref/heads/main", "--jq", ".object.sha"]).strip()
    blob, now = None, None
    try:
        current = json.loads(run_gh(["api", api + "/contents/" + plan.path + "?ref=main"]))
        blob, now = current["sha"], base64.b64decode(current["content"])
    except index_records.Refusal as refusal:
        if "404" not in refusal.detail and "Not Found" not in refusal.detail:
            raise
    if now != plan.old:
        raise index_records.Refusal("index-moved", "%s changed in the index since it was read; run the "
                                    "command again" % plan.path)
    run_gh(["api", "-X", "POST", "repos/%s/git/refs" % full,
            "-f", "ref=refs/heads/" + plan.branch, "-f", "sha=" + main_sha])
    put = {"message": plan.title, "branch": plan.branch,
           "content": base64.b64encode(plan.new).decode("ascii")}
    if blob:
        put["sha"] = blob
    run_gh(["api", "-X", "PUT", "repos/%s/contents/%s" % (full, plan.path), "--input", "-"],
           stdin=json.dumps(put))
    out = run_gh(["pr", "create", "--repo", index_records.INDEX_REPO, "--head", "%s:%s" % (owner, plan.branch),
                  "--base", "main", "--title", plan.title, "--body-file", "-"],
                 stdin=pull_request_body(plan))
    return out.strip()


def finish(plan, header, args):
    """Print the entry, and send it only if `--submit` was given."""
    print("cargo rattle: %s" % header)
    for line in plan.checked:
        print("  ok    %s" % line)
    for line in plan.notes:
        print("  note  %s" % line)
    many = len(plan.lines) > 1
    print()
    print("The index file is %s%s. Add %s at its end:" % (
        plan.path, " (a new file)" if plan.old is None else "",
        "these lines" if many else "this line"))
    print()
    for line in plan.lines:
        print(line)
    print()
    if args.registry is not None:
        print("Nothing was sent: this is for the registry %s (%s). Add it there yourself."
              % (index_records.q(args.registry), args.index))
        return
    if not args.submit:
        print("To send it by hand: fork %s, add %s to %s, and open a pull request."
              % (index_records.INDEX_REPO, "the lines" if many else "the line", plan.path))
        print("To let cargo rattle do that with your own `gh` login, run the same command "
              "with --submit.")
        print("Nothing was sent.")
        return
    print("--submit: now, with your own GitHub login (`gh`):")
    for number, step in enumerate(submit_steps(plan), 1):
        print("  %d. %s" % (number, step))
    sys.stdout.flush()
    print("pull request: %s" % submit(plan))


def _source(args):
    """What the author points at: a folder to pack, a .zip that `pack` made, or the
    https:// URL of the uploaded archive. Returns (bytes, url, folder, from_url)."""
    source = args.source or "."
    if source.startswith("https://"):
        return network.fetch(source, safe_files.MOST_BYTES), source, None, True
    if source.startswith("http://"):
        safe_files.die("an archive's URL has to be https://, not %r" % source)
    path = Path(source)
    if path.is_file():
        if path.suffix != ".zip":
            safe_files.die("%s is a file but not a .zip archive" % source)
        data = path.read_bytes()
        if len(data) > safe_files.MOST_BYTES:
            safe_files.die("%s is %d bytes; a package can have %d" % (path, len(data), safe_files.MOST_BYTES))
        return data, args.url, None, False
    out, _, _ = pack.pack_folder(path)
    print("cargo rattle: wrote %s (%d bytes); upload exactly this file"
          % (out, out.stat().st_size))
    return out.read_bytes(), args.url, path, False


def _package_settings(folder):
    """The [package] table of the folder's rattle.toml, if there is one: the file
    is read best-effort, but a table that is there and malformed is refused."""
    if folder is None or not (Path(folder) / "rattle.toml").is_file():
        return {}
    path = Path(folder) / "rattle.toml"
    try:
        with open(path, "rb") as f:
            t = tomllib.load(f)
    except (tomllib.TOMLDecodeError, OSError):
        return {}
    pkg = manifests._package_table(t, path)
    for key in ("license", "description", "repository"):
        if key in pkg and type(pkg[key]) is not str:
            safe_files.die("`package.%s` of %s has to be text" % (key, path))
    return pkg


def refuse_submit_elsewhere(args):
    """`--submit` knows one index, the public one. For another registry it would show a
    private package to everyone, so it stops before anything else happens."""
    if args.submit and args.registry is not None:
        safe_files.die("--submit opens a pull request on %s, and the index here is the registry %s. "
                       "Nothing was sent; run it without --submit for the line to add yourself"
                       % (index_records.INDEX_REPO, index_records.q(args.registry)))


def cmd_publish(args):
    refuse_submit_elsewhere(args)
    data, url, folder, from_url = _source(args)
    settings = _package_settings(folder)
    license = args.license or settings.get("license")
    description = args.description or settings.get("description")
    repository = args.repository or settings.get("repository")
    if not license:
        safe_files.die("a package needs a license: give --license (an SPDX expression like "
                       "\"Apache-2.0\"), or put `license` into the [package] of rattle.toml")
    manifest = archive_reading.read_archive_manifest(data)
    if not url and repository and repository.startswith("https://github.com/"):
        url = "%s/releases/download/v%s/%s-%s.zip" % (
            repository.rstrip("/"), manifest["version"], manifest["name"], manifest["version"])
        print("cargo rattle: no --url, so the archive's URL is the release asset of the "
              "repository: %s" % url)
    if not url:
        safe_files.die("give the URL that the archive will be at, with --url: the index holds that "
                       "URL and the sha256, and its bot downloads from it. Upload the archive there")
    archive = {"sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}
    plan = plan_publish(package_index.IndexSource(args.index), archive, manifest, url=url, license=license,
                        description=description, repository=repository,
                        who=identity(args.owner))
    if from_url:
        plan.checked.append("the url serves this archive (it was downloaded from there)")
    elif args.submit:
        # The bot downloads the url, so the same bytes have to be there: else its
        # pull request is refused, and counts against the downloads of the day.
        got = hashlib.sha256(network.fetch(url, safe_files.MOST_BYTES)).hexdigest()
        if got != archive["sha256"]:
            raise index_records.Refusal("dl-hash", "the file at %s has the sha256 %s, and this archive "
                                        "has %s: upload this archive there first" % (
                              index_records.q(url, 80), got, archive["sha256"]))
        plan.checked.append("the url serves this archive (same sha256)")
    else:
        plan.notes.append("the url was not asked. Upload the archive there, then run this "
                          "command with --submit, which first checks that the url serves "
                          "these bytes")
    finish(plan, "publish %s %s (sha256 %s, %d bytes)" % (
        manifest["name"], manifest["version"], archive["sha256"], archive["size"]), args)


def cmd_yank(args):
    refuse_submit_elsewhere(args)
    undo = getattr(args, "undo", False) or args.cmd == "unyank"
    if undo and args.reason:
        safe_files.die("an undo has no reason: the index's `unyank` record has none")
    if not undo and not args.reason:
        safe_files.die("a yank needs a reason that people read, like: cargo rattle yank %s %s "
                       "\"unsound contract of Request::parse\"" % (args.name, args.version))
    plan = plan_yank(package_index.IndexSource(args.index), args.name, args.version, args.reason, undo,
                     identity(args.owner))
    finish(plan, "%s %s %s" % ("unyank" if undo else "yank", args.name, args.version), args)
