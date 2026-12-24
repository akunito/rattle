#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Check the proofs of named crates at one commit, for prove-crates.yml.

COMMIT and CRATES come from the environment. CRATES has the crates' folders in
rattle/, such as compiler/cli; a comma starts another machine.

  plan      checks both, and prints groups=JSON for GITHUB_OUTPUT, a machine each
  prove     proves the crates one after another with the compiler at
            rattle/build/rattle, and writes what became of each to FOLDER/proved.json
            and all that Bazel printed for it to FOLDER/CRATE.log
  report    compares what was asked for with those files, for the job's summary

Every run also proves LIBRARY once, on a machine of its own if nobody asked for it. The compiler's crates
stand on the library, and a change to one of them can break the library's proofs. The other machines leave
those proofs out, and no others.

A library's proof is its theorem. A program's is its verdict, which also needs the theorems of all the
crates below it, LIBRARY's among them. A crate has passed only if a machine says so for this commit, and
failed only if a step of its own proof did. All else is NOT RUN with the reason: no result, no time
left, no memory left, no room on the disk, no proofs in it, or an error before its proof was tried. The
status of `prove` and of `report` is 0 only when every crate has passed.

The errors of one proof can be megabytes. The job's log and the results show the first of them.

Usage: prove_crates.py plan
       prove_crates.py prove SOURCES DISK_CACHE MINUTES FOLDER
       prove_crates.py report FOLDER
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

PASSED, FAILED, NOT_RUN = "passed", "failed", "NOT RUN"
FULL = "the disk is nearly full"
MOST_MACHINES = 8
MAIN = "refs/heads/main"
# Proved in every run, each with its tests and all crates below it. Most crates stand on these.
LIBRARY = ("library/core", "library/std")
# The package that prove() adds to a checkout. It has a theorem_test for each library that is proved.
PACKAGE = "prove-crates"
NO_MEMORY = re.compile(r"\(Killed\)|Exit 137|signal 9|Out of memory|bad_alloc")
ERROR = re.compile(r"(?m)^ERROR: (?:\S*/rattle/)?(.*)")
# An error's first line, by Bazel or by the compiler, and what follows it up to an empty line.
ERRORS = re.compile(r"(?m)^(?:ERROR|FATAL|error)\b.*(?:\n.+)*")
# What Bazel says of its own work, and not the output of a step.
PROGRESS = re.compile(r"(?:INFO|WARNING|ERROR|FATAL|Loading|Analyzing|Computing)\b|\[[\d,]+ / [\d,]+\]")
# Without this Bazel leaves out all the output of a step that prints more than 1 MB.
OPTIONS = "common --curses=no --show_progress_rate_limit=60 --experimental_ui_max_stdouterr_bytes=-1\n"
MEMORY = Path("/proc/meminfo")
# The free megabytes at which a proof ends. A machine whose disk is full stops at once, and its result is lost.
ROOM = 5000
# Where Bazel, the workflow and the proofs keep their files.
PLACES = (Path.home(), Path(tempfile.gettempdir()))


def machines(crates):
    """The crates of each machine, in the order they were asked for."""
    groups = [group.split() for group in crates.split(",")]
    named = [crate for group in groups for crate in group]
    if not all(groups):
        raise ValueError("name at least one crate for each machine, such as: compiler/cli compiler/cli/rattle, compiler/typeck")
    for crate in named:
        if not re.fullmatch(r"[a-z][a-z0-9_-]*(/[a-z0-9_-]+)*", crate):
            raise ValueError(f"{crate!r} is not a folder in rattle/, such as compiler/cli")
        if named.count(crate) > 1:
            raise ValueError(f"{crate} is named twice")
    if len(groups) > MOST_MACHINES:
        raise ValueError(f"that is {len(groups)} machines, and one run may take {MOST_MACHINES}")
    # First, since the other results stand on it.
    library = [crate for crate in LIBRARY if crate not in named]
    return [library, *groups] if library else groups


def full_id(commit):
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError(f"{commit!r} is not the full id of a commit")
    return commit


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, text=True)


