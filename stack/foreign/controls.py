# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of foreign. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    ("src/webview.rs",
     'return Err(Error::NotMainThread);', 'return Err(Error::NoFramework);',
     ('webview::a_window_off_the_main_thread_is_refused_and_its_answers_are_dropped', 'webview::a_picture_with_no_pixels_or_too_many_is_refused')),
    ("src/webview.rs",
     'size.0.ceil() as usize', 'size.0 as usize',
     'webview::a_picture_with_no_pixels_or_too_many_is_refused'),
    ("src/webview.rs",
     'at.max(-FAR).min(FAR)', 'at.max(-FAR)',
     'webview::a_window_has_a_finite_size_and_place'),
    ("src/webview.rs",
     'Point { x: near(x), y: near(y) }', 'Point { x: near(x), y }',
     'webview::a_window_has_a_finite_size_and_place'),
    ("src/platform.rs",
     "    if !declared(media.key()) {\n        return false;", "    if !declared(media.key()) {\n        return true;",
     "platform::without_a_reason_in_info_plist_nothing_is_asked"),
]
