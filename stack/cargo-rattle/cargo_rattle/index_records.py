# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""The rules of the package index: what a record may say. They mirror its own checks.

Owns: strict JSON, the fields of a record, and the names a package may have.
Never: a file, the network, or a program; everything here is a function of its arguments.
"""

import json
import re

from . import safe_files

INDEX = "https://raw.githubusercontent.com/openrattleorg/crates-index/main/"
INDEX_REPO = "openrattleorg/crates-index"
SHORTEST_NAME, LONGEST_NAME = 3, 32  # in the index only
MOST_RECORD = 4096  # bytes of one line, without its newline
MOST_FILE = 1 << 20  # bytes of a package file
LEAST_ARCHIVE = 22  # the smallest zip there is
MOST_TEXT = 280  # characters of a description or a yank reason
MOST_URL = 1024  # characters of a url or repository
MOST_LICENSE = 128
MOST_REQUIRES = 32
MOST_DIGITS = 18
MOST_JSON_DEPTH = 6
MOST_MANIFEST = 1 << 20
MOST_MANIFEST_DEPTH = 16
MOST_ENTRIES = 10_000  # V5
MOST_UNPACKED = 256 << 20  # V5
MOST_NAME_BYTES = 200  # V5: an entry name
MOST_PART_BYTES = 64  # V5: one part of it
MOST_FOLDERS_DEEP = 16  # V5
_VERS = re.compile(r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}")
_SHA256 = re.compile(r"[0-9a-f]{64}")
_INDEX_NAME = re.compile(r"[a-z][a-z0-9]*")
_LOGIN = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,38}")
_COMMIT = re.compile(r"(?:[0-9a-f]{40}|[0-9a-f]{64})")
_CRATE_TAIL = re.compile(r"[a-z0-9_]*")
# One spelling for one URL: https, a lowercase host, no port, user name, query or
# fragment, and a path of unreserved characters and `/`, with `%XX` for any other byte.
_URL = re.compile(r"https://([a-z0-9.-]+)((?:/[A-Za-z0-9._~%-]*)*)")
_ESCAPE = re.compile(r"%([0-9A-F]{2})")
_UNRESERVED = frozenset(
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
# Characters that no text of a record may have: controls, direction controls, zero
# width and filler characters, spaces but U+0020, private use, tags, non-characters.
_BAD_TEXT = re.compile(
    "[\u0000-\u001f\u007f-\u00a0\u00ad\u034f\u061c\u115f\u1160\u1680\u17b4\u17b5"
    "\u180b-\u180f\u2000-\u200f\u2028-\u202f\u205f-\u206f\u2800\u3000\u3164"
    "\ufe00-\ufe0f\ufeff\uffa0\ufff9-\ufffb"
    "\ud800-\udfff\ue000-\uf8ff\ufdd0-\ufdef\U000e0000-\U000e01ef\U000f0000-\U0010ffff"
    + "".join(chr(plane * 0x10000 + low) for plane in range(17)
              for low in (0xfffe, 0xffff)) + "]")
_WINDOWS_DEVICES = frozenset(
    ["con", "prn", "aux", "nul"] + ["com%d" % n for n in range(10)]
    + ["lpt%d" % n for n in range(10)])
_WINDOWS_FILE_DEVICES = _WINDOWS_DEVICES | frozenset(["conin$", "conout$"])
_WINDOWS_CHARACTERS = re.compile(r'[<>:"|?*]')
_BAZEL_FILES = frozenset(["build", "build.bazel", "module.bazel", "repo.bazel",
                          "workspace", "workspace.bazel"])
_ALPHABET = "abcdefghijklmnopqrstuvwxyz0123456789"


class Refusal(Exception):
    """A rule of the index that the entry breaks. `code` is the validator's code
    for the same rule, so that a message here and a comment of the bot agree."""

    def __init__(self, code, detail):
        super().__init__("%s: %s" % (code, detail))
        self.code, self.detail = code, detail


def q(value, limit=48):
    """Text from a file or a server, as a quoted JSON string, cut short."""
    text = value if isinstance(value, str) else repr(value)
    return json.dumps(text[:limit]) + ("..." if len(text) > limit else "")


# JSON, read strictly: a parser that keeps the last of two equal keys and one
# that keeps the first would see two different files.

def _pairs(items):
    found = {}
    for key, value in items:
        if key in found:
            raise Refusal("json-duplicate-key", "the key %s is there twice" % q(key))
        found[key] = value
    return found


def _no_float(text):
    raise Refusal("json-number", "the number %s is not a whole number" % q(text))


def _whole(text):
    if len(text.lstrip("-")) > MOST_DIGITS:
        raise Refusal("json-number", "the number %s has more than %d digits"
                      % (q(text), MOST_DIGITS))
    return int(text)


def _no_constant(text):
    raise Refusal("json-constant", "%s is not a number" % q(text))


_DECODER = json.JSONDecoder(object_pairs_hook=_pairs, parse_float=_no_float,
                            parse_int=_whole, parse_constant=_no_constant)


def _deepest(text):
    depth = deepest = 0
    in_string = escaped = False
    for char in text:
        if in_string:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                in_string = False
        elif char == '"':
            in_string = True
        elif char in "[{":
            depth += 1
            deepest = max(deepest, depth)
        elif char in "]}":
            depth -= 1
    return deepest


def loads_strict(text, most_depth=MOST_JSON_DEPTH):
    """The one JSON value that `text` is; duplicate keys, floats, NaN, huge
    numbers, deep nesting and trailing data are refused with the validator's code."""
    if _deepest(text) > most_depth:
        raise Refusal("json-depth", "the JSON nests more than %d levels" % most_depth)
    try:
        value, end = _DECODER.raw_decode(text)
    except RecursionError:
        raise Refusal("json-depth", "the JSON nests too deeply") from None
    except ValueError as error:
        raise Refusal("json-syntax", "this is not JSON: %s at character %d"
                      % (getattr(error, "msg", error), getattr(error, "pos", 0) + 1)) from None
    if end != len(text):
        raise Refusal("json-trailing",
                      "data follows the JSON value, from character %d" % (end + 1))
    return value