def plan(commit, crates, ref):
    """The machines as the workflow's matrix."""
    groups = machines(crates)
    if git("cat-file", "-e", f"{full_id(commit)}^{{commit}}").returncode:
        # A commit of a fork's pull request is on no branch here, but GitHub gives it by its id.
        if git("fetch", "-q", "--depth=1", "--filter=blob:none", "origin", commit).returncode:
            raise ValueError(f"this repository has no commit {commit}")
    # What a run on main caches, runs on every branch read. So main runs only code of people who may push here.
    if ref == MAIN and not git("branch", "-r", "--contains", commit).stdout.strip():
        raise ValueError(f"{commit} is on no branch of this repository. Start the workflow on another branch than main for it")
    for crate in (crate for group in groups for crate in group):
        if git("cat-file", "-e", f"{commit}:rattle/{crate}/BUILD.bazel").returncode:
            raise ValueError(f"rattle/{crate} is no crate at {commit}: it has no BUILD.bazel")
    return [{"name": "-".join(group).replace("/", "-")[:80], "crates": " ".join(group)} for group in groups]


def target(crate, kinds):
    """The kind and the label of the one crate with proofs among what `bazel query --output=label_kind` lists of a package.

    A program that calls foreign code is linked from the library NAME.crate. NAME.tests is the crate once more.
    """
    found = []
    for line in kinds.splitlines():
        kind, _, label = line.partition(" rule ")
        name = label.rpartition(":")[2]
        if kind in ("_library", "_binary") and "." not in name.removesuffix(".crate"):
            found.append((kind, label))
    if len(found) != 1:
        raise ValueError(f"rattle/{crate} has {len(found)} crates, and this needs one: {' '.join(label for _, label in found)}")
    return found[0]


def ask(bazel, workspace, crate, *query):
    """What `bazel query` prints about a crate."""
    said = subprocess.run([*bazel, "query", *query], cwd=workspace, capture_output=True, text=True)
    if said.returncode:
        raise ValueError(f"Bazel can't read rattle/{crate}: {said.stderr[-1500:]}")
    return said.stdout


def proved_target(bazel, workspace, crate):
    """The kind and the label of the crate's target. A crate with `proved = False` has no theorem that could pass or fail."""
    kind, label = target(crate, ask(bazel, workspace, crate, "--output=label_kind", f"//{crate}:*"))
    if ask(bazel, workspace, crate, f"attr(proved, 0, {label})").strip():
        raise ValueError("it has no proofs (proved = False)")
    return kind, label


def others_below(label):
    """The query for the crates that a proof of this one checks too, except LIBRARY and what is below that.

    Bazel checks a crate below another if it has `proves_on_build`. NAME.tests is below NAME.
    """
    library = " + ".join(f"//{crate}" for crate in LIBRARY)
    return f"attr(proves_on_build, 1, attr(proved, 1, deps({label}))) except deps({library}) except {label}"


def theorems(labels):
    """The build file of PACKAGE, with a test for each library's theorem."""
    tests = (f'theorem_test(name = "theorem-{number}", size = "small", crate = "{label}")' for number, label in enumerate(labels))
    return "\n".join(['load("//tests:defs.bzl", "theorem_test")', "", *tests, ""])


def check(bazel, workspace, crate, kind, label):
    """What Bazel has to do for the crate's proof.

    With a library's theorem Bazel also proves the crates below it, as validations. The machine of LIBRARY does
    just that. The others do without validations, and give each crate below that LIBRARY's machine doesn't prove
    a test of its own.

    The rule of a program gives no theorem to a theorem_test, but its executable comes only from a verdict. A
    verdict_test would do no more than build that, and can only stand in the program's own package.
    """
    if kind == "_binary":
        return ["build", label]
    below, options = [], []
    if crate not in LIBRARY:
        below = ask(bazel, workspace, crate, "--noimplicit_deps", others_below(label)).split()
        options = ["--norun_validations"]
    package = Path(workspace, PACKAGE)
    package.mkdir(exist_ok=True)
    Path(package, "BUILD.bazel").write_text(theorems([label, *below]))
    # NAME.tests is visible only to its own package.
    return ["test", "--nocheck_visibility", *options, f"//{PACKAGE}:all"]


