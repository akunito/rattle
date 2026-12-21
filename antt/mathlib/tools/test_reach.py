# SPDX-License-Identifier: Apache-2.0

import subprocess
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory


class ReachTest(unittest.TestCase):
    def test_package_qualified_from_import(self):
        library = Path(__file__).resolve().parent.parent
        with TemporaryDirectory() as tmp:
            project = Path(tmp) / "project"
            project.mkdir()
            (project / "Lib.antt").write_text(
                "from package.mathlib.Core use Prelude.DecidableEq\n", encoding="utf-8"
            )
            out = Path(tmp) / "mathlib"
            out.mkdir()
            (out / "antt-project.json").symlink_to(library / "antt-project.json")

            subprocess.run(
                [sys.executable, library / "tools/reach.py", out, project], check=True
            )

            src = out / "src"
            self.assertTrue((src / "Core/Prelude.antt").is_file())
            self.assertIn("pub mod Prelude\n", (src / "Core.antt").read_text("utf-8"))


if __name__ == "__main__":
    unittest.main()