def dumps_record(record):
    """A record as the index writes it: compact, keys in order, UTF-8 as it is."""
    return json.dumps(record, separators=(",", ":"), ensure_ascii=False)


def _string(value, field):
    if type(value) is not str:
        raise Refusal("field-type", "`%s` has to be text" % field)
    return value


def _text(value, field):
    text = _string(value, field)
    if not 1 <= len(text) <= MOST_TEXT:
        raise Refusal("text-form", "`%s` has %d characters, and has to have 1 to %d"
                      % (field, len(text), MOST_TEXT))
    if _BAD_TEXT.search(text):
        raise Refusal("text-form",
                      "`%s` has a control, invisible or private character" % field)
    if text != text.strip():
        raise Refusal("text-form", "`%s` starts or ends with a space" % field)
    return text


def _vers(value, field):
    text = _string(value, field)
    if not _VERS.fullmatch(text):
        raise Refusal("vers-form", "`%s` is %s, and has to be three numbers without "
                      "leading zeros, like \"0.1.0\"" % (field, q(text)))
    return text


def url_problem(text):
    """Why this is not a URL that the index takes, or None. Only its form."""
    if len(text) > MOST_URL:
        return "is longer than %d characters" % MOST_URL
    found = _URL.fullmatch(text)
    if not found:
        return ("has to be https:// and a lowercase host, with no port, user name, "
                "query or fragment, and a path of letters, digits, `-._~` and `/`")
    host, path = found.groups()
    labels = host.split(".")
    if (len(labels) < 2 or len(host) > 253 or any(
            not it or len(it) > 63 or it[0] == "-" or it[-1] == "-" for it in labels)):
        return "has a host that is not a domain name with a dot in it"
    if not labels[-1][0].isalpha():
        return "has a host that looks like an IP address"
    if path:
        if len(_ESCAPE.findall(path)) != path.count("%"):
            return "has a `%` that is not followed by two upper case hex digits"
        for digits in _ESCAPE.findall(path):
            byte = int(digits, 16)
            if byte in _UNRESERVED or byte in (0x2f, 0x5c) or byte < 0x20 or byte == 0x7f:
                return ("has the escape %%%s, which stands for a character that is "
                        "written as it is, or for `/`, `\\` or a control" % digits)
        parts = path.split("/")[1:]
        if any(not it for it in parts[:-1]) or any(it in (".", "..") for it in parts):
            return "has a path with an empty, `.` or `..` part"
    return None


def _url(value, field):
    text = _string(value, field)
    problem = url_problem(text)
    if problem:
        raise Refusal("url-form", "`%s` %s: %s" % (field, problem, q(text)))
    return text


