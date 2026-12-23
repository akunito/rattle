# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of datetime. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    ("src/lib.rs",
     "fraction.trim_end_matches('0')", "fraction.as_str()",
     "rfc3339_text_is_written_and_read_strictly"),
    ("src/lib.rs",
     "if h > 23 || m > 59 {", "if h > 23 || m > 60 {",
     "rfc3339_text_is_written_and_read_strictly"),
    ("src/lib.rs",
     "b'+' => 1,\n                    b'-' => -1,", "b'+' => 1,\n                    b'-' => 1,",
     "rfc3339_text_is_written_and_read_strictly"),
    ("src/zone.rs",
     "self.changes.partition_point(|&(at, _)| at <= t)", "self.changes.partition_point(|&(at, _)| at < t)",
     "a_zone_file_and_its_rule_give_the_offset_at_each_instant"),
    ("src/zone.rs",
     "let ends = instant(end, i64::from(daylight.offset.0));", "let ends = instant(end, standard);",
     "a_zone_file_and_its_rule_give_the_offset_at_each_instant"),
    ("src/zone.rs",
     "let in_daylight = if starts < ends { starts <= t && t < ends } else { !(ends <= t && t < starts) };", "let in_daylight = starts <= t && t < ends;",
     "a_zone_file_and_its_rule_give_the_offset_at_each_instant"),
    ("src/zone.rs",
     "let standard_offset = -text.time()?;", "let standard_offset = text.time()?;",
     "a_zone_file_and_its_rule_give_the_offset_at_each_instant"),
    ("src/zone.rs",
     "if usize::from(index) >= types {", "if usize::from(index) > types {",
     "a_zone_file_that_is_wrong_anywhere_is_refused"),
    ("src/zone.rs",
     "if times.windows(2).any(|pair| pair[0] >= pair[1]) {", "if times.windows(2).any(|pair| pair[0] > pair[1]) {",
     "a_zone_file_that_is_wrong_anywhere_is_refused"),
]
