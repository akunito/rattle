# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of uuid. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    # uuid (#1180): the variant bits of a version 4, and the end of one millisecond's counter
    ("src/lib.rs",
     "bytes[8] = (bytes[8] & 0x3F) | 0x80;", "bytes[8] = bytes[8] & 0x3F;",
     ("version4_from_known_random_bytes", "version4_from_the_os_random_source")),
    ("src/lib.rs",
     "if next_rand >= (1u128 << 74) {", "if next_rand >= (1u128 << 75) {",
     "the_generator_reports_exhaustion_and_keeps_its_state"),
]
