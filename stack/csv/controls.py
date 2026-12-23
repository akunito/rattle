# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of csv. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    # csv (#1184): the formula guard and the field limit
    ("src/writer.rs",
     "Some('=' | '+' | '-' | '@' | '\\t' | '\\r')", "Some('=' | '+' | '-' | '\\t' | '\\r')",
     "the_formula_guard_prefixes_dangerous_fields"),
    ("src/reader.rs",
     "if self.field.len() >= self.limits.max_field_bytes {", "if self.field.len() > self.limits.max_field_bytes {",
     ("a_field_over_its_limit_is_refused_before_it_is_held", "a_field_is_never_held_past_its_limit")),
]
