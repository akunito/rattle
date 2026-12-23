# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of metrics. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    ("src/expose.rs",
     r""".replace('"', "\\\"")""", "",
     "help_texts_and_label_values_are_escaped_as_the_format_says"),
    ("src/registry.rs",
     "Some(v.saturating_add(n))", "Some(v.wrapping_add(n))",
     "a_counter_at_the_top_stays_there_and_never_wraps"),
    ("src/registry.rs",
     "partition_point(|b| *b < x)", "partition_point(|b| *b <= x)",
     "a_histogram_counts_up_to_and_including_its_bound_and_its_buckets_add_up"),
    ("src/registry.rs",
     "if series.len() >= self.max_series {", "if series.len() > self.max_series {",
     "series_and_label_values_are_capped_and_the_refusals_are_counted"),
    ("src/health.rs",
     "if self.shutdown.has_begun() {", "if false {",
     "once_shutdown_begins_ready_is_503_without_running_checks_and_alive_stays_200"),
    ("src/health.rs",
     ".filter(|r| lock(&r.outcome).is_none())", ".filter(|_| false)",
     "a_check_that_hangs_fails_alone_within_its_time_and_is_started_once"),
    ("src/instrument.rs",
     "me.record(&call.request.method, &pattern,", "me.record(&call.request.method, if pattern.is_empty() { \"\" } else { &call.request.path },",
     "requests_are_counted_and_timed_by_method_route_pattern_and_status"),
    ("src/registry.rs",
     "if let Some(count) = self.0.counts.get(i) {\n            saturating_add(count, 1);\n            add_float(&self.0.sum, x);\n        }", "saturating_add(&self.0.counts[i], 1);\n        add_float(&self.0.sum, x);",
     "no_part_of_the_metrics_code_can_panic_by_construction"),
    ("src/registry.rs",
     "bounds.windows(2).any(|pair| matches!(pair, [low, high] if low >= high))", "bounds.windows(2).any(|w| w[0] >= w[1])",
     "no_part_of_the_metrics_code_can_panic_by_construction"),
    ("src/health.rs",
     '.unwrap_or_else(|_| Response::text(500, "internal server error"))', '.expect("constant header")',
     "no_part_of_the_metrics_code_can_panic_by_construction"),
]
