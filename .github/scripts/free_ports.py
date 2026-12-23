#!/usr/bin/env python3
"""Refuse a test that takes a port number from a listener it then drops.

`TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()` closes
the port as soon as it is read. Whatever is handed that number (a server
program, a second bind) binds it later, and in between any other test running
at the same time can take it. Two servers then share one port and a client
reaches the wrong one: stack/tls's OpenSSL test failed main that way
(MISTAKES.yaml test-port-picked-then-dropped).

The same holds when the drop comes lines later (`drop(listener)`, or the end of
a block whose value is the port), and when the test wants a closed port: another
test can open the "closed" one. No comment excuses it.

Keep the listener and pass it on, or let the server bind port 0 itself and
read back the port it reports. A port that refuses, and that nobody else can be
given, is the local port of an accepted connection held open: `closed_port` in
stack/postgres/src/tests.rs.

Usage: python3 -B .github/scripts/free_ports.py [FILE...]  (default: tracked *.rs)
"""
from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

DROPPED = re.compile(r"TcpListener::bind\([^;]*?(?::|,\s*)0\b[^;]*?\)\s*"
                     r"(?:\.unwrap\(\)|\?|\.expect\([^;]*?\))\s*\.local_addr\(\)")
# A listener on port 0 with a name.
NAMED = re.compile(r"^([ \t]*)let (?:mut )?(\w+)[^=;\n]*=\s*(?:\w+::)*TcpListener::bind\([^;]*?(?::|,\s*)0\b[^;]*;",
                   re.M)


def dropped_later(text: str) -> list[int]:
    """The lines that bind a named listener, read its port, drop it and go on with the port."""
    found = []
    for match in NAMED.finditer(text):
        indent, name = match.groups()
        # rustfmt's layout: the block ends at the first line that is indented less.
        rest = text[match.end():]
        end = re.search(rf"^(?!{indent})[ \t]*\S", rest, re.M) if indent else None
        block = rest[:end.start()] if end else rest
        drop = re.search(rf"\bdrop\({name}\)", block)
        reads = re.finditer(rf"let (?:mut )?(\w+)[^=;]*=[^;]*?\b{name}\s*\.local_addr\(\)", block)
        ports = [read[1] for read in reads if drop and read.start() < drop.start()]
        used = any(re.search(rf"\b{port}\b", block[drop.end():]) for port in ports)
        value = re.search(rf"(?:^|;|\}})\s*{name}\s*\.local_addr\(\)[^;]*\Z", block)
        if used or value:
            found.append(text.count("\n", 0, match.start()) + 1)
    return found


def problems(path: str, text: str) -> list[str]:
    found = []
    numbers = {n for n, line in enumerate(text.splitlines(), 1) if DROPPED.search(line)}
    for number in sorted(numbers.union(dropped_later(text))):
        found.append(f"{path}:{number}: a port picked by a dropped listener; keep the listener "
                     f"or let the server bind port 0 itself (MISTAKES.yaml test-port-picked-then-dropped)")
    return found


def main(argv: list[str]) -> int:
    # (run from any folder: a relative one would list nothing and pass)
    paths = argv or [str(ROOT / p) for p in subprocess.run(
        ["git", "ls-files", "-z", "*.rs"], cwd=ROOT, capture_output=True, check=True, text=True).stdout.split("\0") if p]
    found = []
    for path in filter(None, paths):
        try:
            text = open(path, encoding="utf-8", errors="replace").read()
        except FileNotFoundError:
            continue
        found += problems(path, text)
    for line in found:
        print(line)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
