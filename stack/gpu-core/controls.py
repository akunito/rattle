# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of gpu-core. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    ("src/launch.rs",
     "|| threads > MAX_BLOCK_THREADS {", "{",
     "a_launch_over_items_rounds_up_to_whole_blocks"),
    ("src/launch.rs",
     "> 1 << 32 {", "> 1 << 40 {",
     "a_launch_over_items_rounds_up_to_whole_blocks"),
    ("src/launch.rs",
     "&& block.z <= 64 =>", "&& block.z <= 65 =>",
     "a_launch_is_checked"),
    ("src/signature.rs",
     "if declared.len() != arguments.len() {", "if false {",
     "arguments_have_to_match_the_parameters"),
    ("src/signature.rs",
     "if argument.param() != *param {", "if argument.param() != *param && at == 0 {",
     "arguments_have_to_match_the_parameters"),
    ("src/signature.rs",
     'rest.strip_prefix("//") {', 'rest.strip_prefix("//!") {',
     "a_kernels_parameters_are_those_of_its_entry"),
]
