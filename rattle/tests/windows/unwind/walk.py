#!/usr/bin/env python3
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""walk.py EXE (on Windows): walks the stacks of a program that Rattle built, src/walk.rt, with Windows' own walker.

The program has two threads that wait below 20 calls. `StackWalk64` of dbghelp.dll goes from the `rsp` and `rip` of
each to its first function by the program's exception directory and nothing else, so a wrong entry loses the way. Each
walk has to go through at least 20 functions of the program and end in ntdll's `RtlUserThreadStart`, where Windows
starts every thread. The program need not import the functions that walk a stack, which no Rattle program may.

Then it does the same to a copy of the program whose headers name no exception directory. There no walk may arrive, or
else this would not notice a table that is wrong."""
import ctypes, os, struct, subprocess, sys, tempfile
from ctypes import wintypes

DEPTH = 20
AMD64 = 0x8664
CONTEXT_FULL = 0x10000B
RSP_AT, RBP_AT, RIP_AT = 0x98, 0xA0, 0xF8
THREAD_ACCESS = 0x0002 | 0x0008 | 0x0040  # suspend, read its context, ask about it
SNAPSHOT_OF_THREADS = 4

kernel = ctypes.WinDLL("kernel32", use_last_error=True)
helper = ctypes.WinDLL("dbghelp", use_last_error=True)
handle, address = wintypes.HANDLE, ctypes.c_uint64
kernel.OpenThread.restype = kernel.CreateToolhelp32Snapshot.restype = handle
kernel.OpenThread.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
kernel.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
kernel.Thread32First.argtypes = kernel.Thread32Next.argtypes = [handle, ctypes.c_void_p]
kernel.SuspendThread.argtypes = kernel.ResumeThread.argtypes = kernel.CloseHandle.argtypes = [handle]
kernel.GetThreadContext.argtypes = [handle, ctypes.c_void_p]
kernel.GetModuleHandleW.restype = ctypes.c_void_p
kernel.GetProcAddress.restype = ctypes.c_void_p
kernel.GetProcAddress.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
helper.SymInitializeW.argtypes = [handle, wintypes.LPCWSTR, wintypes.BOOL]
helper.SymCleanup.argtypes = [handle]
helper.SymGetModuleBase64.restype = address
helper.SymGetModuleBase64.argtypes = [handle, address]
helper.StackWalk64.argtypes = [wintypes.DWORD, handle, handle] + [ctypes.c_void_p] * 6


def threads(process):
    snapshot = kernel.CreateToolhelp32Snapshot(SNAPSHOT_OF_THREADS, 0)
    entry = ctypes.create_string_buffer(28)
    struct.pack_into("<I", entry, 0, 28)
    found, more = [], kernel.Thread32First(snapshot, entry)
    while more:
        _, _, thread, owner = struct.unpack_from("<4I", entry)
        if owner == process.pid:
            found.append(thread)
        more = kernel.Thread32Next(snapshot, entry)
    kernel.CloseHandle(snapshot)
    return found


def walk(process, thread):
    """The addresses that the thread returns to, from where it is to the last that the walker finds."""
    opened = kernel.OpenThread(THREAD_ACCESS, False, thread)
    if not opened:
        return []  # it has ended: Windows has threads of its own in the process
    kernel.SuspendThread(opened)
    room = ctypes.create_string_buffer(1232 + 16)
    context = ctypes.addressof(room) + 15 & ~15
    ctypes.c_uint32.from_address(context + 0x30).value = CONTEXT_FULL
    places = []
    if kernel.GetThreadContext(opened, context):
        # A STACKFRAME64 starts with four addresses of 16 bytes: of the code, the return, the frame and the stack.
        frame = ctypes.create_string_buffer(512)
        for at, register in ((0, RIP_AT), (32, RBP_AT), (48, RSP_AT)):
            struct.pack_into("<QHxxI", frame, at, address.from_address(context + register).value, 0, 3)
        while len(places) < 1000 and helper.StackWalk64(AMD64, int(process._handle), opened, frame, context, None,
                                                        helper.SymFunctionTableAccess64, helper.SymGetModuleBase64, None):  # fmt: skip
            place = struct.unpack_from("<Q", frame)[0]
            if not place:
                break
            places.append(place)
    kernel.ResumeThread(opened)
    kernel.CloseHandle(opened)
    return places


def arrivals(exe):
    """For each thread that is in the program's code: how many of its functions the walk passes, and whether it arrives."""
    process = subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        for _ in range(2):
            if process.stdout.readline().strip() != b"waiting":
                sys.exit(f"FAIL {exe}: the program does not wait")
        own = int(process._handle)
        if not helper.SymInitializeW(own, None, True):
            sys.exit(f"FAIL: SymInitializeW gave {ctypes.get_last_error()}")
        # Each process has ntdll at the same address.
        start = kernel.GetProcAddress(kernel.GetModuleHandleW("ntdll"), b"RtlUserThreadStart")
        found = []
        for thread in threads(process):
            places = walk(process, thread)
            bases = [helper.SymGetModuleBase64(own, place) for place in places]
            program = [base for base in bases if base and name_of(own, base) == os.path.basename(exe).lower()]
            if program:
                found.append((len(program), start <= places[-1] < start + 0x100))
        helper.SymCleanup(own)
        return found
    finally:
        process.stdin.close()
        process.wait(60)


def name_of(process, base):
    path = ctypes.create_unicode_buffer(1024)
    module = ctypes.WinDLL("psapi").GetModuleFileNameExW
    module.argtypes = [handle, ctypes.c_void_p, wintypes.LPWSTR, wintypes.DWORD]
    module(process, base, path, 1024)
    return os.path.basename(path.value).lower()


exe = os.path.abspath(sys.argv[1])
found = arrivals(exe)
if len(found) != 2 or not all(count >= DEPTH and arrived for count, arrived in found):
    sys.exit(f"FAIL {exe}: the walks of its threads (functions passed, start reached): {found}")
with tempfile.TemporaryDirectory() as folder:
    data = bytearray(open(exe, "rb").read())
    directory = struct.unpack_from("<I", data, 0x3C)[0] + 24 + 112 + 8 * 3
    data[directory:directory + 8] = bytes(8)
    copy = os.path.join(folder, "without.exe")
    with open(copy, "wb") as file:
        file.write(data)
    without = arrivals(copy)
if any(count >= DEPTH and arrived for count, arrived in without):
    sys.exit(f"FAIL {exe}: a walk arrives without the exception directory too: {without}")
print(f"OK   {exe}: both walks pass {', '.join(str(count) for count, _ in found)} functions and arrive; without the table none does")
