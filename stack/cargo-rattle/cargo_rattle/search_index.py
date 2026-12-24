# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""`cargo rattle search`: packages of the index by a word.

Owns: the listing's format and the order of the results.
Never: one package's record (package_index).
"""

import json
import sys

from . import index_records, network, package_index, terminal, version_numbers

# search: find packages by name or description, as `cargo search` does. The index
# is one file for each package, and a file can only be asked for by its name
# (rfcs/0554-package-index.md, "Reading it"), so an address cannot be searched
# file by file. The site that is built from the index writes `search.json`, the
# name, description, latest version and yanked mark of every package
# (.github/scripts/crate_site.py), and `search` reads that. An index that is a
# folder (a checkout) needs no such file: its package files are read.

SEARCH_INDEX = "https://crates.openrattle.org/index/"
MOST_SEARCH = 4 << 20  # bytes of search.json; the site builder fails above this
LIMIT, MOST_LIMIT = 10, 100  # results shown by default, and at most (as `cargo search`)


def search_address(where):
    """The address of search.json for the index at the address `where`: the site's top is
    the folder above `index/` (the site builder's default), or `where` itself when the
    index files are at the top (`--index-at .`)."""
    where = where if where.endswith("/") else where + "/"
    return (where[:-len("index/")] if where.endswith("/index/") else where) + "search.json"


def _search_text(value, most=index_records.MOST_TEXT):
    """Text of an index as a line of this terminal shows it: characters that no record may
    have become U+FFFD, so that a package cannot move the cursor or hide words."""
    value = index_records._BAD_TEXT.sub("\ufffd", value)
    return value if len(value) <= most else value[:most - 1] + "\u2026"


def _listing_entry(item, where):
    """One entry of search.json, or a Refusal that names it. The file is not trusted:
    what it holds is shown in a terminal."""
    if type(item) is not dict or type(item.get("name")) is not str \
            or not index_records._INDEX_NAME.fullmatch(item["name"]) or len(item["name"]) > index_records.LONGEST_NAME \
            or type(item.get("version")) is not str or not index_records._VERS.fullmatch(item["version"]) \
            or type(item.get("description")) is not str or type(item.get("yanked")) is not bool:
        raise index_records.Refusal("search-invalid", "%s has an entry that is not {\"name\", \"version\", "
                                    "\"description\", \"yanked\"} of the right forms: %s" % (where, index_records.q(item, 80)))
    return {"name": item["name"], "version": item["version"], "yanked": item["yanked"],
            "description": _search_text(item["description"])}


def read_listing(index):
    """The list of every package of IndexSource `index`, each as {name, version, yanked,
    description}: from its folder, or from the search.json of its site."""
    if index.local:
        listing = []
        for name in index.names():
            file = package_index.read_package(index, name)
            versions = [v for v in file.versions if type(v) is str and index_records._VERS.fullmatch(v)]
            if not versions:
                continue
            open_ = [v for v in versions if v not in file.yanked]
            shown = max(open_ or versions, key=version_numbers._number)
            description = file.versions[shown].get("description", "")
            listing.append({"name": name, "version": shown, "yanked": not open_,
                            "description": _search_text(description) if type(description) is str
                            else ""})
        return listing
    address = search_address(index.where)
    data = network.fetch(address, MOST_SEARCH, missing_ok=True)
    if data is None:
        raise index_records.Refusal("search-missing", "%s is not served, so this index cannot be searched "
                                    "from its address (its files can only be asked for by name). Search a "
                                    "checkout of it with --index FOLDER" % index_records.q(address, 100))
    try:
        items = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, ValueError):
        raise index_records.Refusal("search-invalid", "%s is not valid JSON" % index_records.q(address, 100)) from None
    if type(items) is not list:
        raise index_records.Refusal("search-invalid", "%s is not a list" % index_records.q(address, 100))
    return [_listing_entry(item, index_records.q(address, 100)) for item in items]


def search_matches(listing, query):
    """The entries of `listing` that match every word of `query` (in the name or the
    description, ignoring case), the best first: the name that is the query, then names
    that start with it, then other names that have it, then the rest; by name within each."""
    words = query.lower().split()
    found = []
    for item in listing:
        name, description = item["name"], item["description"].lower()
        if not all(w in name or w in description for w in words):
            continue
        whole = " ".join(words)
        rank = 0 if name == whole else 1 if whole and name.startswith(whole) \
            else 2 if whole and whole in name else 3
        found.append((rank, name, item))
    return [item for _rank, _name, item in sorted(found, key=lambda f: f[:2])]


def cmd_search(args):
    query = " ".join(args.query)
    found = search_matches(read_listing(package_index.IndexSource(args.index)), query)
    if not found:
        print("cargo rattle: no package matches %s" % (index_records.q(query, 60) if query else "anything"),
              file=sys.stderr)
        return
    shown = found[:args.limit]
    heads = ['%s = "%s"' % (item["name"], item["version"]) for item in shown]
    width = max(len(h) for h in heads)
    encoding = getattr(sys.stdout, "encoding", None)
    for head, item in zip(heads, shown):
        notes = " ".join(n for n in ("(yanked)" if item["yanked"] else "", item["description"])
                         if n)
        print(terminal._printable(("%s    # %s" % (head.ljust(width), notes)) if notes else head, encoding))
    if len(found) > len(shown):
        print("... and %d package%s more (use --limit N to see more)"
              % (len(found) - len(shown), "" if len(found) - len(shown) == 1 else "s"))
