# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""What is printed: text a program or a file supplied, made safe for a terminal, and how a run ended.

Owns: `say`, `exit_text` and the output's encoding.
Never: what a command decides.
"""

import sys

from . import system_programs

FAILED = 101  # the exit status of `cargo test` for a failed test, and for most other failures
# A panic aborts a Rattle program with an illegal instruction: the shell says 132 (stack/rattle.sh),
# and Python says -4, the signal. On an arm64 Mac the instruction is a breakpoint: 133 and -5.
_PANICKED = (132, -4) + ((133, -5) if sys.platform == "darwin" else ())


def _output_of(done):
    return (done.stdout or "") + (done.stderr or "")


def _printable(text, encoding):
    """TEXT with what `encoding` cannot show replaced by `?`, so that a terminal that is not
    UTF-8 does not stop the command."""
    return text.encode(encoding or "utf-8", "replace").decode(encoding or "utf-8")


def say(verb, text, quiet=False):
    """A status line, as Cargo prints them: the verb right-aligned, on stderr."""
    if not quiet:
        print("%12s %s" % (verb, text), file=sys.stderr)


def _safe_streams():
    """Text that the console's code page cannot show (a path in Chinese) must not stop a build."""
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            try:
                stream.reconfigure(errors="backslashreplace")
            except (OSError, ValueError):
                pass


def exit_text(code):
    """How Cargo words the end of a program: (exit status: 3), (signal: 11, SIGSEGV), 0xc0000005."""
    if code < 0:
        try:
            import signal
            return "signal: %d, %s" % (-code, signal.Signals(-code).name)
        except (ValueError, ImportError):
            return "signal: %d" % -code
    if code > 255 and system_programs.IS_WINDOWS:
        return "exit code: 0x%08x" % (code & 0xFFFFFFFF)
    return "exit status: %d" % code
