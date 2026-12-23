#!/usr/bin/env python3
"""The macOS port builds only in long jobs, so these cheap tests hold what a merge has broken before."""
from pathlib import Path
import re
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "rattle/bootstrap/macos"))
import generate_sources as gs  # noqa: E402


def targets(crate):
    """What the crate's root lists, or None when a script generates the root or it lists nothing."""
    try:
        text = gs.crate_root(crate).read_text(encoding="utf-8")
    except FileNotFoundError:
        return None
    listed = re.search(r"^#!\[targets\(([^)]*)\)\]", text, re.M)
    return set(re.findall(r'"([^"]+)"', listed[1])) if listed else None


class Port(unittest.TestCase):
    def test_a_crate_lists_every_target_of_the_crates_that_use_it(self):
        lacking, seen = [], 0
        for crate in gs.all_crates("compiler/cli/rattle"):
            wanted = targets(crate)
            for dep in gs.deps_of(crate) if wanted else ():
                has = targets(dep)
                seen += has is not None
                if has is not None and not wanted <= has:
                    lacking.append(f"{dep} lacks {sorted(wanted - has)}, which {crate} lists")
        self.assertGreater(seen, 100)
        self.assertEqual(lacking, [])

    def test_every_arm64_verdict_says_that_its_code_is_not_proved(self):
        for name in ("proved.rt", "hosted.rt"):
            text = (ROOT / "rattle/compiler/cli/rattle/src" / name).read_text(encoding="utf-8")
            branch = text[text.index("if let Some(os) = arm64_os {"):]
            branch = branch[:branch.index("\n    }\n")]
            # Two crates with the same id are refused before anything is written, as on x86-64.
            self.assertRegex(branch, r"arm64_image[\s\S]*ids\.with_own\(\)\?;[\s\S]*disk::write", name)
            self.assertRegex(branch, r"note_unproved_code\(\)\?;[\s\S]*disk::write_executable_bytes", name)

    def test_arm64_linux_knows_every_linux_call(self):
        """An unknown call compiles, and then the program gets ENOSYS."""
        backend = ROOT / "rattle/compiler/backend"
        calls = (backend / "runtime/src/calls.rt").read_text(encoding="utf-8")
        runtime = (backend / "arm64/src/linux_runtime.rt").read_text(encoding="utf-8")
        names = re.findall(r'^    \("(\w+)", \d+, \d+\),$', calls, re.M)
        self.assertGreater(len(names), 300)
        families = tuple(re.findall(r'name\.starts_with\("(\w+_)"\)', runtime))
        known = set(re.findall(r'"(\w+)"', runtime))
        self.assertEqual([it for it in names if it not in known and not it.startswith(families)], [])

    def test_the_self_test_looks_for_that_note(self):
        note = re.search(r'fn note_unproved_code\(\)[^{]*\{\s*disk::note\("([^"]+)"\)',
                         (ROOT / "rattle/compiler/cli/rattle/src/proved.rt").read_text(encoding="utf-8"))
        script = (ROOT / "rattle/bootstrap/macos/rattle-macos").read_text(encoding="utf-8")
        self.assertIn(f'ARM64_NOTE = "{note[1]}"', script)


    def test_the_unmapped_system_calls_are_those_listed(self):
        """A call that isn't mapped returns ENOSYS on a Mac. When you map one, take its line out of the list."""
        read = lambda path: (ROOT / "rattle" / path).read_text(encoding="utf-8")  # noqa: E731
        calls = re.findall(r'^    \("([a-z0-9_]+)", *\d+, *\d+\),', read("compiler/backend/runtime/src/calls.rt"), re.M)
        lookup = read("compiler/backend/arm64/src/darwin.rt").split("pub fn lookup_syscall", 1)[1]
        mapped = re.findall(r'"([a-z0-9_]+)"', lookup.split("_ => CallKind::Enosys", 1)[0])
        listed = read("bootstrap/macos/unmapped_calls.txt").split()
        self.assertEqual(len(mapped), len(set(mapped)))
        self.assertEqual([call for call in calls if call not in mapped], listed)
        # Without this, dropping a mapping and listing the call would pass.
        self.assertLessEqual(len(listed), 168, "a call that worked on a Mac no longer does")
        self.assertIn(f"names {len(calls)} Linux system calls", read("bootstrap/macos/README.md"))
        self.assertIn(f"On a Mac, {len(calls) - len(listed)} of them", read("bootstrap/macos/README.md"))


if __name__ == "__main__":
    unittest.main()
