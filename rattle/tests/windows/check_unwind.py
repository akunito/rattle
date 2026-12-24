#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""check_unwind.py EXE: fails if the exception directory of a program that the linker wrote for Windows is not what the
program's code does to the stack.

Windows walks past a function by the function's entry in that table: how far its prologue moves `rsp`, and where it keeps
the caller's registers. This reads the table by Microsoft's description of the format ("x64 exception handling"), and
then the instruction that each code of an entry speaks of, which has to do just that. An entry with no prologue starts
where `rsp` was moved already, so the instruction right before it has to have moved it. Code with no entry is a leaf to
Windows, so none of it may lower `rsp`, but for the instruction right before such an entry.

At the end it plants three bugs in the table that it has read (an entry that is gone, a wrong size, two entries in the
wrong order) and fails if it doesn't see each. A program with code of `-O3` has functions with no entry, which this
refuses."""
import re, struct, sys

EXECUTABLE = 0x20000000
PUSH, ALLOC_LARGE, ALLOC_SMALL, SET_BASE, SAVE, SAVE_FAR, VECTOR, VECTOR_FAR = 0, 1, 2, 3, 4, 5, 8, 9
RSP, RBP = 4, 5
# `sub rsp, by`, and `lea rsp, [rsp - by]`, which leaves the flags alone.
LOWERS = re.compile(rb"\x48\x83\xec(.)|\x48\x81\xec(....)|\x48\x8d\x64\x24(.)|\x48\x8d\xa4\x24(....)", re.S)


class Wrong(Exception):
    pass


def need(holds, why):
    if not holds:
        raise Wrong(why)


def number(data):
    return int.from_bytes(data, "little", signed=True)


class Image:
    def __init__(self, data):
        self.data = data
        pe = struct.unpack_from("<I", data, 0x3C)[0]
        count, optional = struct.unpack_from("<H12xH", data, pe + 6)
        self.sections = []
        for index in range(count):
            header = pe + 24 + optional + 40 * index
            size, address, stored, offset = struct.unpack_from("<IIII", data, header + 8)
            flags = struct.unpack_from("<I", data, header + 36)[0]
            self.sections.append((address, min(size, stored), offset, flags))
        # The fourth data directory is the exception directory.
        self.table = struct.unpack_from("<II", data, pe + 24 + 112 + 8 * 3)

    def at(self, address, size):
        for start, length, offset, _ in self.sections:
            if start <= address and address + size <= start + length:
                return offset + address - start
        raise Wrong(f"{address:#x} is in no section")

    def read(self, address, size):
        offset = self.at(address, size)
        return self.data[offset:offset + size]

    def entries(self):
        address, size = self.table
        need(address and size and size % 12 == 0 and address % 4 == 0, "there is no exception directory")
        return [tuple(entry) for entry in struct.iter_unpack("<III", self.read(address, size))]


def told(image, info):
    """What an `UNWIND_INFO` says: the prologue's size, its steps as (end, operation, register, number), and whether it has a base."""
    version, prologue, count, base = image.read(info, 4)
    need(info % 4 == 0, f"the information at {info:#x} is not on a word")
    need(version == 1, f"the information at {info:#x} has the first byte {version}: another version, or a handler")
    need(base in (0, RBP), f"the information at {info:#x} has the frame register {base:#x}")
    codes = struct.unpack(f"<{count}H", image.read(info + 4, 2 * count))
    steps, at = [], 0
    while at < count:
        end, operation, register = codes[at] & 0xFF, codes[at] >> 8 & 15, codes[at] >> 12
        extra = {PUSH: 0, SET_BASE: 0, ALLOC_SMALL: 0, SAVE: 1, VECTOR: 1, SAVE_FAR: 2, VECTOR_FAR: 2,
                 ALLOC_LARGE: 1 + (register == 1)}.get(operation)  # fmt: skip
        need(extra is not None and at + extra < count, f"the information at {info:#x} has a code that is none")
        after = codes[at + 1:at + 1 + extra]
        value = sum(part << 16 * index for index, part in enumerate(after))
        if operation == ALLOC_SMALL:
            value = 8 * register + 8
        elif operation == ALLOC_LARGE and extra == 1 or operation == SAVE:
            value *= 8
        elif operation == VECTOR:
            value *= 16
        steps.append((end, operation, register, value))
        at += 1 + extra
    steps.reverse()
    need([step[0] for step in steps] == sorted(step[0] for step in steps), f"the codes at {info:#x} are out of order")
    need(all(step[0] <= prologue for step in steps), f"a code at {info:#x} is beyond the prologue")
    need(sum(step[1] == SET_BASE for step in steps) == (base == RBP), f"the information at {info:#x} has half a base")
    return prologue, steps


