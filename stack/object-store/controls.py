# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of object-store. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    ("src/sigv4.rs",
     "    result.push(Param { key: \"X-Amz-Signature\"",
     "    result.extend(all_params.iter().filter(|p| p.key == \"X-Amz-Meta\").cloned());\n    result.push(Param { key: \"X-Amz-Signature\"",
     "presign_signs_the_callers_parameters_and_does_not_return_them"),
    ("src/sigv4.rs",
     "    all_params.extend(result.iter().cloned());", "    all_params.clear();\n    all_params.extend(result.iter().cloned());",
     "presign_signs_the_callers_parameters_and_does_not_return_them"),
]
