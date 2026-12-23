# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
"""The bugs that stack/controls.py plants to try the tests of ui-pwa. Literals only: it reads this file, and runs none of it."""

# (file in this folder, exact text, replacement, the test that must fail or a tuple of them)
CONTROLS = [
    ("src/lib.rs",
     "all.extend_from_slice(&(path.len() as u64).to_le_bytes());\n", "",
     "the_version_tells_apart_files_that_concatenate_alike"),
    ("src/lib.rs",
     "all.extend_from_slice(&(bytes.len() as u64).to_le_bytes());\n", "",
     "the_version_tells_apart_files_that_concatenate_alike"),
    ("src/lib.rs",
     'part != "." && part != ".."', 'part != "."',
     "a_path_outside_the_folder_or_needing_escape_is_refused"),
    ("src/lib.rs",
     "manifest_text.clone().into_bytes()", "Vec::new()",
     ("a_listed_manifest_is_the_one_that_is_written", "write_puts_a_manifest_and_a_worker_that_caches_every_file")),
    ("src/lib.rs",
     "if path == MANIFEST {", "if path == MANIFEST && files.len() > 9 {",
     "a_listed_manifest_is_the_one_that_is_written"),
    ("src/lib.rs",
     "if !files.contains(&shell) {", "if files.is_empty() {",
     "write_refuses_and_writes_nothing_when_a_listing_is_wrong"),
    ("src/lib.rs",
     ".filter((key) => key.startsWith({prefix}) && key !== CACHE)", ".filter((key) => key.startsWith({prefix}) || key !== CACHE)",
     "the_worker_deletes_only_its_own_older_caches_and_keeps_other_origins_out"),
]