def moved(code):
    """How far the last instruction of `code` lowers `rsp`."""
    if code[-7:-4] in (b"\x48\x81\xec", b"\x48\x81\xc4"):
        return number(code[-4:]) * (1 if code[-5] == 0xEC else -1)
    if code[-4:-1] in (b"\x48\x83\xec", b"\x48\x83\xc4"):
        return number(code[-1:]) * (1 if code[-2] == 0xEC else -1)
    if code[-5:-1] == b"\x48\x8d\x64\x24":
        return -number(code[-1:])
    if code[-8:-4] == b"\x48\x8d\xa4\x24":
        return -number(code[-4:])
    # `and rsp, -16` of the program's entry, where Windows calls it with `rsp` 8 off.
    return 8 if code[-4:] == b"\x48\x83\xe4\xf0" else None


def stored(code, prefix, register):
    """The distance from `rsp` at which the last instruction of `code` stores the register, if it is `prefix` and an operand."""
    for size, mode in ((4, 0x80), (1, 0x40), (0, 0)):
        whole = prefix + bytes([mode | (register & 7) << 3 | RSP, 0x24])
        end = len(code) - size
        if code[:end].endswith(whole):
            return number(code[end:])
    return None


def does(code, operation, register, value):
    """Whether the last instruction of `code` does the step."""
    high = register >= 8
    if operation == PUSH:
        return code.endswith((b"\x41" if high else b"") + bytes([0x50 + (register & 7)]))
    if operation in (ALLOC_SMALL, ALLOC_LARGE):
        return moved(code) == value
    if operation == SET_BASE:
        return code.endswith(b"\x48\x89\xe5") or stored(code, b"\x48\x8d", RBP) == 0
    if operation in (SAVE, SAVE_FAR):
        return stored(code, bytes([0x4C if high else 0x48, 0x89]), register) == value
    return stored(code, bytes([0xC5, 0x78 if high else 0xF8, 0x11]), register) == value


def check(image, entries):
    """The number of the entries, if they are right."""
    need(entries == sorted(entries), "the entries are out of order")
    room = {}  # how far below the return address `rsp` is where an entry with no prologue ends
    last = 0
    uncovered = []
    for start, end, info in entries:
        need(last <= start < end, f"the entry at {start:#x} is empty, or in the one before it")
        if last < start:
            uncovered.append((last, start))
        prologue, steps = told(image, info)
        need(steps, f"the entry at {start:#x} says nothing")
        code = image.read(start, end - start)
        need(prologue < len(code), f"the prologue at {start:#x} is longer than the code")
        if prologue:
            for step in steps:
                need(does(code[:step[0]], *step[1:]), f"the code at {start:#x} does not do {step}")
        else:
            total = sum(step[3] for step in steps)
            need(all(step[1] in (ALLOC_SMALL, ALLOC_LARGE) for step in steps), f"the entry at {start:#x} has no prologue")
            by = moved(image.read(start - 8, 8))
            need(by is not None and room.get(start, 0) + by == total, f"rsp is not {total} lower at {start:#x}")
            room[end] = total
        last = end
    uncovered.append((last, 1 << 32))

    starts = {entry[0] for entry in entries}
    for address, size, offset, flags in image.sections:
        if not flags & EXECUTABLE:
            continue
        for low, high in uncovered:
            low, high = max(low, address), min(high, address + size)
            if low >= high:
                continue
            for use in LOWERS.finditer(image.data[offset + low - address:offset + high - address]):
                by = number(use[1] or use[2]) if use[1] or use[2] else -number(use[3] or use[4])
                need(by <= 0 or by % 8 or low + use.end() in starts, f"{low + use.start():#x} lowers rsp by {by} and has no entry")
    return len(entries)


def is_seen(image, entries):
    try:
        check(image, entries)
    except Wrong:
        return True
    return False


path = sys.argv[1]
image = Image(open(path, "rb").read())
try:
    entries = image.entries()
    count = check(image, entries)
except Wrong as wrong:
    sys.exit(f"FAIL {path}: {wrong}")

# One entry that lowers `rsp` with an instruction, and one that another size follows.
lowers = next(at for at, (start, end, info) in enumerate(entries)
              if any(step[1] in (ALLOC_SMALL, ALLOC_LARGE) and step[0] for step in told(image, info)[1]))  # fmt: skip
start, end, info = entries[lowers]
other = next((entry[2] for entry in entries if told(image, entry[2]) != told(image, info)), None)
planted = {"an entry that is gone": entries[:lowers] + entries[lowers + 1:],
           "a frame of another size": entries[:lowers] + [(start, end, other)] + entries[lowers + 1:],
           "entries in the wrong order": entries[1:] + entries[:1]}  # fmt: skip
need(other is not None, "all functions have one frame")
for bug, changed in planted.items():
    if not is_seen(image, changed):
        sys.exit(f"FAIL {path}: this check does not see {bug}")
print(f"OK   {path}: the {count} entries of its exception directory say what the code does, and three planted bugs are seen")