def outcome(crate, status, log):
    """What Bazel's status and output say of the crate's proof."""
    if status == 0:
        return PASSED, ""
    if NO_MEMORY.search(log):
        return NOT_RUN, "the machine ran out of memory"
    # The words are the progress_message of a proof's steps in rattle/bazel/proofs.bzl.
    if status == 3 or re.search(rf"(?m)^ERROR: .*: Checking the [\w-]+ of //{re.escape(crate)}:\S+ failed: ", log):
        return FAILED, ""
    error = ERROR.search(log)
    return NOT_RUN, "it was not tried: " + (error[1] if error else f"Bazel stopped with status {status}")


def memory_in_use():
    """The megabytes of memory and swap in use on this machine, or 0 where Linux doesn't tell."""
    if not MEMORY.exists():
        return 0
    free = {name: int(rest.split()[0]) for name, _, rest in (line.partition(":") for line in MEMORY.read_text().splitlines())}
    return (free["MemTotal"] - free["MemAvailable"] + free["SwapTotal"] - free["SwapFree"]) // 1024


def free_disk(folder):
    """The megabytes that are free on the disk of a folder."""
    return shutil.disk_usage(folder).free // 1000**2


def limit(end, free):
    """Why no proof may go on at this moment, with `free` megabytes free on the disk, or "" if it may."""
    if time.monotonic() >= end:
        return "no time was left"
    if free < ROOM:
        return FULL
    return ""


class Watch(threading.Thread):
    """Looks at the machine every second while a `with` runs, and ends the process when a limit is reached.

    `most` is the most memory in use so far, `least` the least room on the disk of `folder`, and `why` the limit.
    `folders` are the largest ones at the end. Bazel clears its sandbox when it is stopped, so they are read before."""

    def __init__(self, process, folder, end):
        super().__init__(daemon=True)
        self.process, self.folder, self.end, self.ended = process, folder, end, threading.Event()
        self.most, self.least, self.why = memory_in_use(), free_disk(folder), ""
        self.folders = ""

    def run(self):
        while not self.why and not self.ended.wait(1):
            free = free_disk(self.folder)
            self.most, self.least = max(self.most, memory_in_use()), min(self.least, free)
            self.why = limit(self.end, free)
            if self.why:
                self.folders = largest_folders()
                self.process.terminate()

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *_):
        self.ended.set()
        self.join()
        self.folders = self.folders or largest_folders()


def largest_folders():
    """The 25 largest folders in PLACES, down to the parts of Bazel's own folder, as lines of megabytes and path."""
    said = subprocess.run(["du", "-x", "-m", "-d", "5", *map(str, PLACES)], capture_output=True, text=True, errors="replace").stdout
    sizes = [(int(size), path) for size, _, path in (line.partition("\t") for line in said.splitlines())]
    return "\n".join(f"{size:>7} {path}" for size, path in sorted(sizes, reverse=True)[:25])


def first_errors(output):
    """The first errors, each line and all together cut to a size that can be read, or the last lines if there is no error."""
    lines = [line for error in ERRORS.findall(output) for line in [*error.splitlines()[:30], ""]] or output.splitlines()[-30:]
    return "\n".join(line[:300] for line in lines)[:6000]


def run(command, folder, end, output):
    """Writes all that a command prints to the file `output`, and prints Bazel's progress as it comes.

    Gives its status and the Watch that saw it run."""
    print("+", " ".join(command), flush=True)
    process = subprocess.Popen(command, cwd=folder, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                               errors="replace")
    with Watch(process, folder, end) as watch, open(output, "w") as whole:
        for line in process.stdout:
            whole.write(line)
            if PROGRESS.match(line):
                print(line, end="", flush=True)
        status = process.wait()
    return status, watch


