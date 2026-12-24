# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""Reading the functions that an object file of the compiler exports to C.

Owns: which symbols of an ELF file count as exported, and the refusal of a file or a name that is unusable.
Never: running the compiler or linking (building).
"""

import re
import struct

from . import index_records, safe_files


def exported_names(data):
    """The functions that an object of the compiler's `imports` step defines for C, sorted: the global
    symbols of an ELF file for x86-64 that have a section. Dies on what is no such file."""
    try:
        if data[:6] != b"\x7fELF\x02\x01":
            raise ValueError("it is not an ELF file of 64 bits")
        table = struct.unpack_from("<Q", data, 40)[0]
        size, count = struct.unpack_from("<HH", data, 58)
        sections = [struct.unpack_from("<IIQQQQIIQQ", data, table + i * size) for i in range(count)]
        names = set()
        for _, kind, _, _, start, length, link, _, _, _ in sections:
            if kind != 2:  # SHT_SYMTAB
                continue
            strings = data[sections[link][4]:][:sections[link][5]]
            for at in range(start, start + length, 24):
                name, info, _, section = struct.unpack_from("<IBBH", data, at)
                if info >> 4 == 1 and section != 0:  # STB_GLOBAL, and not SHN_UNDEF
                    names.add(strings[name:strings.index(b"\0", name)].decode("utf-8"))
    except (struct.error, IndexError, ValueError) as e:
        safe_files.die("the compiler's `imports` step wrote an object that cannot be read: %s" % e)
    names.discard("main")  # what a program has in place of exports, also one that lacks a `main`
    for name in names:
        if re.search(r'["\\\s]', name):
            safe_files.die("a function is exported as %s: a name for C has no quote, backslash or space" % index_records.q(name))
    return sorted(names)
