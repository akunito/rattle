# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Reading the package index, from a folder or a URL.

Owns: where a package's file is, and its lines.
Never: the rules of a record (index_records), or changing the index (publish).
"""

from pathlib import Path

from . import index_records, network


class IndexSource:
    """The index, as a folder (a checkout of the index repository) or as the
    https:// address that serves its files."""

    def __init__(self, where):
        if where.startswith("http://"):
            raise index_records.Refusal("dl-scheme", "the index has to be a folder or an https:// address")
        self.where = where
        self.local = not where.startswith("https://")
        if not self.local and not where.endswith("/"):
            self.where += "/"
        if self.local and not Path(where).is_dir():
            raise index_records.Refusal("index-missing", "%s is not a folder: the index is a checkout of "
                                        "openrattleorg/crates-index, or the https:// address that serves "
                                        "its files" % index_records.q(where, 100))

    def read(self, rel):
        """The bytes of a file of the index, or None if there is none."""
        if self.local:
            path = Path(self.where) / rel
            return path.read_bytes() if path.is_file() else None
        return network.fetch(self.where + rel, index_records.MOST_FILE + 1, missing_ok=True)

    def names(self):
        """The names of all packages, or None if the index is an address (it has no
        list of files)."""
        if not self.local:
            return None
        return [p.stem for p in sorted((Path(self.where) / "packages").glob("*/*.json"))
                if index_records._INDEX_NAME.fullmatch(p.stem)]


def package_path(name):
    return "packages/%s/%s.json" % (name[:2], name)


def read_lines(data, where):
    """The lines of a text file of the index (reserved.txt, hosts.txt): one entry
    per line, `\\n`, no blank line."""
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        raise index_records.Refusal("index-invalid", "%s is not UTF-8" % where) from None
    if text and not text.endswith("\n"):
        raise index_records.Refusal("index-invalid", "%s does not end in a newline" % where)
    lines = text.split("\n")[:-1] if text else []
    if any(not line for line in lines):
        raise index_records.Refusal("index-invalid", "%s has a blank line" % where)
    return lines


class PackageFile:
    """What the lines of a package file say so far (readers ignore unknown keys
    and record types)."""

    def __init__(self, data, name):
        self.data = data
        self.owners = []
        self.versions = {}
        self.yanked = set()
        if not data.endswith(b"\n"):
            raise index_records.Refusal("index-invalid", "%s does not end in a newline" % package_path(name))
        for number, raw in enumerate(data.split(b"\n")[:-1], 1):
            where = "%s line %d" % (package_path(name), number)
            try:
                record = index_records.loads_strict(raw.decode("utf-8"))
            except (index_records.Refusal, UnicodeDecodeError) as error:
                raise index_records.Refusal("index-invalid", "%s of the index is not valid: %s"
                                            % (where, getattr(error, "detail", error))) from None
            kind = record.get("t") if type(record) is dict else None
            if kind in ("version", "yank", "unyank") and type(record.get("vers")) is not str:
                raise index_records.Refusal("index-invalid",
                                            "%s of the index is not valid: `vers` has to be text" % where)
            if kind == "owners":
                self.owners = record.get("github", [])
            elif kind == "version":
                self.versions[record.get("vers")] = record
            elif kind == "yank":
                self.yanked.add(record.get("vers"))
            elif kind == "unyank":
                self.yanked.discard(record.get("vers"))

    def owner_ids(self):
        return {it.get("id") for it in self.owners if type(it) is dict}

    def owner_names(self):
        return ", ".join(str(it.get("login")) for it in self.owners if type(it) is dict)


def read_package(index, name):
    data = index.read(package_path(name))
    if data is None:
        return None
    if len(data) > index_records.MOST_FILE:
        raise index_records.Refusal("file-size", "%s has more than %d bytes"
                                    % (package_path(name), index_records.MOST_FILE))
    return PackageFile(data, name)


def read_hosts(index):
    data = index.read("hosts.txt")
    if data is None:
        raise index_records.Refusal("hosts-invalid", "the index has no hosts.txt yet, so no new "
                                    "version can be published there (a download may only ask the hosts "
                                    "of that file)")
    hosts = read_lines(data, "hosts.txt")
    for number, host in enumerate(hosts, 1):
        if "/" in host or index_records.url_problem("https://" + host) or host in hosts[:number - 1]:
            raise index_records.Refusal("hosts-invalid", "hosts.txt line %d is %s, and has to be a "
                                        "lowercase host name that no line has before" % (number, index_records.q(host)))
    return hosts


def read_reserved(index):
    data = index.read("reserved.txt")
    if data is None:
        raise index_records.Refusal("reserved-invalid", "the index has no reserved.txt")
    return read_lines(data, "reserved.txt")
