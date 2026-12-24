#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""Find the run of bootstrap.yml that built the compiler of one commit from source, for last-compiler.yml.

A commit may need a newer compiler than the last one, for instance when library/core
names a lang item that the last one doesn't know. Then only a build from source gives
its compiler: `gh workflow run bootstrap.yml --ref BRANCH`.

Such a run counts if all of it passed, for exactly this commit, and if it is a run of
this repository's own branch. A pull request of a fork can put any file under the
same name. GitHub keeps the file for 30 days.

COMMIT and GITHUB_REPOSITORY come from the environment.

Usage: source_build.py    prints run=ID for GITHUB_OUTPUT, or run= if there is none
"""
import json
import os
import re
import subprocess
import sys

STARTS = ("schedule", "workflow_dispatch")


def gh(path):
    return json.loads(subprocess.run(["gh", "api", path], check=True, stdout=subprocess.PIPE, text=True).stdout)


def source_build(repo, commit, api=gh):
    """The id of the newest run that counts and still has its compiler, or None."""
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError(f"{commit!r} is not the full id of a commit")
    runs = api(f"repos/{repo}/actions/workflows/bootstrap.yml/runs?head_sha={commit}&status=success&per_page=100")
    for run in runs["workflow_runs"]:
        own = (run["head_repository"] or {}).get("full_name") == repo
        if not own or run["event"] not in STARTS or run["conclusion"] != "success" or run["head_sha"] != commit:
            continue
        # A run that began with the last compiler has no file of this name.
        found = api(f"repos/{repo}/actions/runs/{run['id']}/artifacts?name=rattle-{commit}")
        if any(not it["expired"] for it in found["artifacts"]):
            return run["id"]
    return None


if __name__ == "__main__":
    if len(sys.argv) > 1:
        sys.exit(__doc__.strip())
    print(f"run={source_build(os.environ['GITHUB_REPOSITORY'], os.environ['COMMIT']) or ''}")