def prove(crates, workspace, bazel, end, folder):
    """{crate: what became of it}, for crates that are proved one after another until a limit is reached.

    All the output of the proof of compiler/cli is then in compiler/cli.log in `folder`."""
    results = {}
    for crate in crates:
        begun, free = time.monotonic(), free_disk(workspace)
        result = {"state": NOT_RUN, "why": limit(end, free), "megabytes": 0, "free": free, "log": "", "folders": ""}
        if not result["why"]:
            try:
                command = check(bazel, workspace, crate, *proved_target(bazel, workspace, crate))
            except ValueError as error:
                result["why"] = str(error)
            else:
                output = Path(folder, crate + ".log")
                output.parent.mkdir(parents=True, exist_ok=True)
                status, watch = run([*bazel, *command], workspace, end, output)
                text = output.read_text()
                state, why = (NOT_RUN, watch.why) if watch.why else outcome(crate, status, text)
                result |= {"state": state, "why": why, "megabytes": watch.most, "free": watch.least,
                           "log": "" if state == PASSED else first_errors(text),
                           "folders": watch.folders}
        results[crate] = result | {"seconds": round(time.monotonic() - begun)}
        print(f"{crate}: {result['state']} {result['why']}", result["log"], sep="\n", flush=True)
        if result["folders"]:
            print("The largest folders, in MB:", result["folders"], sep="\n", flush=True)
    return results


def compare(commit, crates, files):
    """What became of each crate that was asked for. `files` are the results of the machines that wrote one."""
    found = {}
    for file in files:
        for crate, result in file["crates"].items():
            if file["commit"] != commit:
                result = {"state": NOT_RUN, "why": f"its result is of commit {file['commit']}"}
            found[crate] = result
    nothing = {"state": NOT_RUN, "why": "no machine gave a result"}
    return {crate: found.get(crate, nothing) for group in machines(crates) for crate in group}


def summary(commit, results):
    out = [f"## Proofs at {commit}", "", "| Crate | Result | Time | The machine's memory at its peak | Its free disk at the lowest |", "|---|---|---|---|---|"]
    for crate, result in results.items():
        minutes, seconds = divmod(result.get("seconds", 0), 60)
        why = " ".join(result["why"].split()).replace("|", "\\|")[:300]
        out.append(f"| `{crate}` | {result['state']}{': ' + why if why else ''} | {minutes} min {seconds} s | {result.get('megabytes') or '?'} MB "
                   f"| {result.get('free', '?')} MB |")
    for crate, result in results.items():
        if result.get("log"):
            out += ["", f"The first errors of `{crate}` (its machine's artifact has all in {crate}.log):", "", "````text", result["log"].rstrip(), "````"]
        if result["why"] == FULL and result["folders"]:
            out += ["", f"The largest folders after `{crate}`, in MB:", "", "````text", result["folders"], "````"]
    return "\n".join(out) + "\n"


def main(argv):
    commit, crates = os.environ.get("COMMIT", ""), os.environ.get("CRATES", "")
    try:
        if argv == ["plan"]:
            print("groups=" + json.dumps(plan(commit, crates, os.environ.get("GITHUB_REF", MAIN))))
            return 0
        if argv[:1] == ["prove"] and len(argv) == 5:
            sources, cache, minutes, folder = Path(argv[1]).resolve(), argv[2], float(argv[3]), Path(argv[4])
            folder.mkdir(parents=True, exist_ok=True)
            head = git("-C", str(sources), "rev-parse", "HEAD").stdout.strip()
            Path(sources, "rattle/user.bazelrc").write_text(f"build --disk_cache={cache}\n{OPTIONS}")
            results = prove(crates.split(), sources / "rattle", ["bazel"], time.monotonic() + minutes * 60, folder)
            Path(folder, "proved.json").write_text(json.dumps({"commit": head, "crates": results}))
        elif argv[:1] == ["report"] and len(argv) == 2:
            files = [json.loads(path.read_text()) for path in sorted(Path(argv[1]).glob("**/*.json"))]
            results = compare(commit, crates, files)
            text = summary(commit, results)
            print(text)
            if os.environ.get("GITHUB_STEP_SUMMARY"):
                with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
                    out.write(text)
        else:
            sys.exit(__doc__.strip())
    except ValueError as error:
        print(f"::error::{error}".replace("\n", "%0A"), file=sys.stderr)
        return 1
    return 0 if all(it["state"] == PASSED for it in results.values()) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
