# SPDX-License-Identifier: Apache-2.0

"""Run with python3 -B -m unittest discover -s antt/mathlib/tools."""

import json
import os
import unittest
from functools import partial
from multiprocessing import get_context
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch


class CheckTests(unittest.TestCase):
    @patch.dict(os.environ, JOBS="1")
    def test_over_with_fresh_workers(self):
        import check

        # A fresh interpreter imports check without the parent's --over flag.
        pool = partial(check.ProcessPoolExecutor, mp_context=get_context("spawn"))
        with TemporaryDirectory() as folder:
            top = Path(folder)
            (top / "src/Base").mkdir(parents=True)
            (top / "coded/src").mkdir(parents=True)
            for name in ("Lib", "Base/Choice", "Support"):
                (top / f"src/{name}.antt").touch()
            work = top / "work"
            drafts = work / "out/draft"
            drafts.mkdir(parents=True)

            def draft(module, name, uses):
                item = dict(
                    kind="text", name=name, sig=name, lean=name, uses=uses, term_uses=[]
                )
                (drafts / f"{module}.jsonl").write_text(
                    json.dumps({"module": module}) + "\n" + json.dumps(item) + "\n",
                    encoding="utf-8",
                )

            draft("A", "x", [])
            draft("B", "y", [["y", "proof.B"], ["x", "proof.A"]])
            draft("C", "held-type-z", [["z", "mathlib.Support"]])

            class ReachedAntt(Exception):
                pass

            # Stop at the first call to antt and inspect its inputs.
            with (
                patch.multiple(
                    check,
                    TOP=top,
                    OVER=True,
                    LIB="proof",
                    BASE="mathlib",
                    ProcessPoolExecutor=pool,
                ),
                patch.object(check.Run, "antt", side_effect=ReachedAntt),
                self.assertRaises(ReachedAntt),
            ):
                check.main(["--over", str(work), str(top), "y", "held-type-z"])

            src = work / "tree/src"
            self.assertEqual((src / "A.antt").read_text("utf-8").strip(), "x")
            self.assertEqual(
                (src / "B.antt").read_text("utf-8").strip(), "from proof.A use x\n\ny"
            )
            self.assertIn("held-type-z", (src / "C.antt").read_text("utf-8"))
            imports = (work / "top/src/All.antt").read_text("utf-8")
            self.assertIn("from mathlib.Support use", imports)
