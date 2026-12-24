# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Reading an archive that somebody else made, by the rules of the index.

Owns: the names in it, its size limits, and its manifest.
Never: writing to the disk (unpacking), or making an archive (pack).
"""

import io
import struct
import zipfile
import zlib

from . import index_records, safe_files


def check_archive_names(infos, name, vers):
    """V5, the part that is about names: what an unpacking on any system has to
    read the same. `infos` is `ZipFile.infolist()`."""
    prefix = "%s-%s" % (name, vers)
    if not 1 <= len(infos) <= index_records.MOST_ENTRIES:
        raise index_records.Refusal("zip-entries", "the archive has %d entries, and a package archive "
                                    "has 1 to %d" % (len(infos), index_records.MOST_ENTRIES))
    if sum(i.file_size for i in infos) > index_records.MOST_UNPACKED:
        raise index_records.Refusal("zip-bomb", "the archive has more than %d bytes when read"
                                    % index_records.MOST_UNPACKED)
    seen = {}
    for info in infos:
        text = info.filename
        raw = text.encode("utf-8")
        if not raw or len(raw) > index_records.MOST_NAME_BYTES:
            raise index_records.Refusal("zip-name-form", "the entry %s has %d bytes, and a name has 1 to %d"
                                        % (index_records.q(text), len(raw), index_records.MOST_NAME_BYTES))
        if any(not 0x20 <= b <= 0x7e for b in raw):
            raise index_records.Refusal("zip-name-form", "the entry %s has a byte that is not printable "
                                        "ASCII (readers differ on any other byte)" % index_records.q(text))
        if "\\" in text:
            raise index_records.Refusal("zip-name-backslash", "the entry %s has a backslash" % index_records.q(text))
        if text.startswith("/"):
            raise index_records.Refusal("zip-name-absolute", "the entry %s starts with a slash" % index_records.q(text))
        is_dir = text.endswith("/")
        parts = (text[:-1] if is_dir else text).split("/")
        for part in parts:
            if part in ("", ".", "..") or part[-1] in ". ":
                raise index_records.Refusal("zip-name-dots", "the entry %s has a part %s, and a part is "
                                            "not empty, `.` or `..`, and does not end in a dot or a space"
                                            % (index_records.q(text), index_records.q(part)))
        if parts[0] != prefix or (len(parts) == 1 and not is_dir):
            raise index_records.Refusal("zip-name-prefix", "the entry %s does not start with %s"
                                        % (index_records.q(text), index_records.q(prefix + "/")))
        for part in parts:
            if len(part) > index_records.MOST_PART_BYTES:
                raise index_records.Refusal("zip-name-form", "the entry %s has a part of %d bytes, and a "
                                            "part has at most %d" % (index_records.q(text), len(part), index_records.MOST_PART_BYTES))
            if (index_records._WINDOWS_CHARACTERS.search(part) or part[0] == " "
                    or part.split(".")[0].rstrip(" ").lower() in index_records._WINDOWS_FILE_DEVICES):
                raise index_records.Refusal("zip-name-windows", "the entry %s has the part %s, which "
                                            "Windows cannot have in a name" % (index_records.q(text), index_records.q(part)))
            if part.lower() in index_records._BAZEL_FILES or part.lower().endswith(".bzl"):
                raise index_records.Refusal("zip-name-bazel", "the entry %s has the part %s, a name that "
                                            "Bazel reads as a build file" % (index_records.q(text), index_records.q(part)))
        if len(parts) - 1 - (0 if is_dir else 1) > index_records.MOST_FOLDERS_DEEP:
            raise index_records.Refusal("zip-name-depth", "the entry %s is more than %d folders deep"
                                        % (index_records.q(text), index_records.MOST_FOLDERS_DEEP))
        if (info.external_attr >> 16) & 0o170000 == 0o120000:
            raise index_records.Refusal("zip-symlink", "the entry %s is a symbolic link" % index_records.q(text))
        key = "/".join(parts).casefold()
        if key in seen:
            raise index_records.Refusal("zip-name-duplicate", "the entries %s and %s have one name if "
                                        "case is ignored" % (index_records.q(text), index_records.q(seen[key])))
        seen[key] = text
    for key, text in seen.items():
        if not text.endswith("/") and any(other.startswith(key + "/") for other in seen):
            raise index_records.Refusal("zip-name-conflict", "the entry %s is a file, and also the folder "
                                        "of another entry" % index_records.q(text))


def central_names(data):
    """The entry names as they are written in the zip's central directory, in
    order, or None if it cannot be read that way. Python's reader turns a
    backslash into a slash on Windows, and V5 refuses a backslash, so the names
    are read from the bytes."""
    end = data.rfind(b"PK\x05\x06", max(0, len(data) - 65557))
    if end < 0 or len(data) < end + 22:
        return None
    count, _, offset = struct.unpack("<HII", data[end + 10:end + 20])
    names = []
    for _ in range(count):
        if data[offset:offset + 4] != b"PK\x01\x02" or len(data) < offset + 46:
            return None
        size, extra, comment = struct.unpack("<HHH", data[offset + 28:offset + 34])
        names.append(data[offset + 46:offset + 46 + size].decode("latin-1"))
        offset += 46 + size + extra + comment
    return names


# What Python's zip reader raises for an archive that is damaged, or packed in a way it does not know.
_ZIP_ERRORS = (zipfile.BadZipFile, zlib.error, struct.error, EOFError, ValueError, RuntimeError)


def _has_unicode_path(extra):
    """Whether an entry's extra field has a Unicode path (0x7075), a second name that some readers
    take in place of the first (Python does, from 3.13 on). The index refuses it as well."""
    at = 0
    while at + 4 <= len(extra):
        ident, length = struct.unpack_from("<HH", extra, at)
        if ident == 0x7075:
            return True
        at += 4 + length
    return False


def entry_bytes(z, info):
    """The bytes of one entry, read up to the size that the directory gives and one more: a deflate
    stream can hold a thousand times what its entry says, and `ZipFile.read` would make all of it."""
    with z.open(info) as f:
        data = f.read(info.file_size + 1)
    if len(data) != info.file_size:
        raise zipfile.BadZipFile("the entry %s has another size than the archive says" % index_records.q(info.filename))
    return data


def read_archive_manifest(data):
    """The manifest of an archive's bytes (see `read_archive`)."""
    return read_archive(data)[0]


