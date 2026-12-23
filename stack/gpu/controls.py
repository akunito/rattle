# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of gpu. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
# Only what is checked without a GPU: the tests that launch kernels pass where there is none.
CONTROLS = [
    ("src/memory.rs",
     "length.checked_mul(std::mem::size_of::<T>()).ok_or(Error::TooLarge)",
     "Ok(length.wrapping_mul(std::mem::size_of::<T>()))",
     "a_size_past_every_memory_and_a_driver_error_are_told"),
    ("src/lib.rs",
     "if code == 0 { Ok(()) }",
     "if code >= 0 { Ok(()) }",
     "a_size_past_every_memory_and_a_driver_error_are_told"),
]
