# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle proof-status`: the table of what proved what.

Owns: that table.
Never: proving anything; it prints what the manifests say.
"""

import json
import sys
import tomllib
from pathlib import Path

from . import manifests, safe_files


def cmd_proof_status(args):
    """Render the verdict table from rattle.toml's [proof] receipts: what this
    project proved, and what its dependencies proved. The receipts a package
    manager should show, not assert."""
    root = Path.cwd()
    rt = root / "rattle.toml"
    if not rt.exists():
        safe_files.die("no rattle.toml in %s" % root)
    with open(rt, "rb") as f:
        t = tomllib.load(f)
    pkg = manifests._package_table(t, rt)
    name = pkg.get("name", ".")
    if type(name) is not str:
        safe_files.die("`package.name` of %s has to be text" % rt)
    proved = pkg.get("proved", False)
    if not isinstance(proved, bool):
        safe_files.die("package.proved must be a TOML boolean")
    proof = t.get("proof")
    if proof is not None and type(proof) is not dict:
        safe_files.die("`proof` of %s has to be a table" % rt)
    rows = [(name, proved, proof)]
    if args.json:
        out = [{"package": n, "proved": p, "proof": pr} for n, p, pr in rows]
        # TOML reads a bare date or time as one, and a receipt may hold one: the
        # table prints it, so JSON shows the same text instead of failing.
        print(json.dumps(out, indent=2, default=str))
        return
    marks = {True: "✓ proved", False: "✗ unproved"}
    try:  # a Windows pipe is often cp1252, which has no check mark
        "".join(marks.values()).encode(sys.stdout.encoding or "utf-8")
    except UnicodeEncodeError:
        marks = {True: "proved", False: "unproved"}
    for n, p, pr in rows:
        extra = ""
        if pr and pr.get("checked"):
            extra = "  (checked: %s)" % pr["checked"]
        print("%-20s %s%s" % (n, marks[p], extra))
