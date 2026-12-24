# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle tree`: the graph as lines of text.

Owns: the drawing.
Never: finding the packages (dependency_graph).
"""

import sys
from pathlib import Path

from . import dependencies, dependency_graph, workspace

# The characters that draw a tree, as `cargo tree --charset` has them.
TREE_CHARS = {
    "utf8": {"mid": "├── ", "last": "└── ", "bar": "│   ", "gap": "    "},
    "ascii": {"mid": "|-- ", "last": "`-- ", "bar": "|   ", "gap": "    "},
}


def _tree_charset(wanted):
    """`wanted`, or utf8 when the output can show it and ascii when it cannot."""
    if wanted:
        return wanted
    try:
        TREE_CHARS["utf8"]["mid"].encode(sys.stdout.encoding or "ascii")
        return "utf8"
    except UnicodeEncodeError:
        return "ascii"


def tree_lines(graph, charset="utf8"):
    """The dependency tree of `graph` (from read_graph) as lines of text, drawn the
    way `cargo tree` does. A package shown before is marked `(*)` and not opened
    again. A package whose own manifest is not here is a leaf, and says why."""
    chars = TREE_CHARS[charset]
    nodes = {n["name"]: n for n in graph["packages"]}
    root = graph["root"]
    folder = Path(root["manifest_path"]).parent.as_posix()
    package = root["package"]
    lines = ["%s v%s (%s)" % (package["name"], package["version"], folder) if package
             else "program (%s)" % folder]
    opened = set([package["name"]] if package else [])
    repeated = []

    def label(edge, node):
        if node is None:
            return "%s (not in packages)" % edge["name"]
        text = "%s v%s" % (node["name"], node["version"])
        if node["status"] == "path":
            text += " (%s)" % node["local_path"]
        if node["dependencies"] is None:
            text += " (manifest not available: %s)" % dependencies.STATUS_NOTES[node["status"]]
        if edge["found"] and edge["compatible"] is False:
            text += " (needs %s)" % edge["req"]
        return text

    def walk(edges, prefix):
        for i, edge in enumerate(edges):
            last = i == len(edges) - 1
            node = nodes.get(edge["name"])
            text = label(edge, node)
            below = node["dependencies"] if node is not None else None
            if below:
                if edge["name"] in opened:
                    text += " (*)"
                    repeated.append(text)
                    below = None
            lines.append(prefix + (chars["last"] if last else chars["mid"]) + text)
            if below:
                opened.add(edge["name"])
                walk(below, prefix + (chars["gap"] if last else chars["bar"]))

    walk(root["dependencies"], "")
    if repeated:
        lines += ["", "(*) package tree already displayed"]
    return lines


def cmd_tree(args):
    archives = Path(args.archives) if args.archives else None
    charset = _tree_charset(args.charset)
    found = workspace.locate(args.folder or ".")
    if found is None:
        workspace.check_standalone_selection(args.folder or ".", args)
        graph = dependency_graph.read_graph(args.folder, archives)
        print("\n".join(tree_lines(graph, charset)))
        return
    chosen = {m.path for m in workspace.select_members(found[0], found[1], args)}
    graph = dependency_graph.read_graph(args.folder, archives)
    blocks = []
    for member in graph["workspace"]["members"]:
        if member["path"] in chosen:
            one = {"root": {"manifest_path": member["manifest_path"],
                            "package": member["package"],
                            "dependencies": member["dependencies"]},
                   "packages": graph["packages"]}
            blocks.append("\n".join(tree_lines(one, charset)))
    print("\n\n".join(blocks))
