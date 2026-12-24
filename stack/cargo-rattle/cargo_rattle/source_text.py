# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Reading Rust text without a compiler: where strings and comments end.

Owns: that, and nothing else.
Never: a file, or what the code means.
"""

import re


def _code_without_strings(line, in_block):
    """`line` with its strings, chars and comments blanked, and whether a `/* */` goes on."""
    out, i, n = [], 0, len(line)
    while i < n:
        if in_block:
            end = line.find("*/", i)
            if end < 0:
                return "".join(out), True
            i, in_block = end + 2, False
            continue
        c = line[i]
        if line.startswith("//", i):
            break
        if line.startswith("/*", i):
            in_block = True
            i += 2
        elif c == '"':
            i += 1
            while i < n and line[i] != '"':
                i += 2 if line[i] == "\\" else 1
            i += 1
        elif c == "'":
            found = re.match(r"'(?:\\.[^']*|[^\\'])'", line[i:])
            i += len(found.group(0)) if found else 1
        else:
            out.append(c)
            i += 1
    return "".join(out), in_block


def _comment_end(line, depth):
    """Where the block comment that is open `depth` deep ends in `line` (the index after its
    last `*/`, or None), and how deep it is open at the end of the line. They nest."""
    for found in re.finditer(r"/\*|\*/", line):
        depth += 1 if found.group(0) == "/*" else -1
        if depth == 0:
            return found.end(), 0
    return None, depth


def _long_comment_lines(lines):
    """The text of a `/** */` comment, line by line, without the column of stars that may stand
    before it. The first line, after the `/**`, has an indent of its own."""
    first, rest = lines[0].lstrip(), lines[1:]
    stars = {len(t) - len(t.lstrip()) for t in rest if t.strip()}
    if len(stars) == 1 and all(t.lstrip().startswith("*") for t in rest if t.strip()):
        rest = [t.lstrip()[1:] for t in rest]
    indent = min([len(t) - len(t.lstrip()) for t in rest if t.strip()] or [0])
    return [first] + [t[indent:] for t in rest]