def read_archive(data):
    """(manifest, files) of an archive's bytes: the manifest is `NAME-VERSION/Rattle.json` of its one top
    folder, and `files` has every file by its path below that folder, as (path, entry). These are the
    names that were checked. Whoever writes or compares files takes them from here, and never from
    `infolist()`, which can give an entry another name than the one that was checked."""
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            infos = z.infolist()
            names = central_names(data)
            if names is None or len(names) != len(infos):
                raise index_records.Refusal("zip-structure", "the names in the archive's directory cannot be read "
                                            "in one way only")
            read_as = [info.filename for info in infos]
            for info, name in zip(infos, names):
                info.filename = name
            inner = [i for i in infos if i.filename.count("/") == 1
                     and i.filename.endswith("/" + safe_files.MANIFEST)]
            if len(inner) != 1:
                raise index_records.Refusal("manifest-missing", "the archive has to have one %s at the "
                                            "root of its one top folder, NAME-VERSION/" % safe_files.MANIFEST)
            info = inner[0]
            top = info.filename.split("/")[0]
            if info.file_size > index_records.MOST_MANIFEST:
                raise index_records.Refusal("manifest-form", "the manifest has more than %d bytes"
                                            % index_records.MOST_MANIFEST)
            for it in infos:
                if it.flag_bits & 0x41 or it.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
                    raise index_records.Refusal("zip-feature", "the entry %s is encrypted, or packed in another way than "
                                                "stored or deflate" % index_records.q(it.filename))
            raw = entry_bytes(z, info)
    except _ZIP_ERRORS:
        raise index_records.Refusal("zip-bad", "the file is not a zip archive that can be read") from None
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        raise index_records.Refusal("utf8", "the manifest is not UTF-8") from None
    manifest = index_records.read_manifest(text)
    name, vers = manifest.get("name"), manifest.get("version")
    if "%s-%s" % (name, vers) != top:
        raise index_records.Refusal("manifest-identity", "the folder is %s, and the manifest is for %s "
                                    "%s" % (index_records.q(top), index_records.q(name), index_records.q(vers)))
    check_archive_names(infos, name, vers)
    for info, other in zip(infos, read_as):
        if _has_unicode_path(info.extra) or other.replace("\\", "/") != info.filename:
            raise index_records.Refusal("zip-feature", "the entry %s has a second name, %s: readers differ on which "
                                        "one they take" % (index_records.q(info.filename), index_records.q(other)))
    return manifest, [(info.filename[len(top) + 1:], info) for info in infos
                      if not info.filename.endswith("/")]
