# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Packages of a git repository: `cargo rattle add --git`, and reading one at its commit.

Owns: every start of `git`, and which URLs and names of a commit are accepted.
Never: archives of the index (package_index).
"""

import hashlib
import io
import json
import os
import posixpath
import re
import subprocess
import tempfile
from pathlib import PurePosixPath

from . import archive_reading, entries, index_records, manifests, pack, safe_files, system_programs

# Packages from a git repository: `cargo rattle add --git URL`. Cargo's git dependency names a
# branch, and Cargo.lock has the commit. Here `packages` is the lock itself, so the entry has the
# commit, and the sha256 of the archive that `pack` makes from the package's folder in it. From
# there on it is an archive like any other: vendor, lock and build check it the same way.
#
# The repository is not trusted. No file of it is ever checked out: its files are read from
# git's own store, byte for byte, so no hook, filter, line-end setting, link or submodule of it
# has any effect. git is asked for https:// (and file:///) addresses only, never through a shell.

GIT_SECONDS = 600
# What makes git work on another repository than the one it is given, or gives it settings that the
# user did not write in a file (git rev-parse --local-env-vars).
_GIT_LOCAL_ENV = {
    "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_CONFIG", "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS", "GIT_DIR", "GIT_GRAFT_FILE", "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE", "GIT_NAMESPACE", "GIT_NO_REPLACE_OBJECTS", "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX", "GIT_QUARANTINE_PATH", "GIT_REPLACE_REF_BASE", "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE"}
_GIT_REV = re.compile(r"[0-9a-f]{7,64}")
# git's own rule for the names of branches and tags (git-check-ref-format), as what they may not have.
_NOT_IN_A_REF = re.compile(r"[\x00-\x20\x7f~^:?*\[\\]|\.\.|@\{|//|/\Z|\A/|\.\Z")


def git_url_problem(url):
    """Why this is not the address of a repository that `add --git` takes, or None."""
    if len(url) > index_records.MOST_URL:
        return "is longer than %d characters" % index_records.MOST_URL
    if not re.fullmatch(r"[!-~]+", url) or re.search(r"[\\\"'<>`{}|^?#]", url):
        return "has a space, a query, a fragment or another character that no such address has"
    if url.startswith("file:///"):
        return None
    if not url.startswith("https://"):
        return "has to start with https:// (or file:/// for a repository of this machine)"
    host = url[len("https://"):].split("/")[0]
    if "@" in host:
        return ("has a user name or a token in it, which would be written into %s: git's own "
                "credential helper signs you in" % safe_files.MANIFEST)
    if not re.fullmatch(r"[0-9A-Za-z.-]+(:[0-9]+)?|\[[0-9A-Fa-f:.]+\](:[0-9]+)?", host):
        return "has no host"
    return None


class _GitRepo:
    """What a dependency needs of the repository at `url`, in `folder`, a scratch folder: a bare
    repository of our own, into which `resolve` fetches one commit."""

    def __init__(self, url, folder):
        self.program = system_programs.program_on_path("git")
        if self.program is None:
            raise index_records.Refusal("git-missing", "`git` is not on PATH, and a git dependency needs it")
        self.url, self.folder = url, str(folder)
        self.env = {k: v for k, v in os.environ.items() if k.upper() not in _GIT_LOCAL_ENV}
        # ssh only for a user whose own git settings write https:// addresses as ssh ones: no
        # address and no answer of a server leads there.
        self.env.update(GIT_ALLOW_PROTOCOL="file" if url.startswith("file:") else "https:ssh",
                        GIT_TERMINAL_PROMPT="0", GCM_INTERACTIVE="never", LC_ALL="C",
                        GIT_NO_REPLACE_OBJECTS="1")
        self.run("init", "--quiet", "--bare", "--template=")

    def run(self, *args, stdin=b""):
        """The output of `git ARGS` as bytes, or a Refusal with git's own reason."""
        # Every option is ours, and an address or a name from outside never starts with a dash.
        command = [self.program, "-c", "core.hooksPath=" + os.devnull, "-c", "core.fsmonitor=false",
                   "-c", "gc.auto=0", "-c", "maintenance.auto=false", "--git-dir=" + self.folder]
        try:
            done = subprocess.run(command + list(args), input=stdin, capture_output=True,
                                  env=self.env, cwd=self.folder, timeout=GIT_SECONDS)
        except subprocess.TimeoutExpired:
            raise index_records.Refusal("git-failed", "`git %s` took more than %d minutes"
                                        % (args[0], GIT_SECONDS // 60)) from None
        except OSError as e:
            raise index_records.Refusal("git-failed", "git could not be started: %s" % e) from None
        if done.returncode != 0:
            said = [l.strip() for l in done.stderr.decode("utf-8", "replace").splitlines() if l.strip()]
            why = next((l for l in said if l.startswith(("fatal:", "error:"))), said[-1] if said else
                       "it ended with %d" % done.returncode)
            raise index_records.Refusal("git-failed", "`git %s` of %s failed: %s" % (
                args[0], self.url, "".join(c if c.isprintable() else " " for c in why)[:300]))
        return done.stdout

    def _fetch(self, *refs, whole=False):
        self.run("fetch", "--quiet", "--no-tags", "--no-recurse-submodules",
                 *([] if whole else ["--depth=1"]), self.url, *refs)

    def _commit(self, name):
        return self.run("rev-parse", "--verify", "--quiet", name + "^{commit}").decode("ascii").strip()

    def resolve(self, branch=None, tag=None, rev=None):
        """The full name of the commit that is meant (default: what the repository's HEAD is),
        which is here afterwards."""
        for what, text in (("branch", branch), ("tag", tag)):
            if text is not None and (not text or _NOT_IN_A_REF.search(text)):
                raise index_records.Refusal("git-ref", "%s is not the name of a %s" % (index_records.q(text), what))
        if rev is None or rev.startswith("refs/"):
            if rev is not None and _NOT_IN_A_REF.search(rev):
                raise index_records.Refusal("git-ref", "%s is not the name of a ref" % index_records.q(rev))
            wanted = rev or ("refs/heads/" + branch if branch is not None else
                             "refs/tags/" + tag if tag is not None else "HEAD")
            self._fetch("+%s:refs/rattle/wanted" % wanted)
            return self._commit("refs/rattle/wanted")
        if not _GIT_REV.fullmatch(rev):
            raise index_records.Refusal("git-ref", "--rev takes a commit, 7 or more digits 0-9 and a-f, or a name "
                                        "that starts with refs/, not %s" % index_records.q(rev))
        if index_records._COMMIT.fullmatch(rev):
            try:
                self._fetch("+%s:refs/rattle/wanted" % rev)
                return self._commit("refs/rattle/wanted")
            except index_records.Refusal:
                pass  # an older server gives a commit only through a branch or a tag
        self._fetch("+refs/heads/*:refs/rattle/heads/*", "+refs/tags/*:refs/rattle/tags/*", whole=True)
        try:
            return self._commit(rev)
        except index_records.Refusal:
            raise index_records.Refusal("git-ref", "no branch and no tag of %s has the one commit %s"
                                        % (self.url, rev)) from None

    def files(self, commit):
        """{path: (mode, object, size)} of everything in the commit. A submodule has no size."""
        found = {}
        for line in self.run("ls-tree", "-r", "-z", "-l", "--full-tree", commit).split(b"\0"):
            if line:
                head, _, path = line.partition(b"\t")
                mode, _kind, name, size = head.split()
                found[path.decode("utf-8", "surrogateescape")] = (
                    mode.decode("ascii"), name.decode("ascii"), int(size) if size != b"-" else 0)
        return found

    def read(self, names):
        """The bytes of each of the objects."""
        out = self.run("cat-file", "--batch", stdin="".join(n + "\n" for n in names).encode("ascii"))
        found, at = [], 0
        for name in names:
            end = out.index(b"\n", at)
            head = out[at:end].split()
            if len(head) != 3 or head[0] != name.encode("ascii") or head[1] != b"blob":
                raise index_records.Refusal("git-failed", "git did not give the file %s of %s" % (name, self.url))
            at = end + 1 + int(head[2])
            found.append(out[end + 1:at])
            at += 1
        return found

    def packages(self, files):
        """[(folder, manifest)] of the packages in the commit: every `Rattle.json` that has a name, a
        version and crates. The one of a program or of a workspace's root has not."""
        paths = [p for p, (mode, _name, size) in sorted(files.items())
                 if posixpath.basename(p) == safe_files.MANIFEST and mode.startswith("100") and size <= index_records.MOST_MANIFEST]
        found = []
        for path, data in zip(paths, self.read([files[p][1] for p in paths])):
            try:
                manifest = json.loads(data)
            except (ValueError, RecursionError):
                continue
            if type(manifest) is dict and type(manifest.get("name")) is str \
                    and type(manifest.get("version")) is str and type(manifest.get("crates")) is dict:
                found.append((posixpath.dirname(path), manifest))
        return found

    def archive(self, files, folder, manifest):
        """The bytes of the archive that `pack` makes of the package in `folder` of the commit."""
        members, size = [], 0
        for path in sorted(files):
            if folder and not path.startswith(folder + "/"):
                continue
            rel = path[len(folder) + 1:] if folder else path
            if rel == safe_files.MANIFEST or pack._skip(PurePosixPath(rel), PurePosixPath(".")) or (
                    "/" not in rel and rel.endswith(".zip") and rel.startswith(manifest["name"] + "-")):
                continue
            mode, name, length = files[path]
            if not mode.startswith("100"):
                raise index_records.Refusal("git-tree", "%s is a %s, and a package holds files and folders only" % (
                    index_records.q(path), {"120000": "link", "160000": "submodule"}.get(mode, "special file")))
            try:
                rel.encode("utf-8")
            except UnicodeEncodeError:
                raise index_records.Refusal("git-tree", "the name of the file %s is not UTF-8" % index_records.q(path)) from None
            size += length
            members.append((rel, name))
        if size > safe_files.MOST_BYTES:
            raise index_records.Refusal("dl-size", "the package has %d bytes; a package can have %d" % (size, safe_files.MOST_BYTES))
        out = io.BytesIO()
        pack.write_package_zip(out, manifest, zip((rel for rel, _ in members),
                                                  self.read([name for _, name in members])))
        return out.getvalue()


def _git_entry_problem(entry):
    """Why a git entry, which anyone may have written, cannot be fetched, or None."""
    why = git_url_problem(entry["git"])
    if why:
        return "its `git` %s" % why
    if not index_records._COMMIT.fullmatch(entry["commit"]):
        return "its `commit` has to be the full name of a commit, not %s" % index_records.q(entry["commit"])
    folder = entry.get("folder")
    if folder is not None and ("\\" in folder or any(p in ("", ".", "..") for p in folder.split("/"))):
        return "its `folder` has to be a folder of the repository, like crates/util, not %s" % index_records.q(folder)
    return None


def add_from_git(args):
    """`add --git URL [NAME]`: the package of the repository with that name, or its only one, as
    `cargo add --git` finds it. The entry has the commit, so a later push changes nothing."""
    why = git_url_problem(args.git)
    if why:
        safe_files.die("the address of the repository %s" % why)
    wanted = args.url
    if wanted is not None and not safe_files._NAME_OK.fullmatch(wanted):
        safe_files.die("with --git, add takes the name of a package in the repository, not %s" % index_records.q(wanted))
    with tempfile.TemporaryDirectory(prefix="cargo-rattle-git-") as tmp:
        repo = _GitRepo(args.git, tmp)
        commit = repo.resolve(args.branch, args.tag, args.rev)
        files = repo.files(commit)
        packages = repo.packages(files)
        found = [it for it in packages if wanted is None or it[1]["name"] == wanted]
        names = sorted({manifest["name"] for _folder, manifest in packages})
        if not found:
            safe_files.die("%s has no package%s at the commit %s%s" % (
                args.git, " " + wanted if wanted else "", commit[:12],
                "; it has " + ", ".join(index_records.q(n) for n in names[:20]) if names else
                ": no %s with a `name`, a `version` and `crates`" % safe_files.MANIFEST))
        if len(found) > 1:
            if wanted is None and len(names) > 1:
                safe_files.die("%s has %d packages: name the one to add, as in `cargo rattle add --git %s %s`; "
                               "it has %s" % (args.git, len(found), args.git, names[0],
                                              ", ".join(index_records.q(n) for n in names[:20])))
            safe_files.die("%s has the package %s more than once: %s" % (
                args.git, found[0][1]["name"], ", ".join(index_records.q(f or ".") for f, _m in found[:20])))
        folder, manifest = found[0]
        data = repo.archive(files, folder, manifest)
    manifest = archive_reading.read_archive_manifest(data)  # the rules of every archive
    name, version = manifest["name"], manifest["version"]
    problem = entries._entry_problem(name, version)
    if problem:
        safe_files.die("the manifest in %s names %s %s, and %s" % (args.git, index_records.q(name), index_records.q(version), problem))
    if len(data) > safe_files.MOST_BYTES:
        safe_files.die("the package is %d bytes; a package can have %d" % (len(data), safe_files.MOST_BYTES))
    # The archive's manifest is a stranger's file, and the entry below is written before
    # the note is printed: refuse a `requires` that the note cannot read, as `_package_info`
    # does, so that nothing is written for a package that this command cannot describe.
    requires = manifests._manifest_requires(manifest, args.git)
    entry = {"version": version, "git": args.git, "commit": commit}
    if folder:
        entry["folder"] = folder
    entry["sha256"] = hashlib.sha256(data).hexdigest()
    manifests.write_program_entry(name, entry)
    print("cargo rattle: added %s %s (%s)" % (name, version, entries._git_label(entry)))
    print("  sha256: %s" % entry["sha256"])
    if requires:
        print("  note: it requires %s" % ", ".join("%s %s" % kv for kv in sorted(requires.items())))
    print("  wrote the entry into %s; `cargo rattle build` fetches it. Bazel fetches nothing from "
          "git: for a build with Bazel, `cargo rattle vendor` copies it into the project" % safe_files.PROGRAM_MANIFEST)
