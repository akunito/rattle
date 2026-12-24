# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""cargo rattle, in modules by responsibility. `cli.main` is the command; `../cargo-rattle` starts it.

A module is used by its name (`lockfile.check_locked(...)`), never `from .lockfile import check_locked`,
so that it is plain where a function lives, and a test replaces it in one place. No two modules need
each other: tests/test_modules.py checks it.
"""
