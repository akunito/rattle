# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of ui-live. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    ("src/session.rs",
     'sessions.get_mut(id).filter(|s| s.owner == owner) else { return Step::Gone };', 'sessions.get_mut(id).filter(|s| s.owner == owner || s.left.is_none()) else { return Step::Gone };',
     'a_second_connection_takes_the_session_over'),
    ("src/session.rs",
     'if u32::from_le_bytes(*seen) != session.seq {', 'if u32::from_le_bytes(*seen) > session.seq {',
     'a_stale_event_gets_the_whole_tree_and_does_not_run'),
    ("src/session.rs",
     'now.duration_since(left) < self.keep)', 'now.duration_since(left) < self.keep + Duration::from_secs(1))',
     'an_unknown_or_expired_session_gets_a_new_one'),
    ("src/session.rs",
     'let id = id::new();', 'let id = asked.map(str::to_owned).unwrap_or_else(id::new);',
     'an_unknown_or_expired_session_gets_a_new_one'),
    ("src/session.rs",
     'let Some(origin) = request.header("origin")', 'let Some(origin) = request.header("referer")',
     'another_site_cannot_open_the_socket_and_sessions_are_capped'),
    ("src/session.rs",
     'if sessions.len() >= self.max {', 'if sessions.len() > self.max {',
     'another_site_cannot_open_the_socket_and_sessions_are_capped'),
    ("src/session.rs",
     '            sessions.remove(id);\n', '',
     'a_handler_that_panics_ends_only_its_session'),
    ("src/session.rs",
     'session.left = Some(Instant::now());', 'session.left = None;',
     'an_unknown_or_expired_session_gets_a_new_one'),
    ("../ui-web/src/ui.js",
     "export {apply, build, childSpace, inputValue, syncField};", "export {apply, build, childSpace, inputValue};",
     "the_client_imports_only_what_the_renderer_it_is_served_with_exports"),
]
