# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle metadata`: the graph as JSON.

Owns: that output's fields.
Never: finding the packages (dependency_graph).
"""

import json
from pathlib import Path

from . import dependency_graph


def cmd_metadata(args):
    archives = Path(args.archives) if args.archives else None
    graph = dependency_graph.read_graph(args.folder, archives)
    if args.pretty:
        print(json.dumps(graph, indent=2))
    else:
        print(json.dumps(graph, separators=(",", ":")))
