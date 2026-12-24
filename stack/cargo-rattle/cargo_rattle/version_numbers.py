# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Comparing versions, and choosing among the versions of an index.

Owns: `requires`, and which version satisfies it.
Never: reading the index (package_index).
"""

from . import index_records


def version_satisfies(have, want):
    """Whether version `have` meets `requires` entry `want`: at least `want`, with
    the same first number, or the same first two if that is 0 (the RFC's rule).
    None when either is not a three-number version."""
    if type(have) is not str or type(want) is not str:
        return None
    if not index_records._VERS.fullmatch(have) or not index_records._VERS.fullmatch(want):
        return None
    h = tuple(int(n) for n in have.split("."))
    w = tuple(int(n) for n in want.split("."))
    if h < w:
        return False
    return h[:1] == w[:1] if w[0] > 0 else h[:2] == w[:2]


def _number(version):
    return tuple(int(n) for n in version.split("."))


def _same_line(a, b):
    """Whether two versions are compatible with each other (either one is the older)."""
    low, high = sorted((a, b), key=_number)
    return version_satisfies(high, low) is True


def _release(file, vers):
    """The record of version `vers` of a package file, or None if it has none."""
    record = file.versions.get(vers) if type(vers) is str else None
    return record if type(record) is dict else None


def _record_requires(record, name):
    requires = record.get("requires", {})
    if type(requires) is not dict or any(
            type(k) is not str or type(v) is not str for k, v in requires.items()):
        raise index_records.Refusal("index-invalid", "the index has `requires` of %s %s that is not an "
                                    "object of version texts" % (name, index_records.q(record.get("vers"))))
    return requires


def _record_entry(record, name):
    """The `packages` entry that an index record gives, checked for form, since it goes
    into a file that the build reads."""
    url, digest = record.get("url"), record.get("sha256")
    if type(url) is not str or index_records.url_problem(url) or type(digest) is not str \
            or not index_records._SHA256.fullmatch(digest):
        raise index_records.Refusal("index-invalid", "the index has a record of %s %s whose url or "
                                    "sha256 is not in the form that the index requires"
                                    % (name, index_records.q(record.get("vers"))))
    return {"version": record["vers"], "url": url, "sha256": digest}


def _usable(file, vers):
    """Whether `vers` is a version of the file that is in the right form and not yanked."""
    return type(vers) is str and index_records._VERS.fullmatch(vers) is not None \
        and _release(file, vers) is not None and vers not in file.yanked