def spdx_ok(text):
    """Whether `text` has the form of an SPDX license expression: ids, `+`, `WITH`,
    `AND`, `OR`, brackets, single spaces. Whether an id is on the SPDX list is not
    asked: the list changes."""
    tokens = re.findall(r"\(|\)| |[A-Za-z0-9.:+-]+", text)
    if "".join(tokens) != text:
        return False
    words = [it for it in tokens if it != " "]
    rebuilt = ""
    for index, word in enumerate(words):
        if index and words[index - 1] != "(" and word != ")":
            rebuilt += " "
        rebuilt += word
    if rebuilt != text:
        return False
    position = 0
    depth = 0

    def simple():
        nonlocal position
        if position >= len(words) or words[position] in ("(", ")", "AND", "OR", "WITH"):
            return False
        word = words[position]
        position += 1
        if word.startswith("DocumentRef-"):
            reference, _, rest = word.partition(":")
            return bool(re.fullmatch(r"DocumentRef-[A-Za-z0-9.-]+", reference)
                        and re.fullmatch(r"LicenseRef-[A-Za-z0-9.-]+", rest))
        if word.startswith("LicenseRef-"):
            return bool(re.fullmatch(r"LicenseRef-[A-Za-z0-9.-]+", word))
        return bool(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9.-]*\+?", word))

    def term():
        nonlocal position, depth
        if position < len(words) and words[position] == "(":
            position += 1
            depth += 1
            if depth > 8 or not expression() or position >= len(words) or words[position] != ")":
                return False
            position += 1
            depth -= 1
            return True
        if not simple():
            return False
        if position < len(words) and words[position] == "WITH":
            position += 1
            if (position >= len(words) or words[position] in ("AND", "OR")
                    or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9.-]*", words[position])):
                return False
            position += 1
        return True

    def expression():
        nonlocal position
        if not term():
            return False
        while position < len(words) and words[position] in ("AND", "OR"):
            position += 1
            if not term():
                return False
        return True

    return expression() and position == len(words)


def _license(value):
    text = _string(value, "license")
    if not 1 <= len(text) <= MOST_LICENSE or not spdx_ok(text):
        raise Refusal("license-form", "`license` is %s, and has to be an SPDX "
                      "expression like \"Apache-2.0 OR MIT\"" % q(text))
    return text


def _crate_ok(crate, name):
    """crates.bzl: a crate is named NAME, or NAME_ and more lowercase letters, digits
    and underscores."""
    return crate == name or (crate.startswith(name + "_")
                             and _CRATE_TAIL.fullmatch(crate[len(name) + 1:]) is not None)


def check_version_record(record, name):
    """The fields of a `version` record, by the rules of the validator."""
    _vers(record["vers"], "vers")
    _url(record["url"], "url")
    sha = _string(record["sha256"], "sha256")
    if not _SHA256.fullmatch(sha):
        raise Refusal("sha256-form",
                      "`sha256` has to be 64 lowercase hex digits, not %s" % q(sha))
    size = record["size"]
    if type(size) is not int:
        raise Refusal("field-type", "`size` has to be a whole number")
    if not LEAST_ARCHIVE <= size <= safe_files.MOST_BYTES:
        raise Refusal("size-range", "`size` is %d, and has to be from %d to %d"
                      % (size, LEAST_ARCHIVE, safe_files.MOST_BYTES))
    crates = record["crates"]
    if type(crates) is not list or not crates or any(type(it) is not str for it in crates):
        raise Refusal("crates-form", "`crates` has to be a list of one or more crate names")
    for crate in crates:
        if len(crate) > 64 or not _crate_ok(crate, name):
            raise Refusal("crates-form", "the crate %s has to be named %s, or %s and more "
                          "lowercase letters, digits and underscores"
                          % (q(crate), q(name), q(name + "_")))
    if crates != sorted(set(crates)):
        raise Refusal("crates-form", "`crates` has to be sorted, with no name twice")
    requires = record["requires"]
    if type(requires) is not dict:
        raise Refusal("requires-form", "`requires` has to be an object")
    if len(requires) > MOST_REQUIRES:
        raise Refusal("requires-form", "`requires` names %d packages, and the most is %d"
                      % (len(requires), MOST_REQUIRES))
    for key, version in requires.items():
        if not _INDEX_NAME.fullmatch(key) or len(key) > LONGEST_NAME or key == name:
            raise Refusal("requires-form", "`requires` has the name %s, and has to name "
                          "other packages" % q(key))
        if type(version) is not str or not _VERS.fullmatch(version):
            raise Refusal("requires-form", "`requires` asks for %s of %s, and has to ask "
                          "for a version like \"0.1.0\"" % (q(version), q(key)))
    if list(requires) != sorted(requires):
        raise Refusal("requires-form", "`requires` has to be sorted by name")
    if "rattle" in record:
        commit = _string(record["rattle"], "rattle")
        if not _COMMIT.fullmatch(commit):
            raise Refusal("rattle-form", "`rattle` is %s, and has to be a commit of 40 or "
                          "64 lowercase hex digits" % q(commit))
    if "description" in record:
        _text(record["description"], "description")
    _license(record["license"])
    if "repository" in record:
        _url(record["repository"], "repository")


def read_manifest(text):
    """A manifest (the Rattle.json of an archive) as a dictionary, read strictly."""
    if text.startswith("\ufeff"):
        raise Refusal("bom", "the manifest starts with a byte order mark")
    try:
        value = loads_strict(text.strip(" \t\r\n"), MOST_MANIFEST_DEPTH)
    except Refusal as refusal:
        raise Refusal(refusal.code, "the manifest: " + refusal.detail) from None
    if type(value) is not dict:
        raise Refusal("manifest-form", "the manifest is not a JSON object")
    return value


def build_version(manifest, *, url, sha256, size, license, description=None,
                  repository=None):
    """The record of one version, from what the archive's manifest says and what
    the author gives. It is checked before it is returned, so that this program
    cannot write a line that the validator refuses."""
    if type(manifest) is not dict:
        raise Refusal("manifest-form", "the manifest is not a JSON object")
    for key in manifest:
        if key not in ("name", "version", "crates", "requires", "rattle"):
            raise Refusal("manifest-form", "the manifest has the key %s, which "
                          "crates.bzl does not take" % q(key))
    for key in ("name", "version", "crates"):
        if key not in manifest:
            raise Refusal("manifest-form", "the manifest has no `%s`" % key)
    name = manifest["name"]
    if (type(name) is not str or not _INDEX_NAME.fullmatch(name)
            or not SHORTEST_NAME <= len(name) <= LONGEST_NAME):
        raise Refusal("manifest-name", "the manifest's name %s is not %d to %d lowercase "
                      "letters and digits, starting with a letter"
                      % (q(name), SHORTEST_NAME, LONGEST_NAME))
    crates = manifest["crates"]
    if type(crates) is not dict or not crates:
        raise Refusal("manifest-form",
                      "`crates` of the manifest has to be an object with at least one crate")
    record = {"t": "version", "vers": manifest["version"], "url": url,
              "sha256": sha256, "size": size, "crates": sorted(crates),
              "requires": manifest.get("requires", {})}
    if type(record["requires"]) is dict:
        record["requires"] = {k: record["requires"][k] for k in sorted(record["requires"])}
    if "rattle" in manifest:
        record["rattle"] = manifest["rattle"]
    if description is not None:
        record["description"] = description
    record["license"] = license
    if repository is not None:
        record["repository"] = repository
    check_version_record(record, name)
    return record


def build_yank(vers, reason):
    _vers(vers, "vers")
    _text(reason, "reason")
    return {"t": "yank", "vers": vers, "reason": reason}


def build_unyank(vers):
    _vers(vers, "vers")
    return {"t": "unyank", "vers": vers}


def build_owners(ident, login):
    if type(ident) is not int or not 1 <= ident < 1 << 53:
        raise Refusal("owners-form", "`id` has to be a whole number")
    if not _LOGIN.fullmatch(login):
        raise Refusal("owners-form", "the login %s has 1 to 39 letters, digits, dashes "
                      "and underscores" % q(login))
    return {"t": "owners", "github": [{"id": ident, "login": login}]}


def confusable_key(name):
    """`0` read as `o`, `1` as `l`, `rn` as `m`."""
    return name.replace("0", "o").replace("1", "l").replace("rn", "m")


def _neighbors(name):
    found = set()
    for index in range(len(name) + 1):
        for letter in _ALPHABET:
            found.add(name[:index] + letter + name[index:])
    for index in range(len(name)):
        found.add(name[:index] + name[index + 1:])
        for letter in _ALPHABET:
            found.add(name[:index] + letter + name[index + 1:])
        if index + 1 < len(name):
            found.add(name[:index] + name[index + 1] + name[index] + name[index + 2:])
    found.discard(name)
    return found


def check_new_name(name, others, reserved):
    """V2 for a new name. Returns a warning (a maintainer decides) or None, or
    raises Refusal."""
    if not _INDEX_NAME.fullmatch(name) or not SHORTEST_NAME <= len(name) <= LONGEST_NAME:
        raise Refusal("name-form", "the name %s is not %d to %d lowercase letters and "
                      "digits, starting with a letter"
                      % (q(name), SHORTEST_NAME, LONGEST_NAME))
    if name in reserved or name in _WINDOWS_DEVICES:
        raise Refusal("name-reserved", "the name %s is reserved" % q(name))
    key = confusable_key(name)
    for other in list(reserved) + list(others):
        if confusable_key(other) == key:
            raise Refusal("name-confusable", "the name %s reads like the %s %s"
                          % (q(name), "reserved name" if other in reserved else "name",
                             q(other)))
    close = _neighbors(name) & (set(reserved) | set(others))
    if close:
        return ("the name %s is one edit from %s, so a maintainer decides on the pull "
                "request, and it does not merge by itself" % (q(name), q(sorted(close)[0])))
    return None


_SHA256 = re.compile(r"[0-9a-f]{64}")
