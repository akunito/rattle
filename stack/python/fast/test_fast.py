# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

"""Tests of the module `fast` as it is installed. test_wheel.py runs this file with the Python of a fresh
virtual environment that has the wheel: python test_fast.py
"""

import array
import ctypes
import gc
import importlib
import importlib.metadata
import math
import subprocess
import sys
import threading
import tracemalloc
import unittest

import fast

ROUNDS = 2000


class Values(unittest.TestCase):
    def test_xor_into(self):
        for length in (0, 1, 7, 8, 31, 32, 33, 1000):
            with self.subTest(length):
                left = bytes(i * 7 % 256 for i in range(length))
                right = bytes(i * 13 % 256 for i in range(length))
                out = bytearray(left)
                self.assertIsNone(fast.xor_into(out, right))
                self.assertEqual(out, bytes(a ^ b for a, b in zip(left, right)))

    def test_only_the_part_that_was_lent_is_written(self):
        out = bytearray(b"\x01" * 12)
        fast.xor_into(memoryview(out)[4:8], b"\x03" * 4)
        self.assertEqual(out, b"\x01" * 4 + b"\x02" * 4 + b"\x01" * 4)
        fast.xor_into(memoryview(out)[:6], memoryview(out)[6:])  # neighbours don't overlap
        self.assertEqual(out[:6], bytes([3, 3, 0, 0, 3, 3]))

    def test_summarize(self):
        self.assertEqual(fast.summarize(array.array("d", [2.0, 0.5, 4.0])), (3, 0.5, 4.0, 6.5))
        values = [math.sin(i) * 10 ** (i % 9) for i in range(10000)]
        total = 0.0
        for value in values:
            total += value
        self.assertEqual(fast.summarize(array.array("d", values)), (10000, min(values), max(values), total))
        self.assertEqual(fast.summarize((ctypes.c_double * 2)(-1.0, math.inf)), (2, -1.0, math.inf, math.inf))
        count, least, greatest, total = fast.summarize(array.array("d", [math.inf, 1.0, -math.inf]))
        self.assertEqual((count, least, greatest), (3, -math.inf, math.inf))
        self.assertTrue(math.isnan(total))  # as infinity minus infinity is in Python


class Strange:
    """An object that lends no buffer."""


def refused_xor():
    """Each call that has to fail: a name, the exception, the arguments. No two cases share a buffer."""
    def out():
        return bytearray(8)

    same = out()
    whole = memoryview(out())
    return [
        ("too few", TypeError, (out(),)),
        ("too many", TypeError, (out(), b"", b"")),
        ("no buffer", TypeError, (Strange(), bytes(8))),
        ("no second buffer", TypeError, (out(), Strange())),
        ("text", TypeError, (out(), "12345678")),
        ("read only", TypeError, (bytes(8), bytes(8))),
        ("read-only view", TypeError, (memoryview(out()).toreadonly(), bytes(8))),
        ("other items", TypeError, (out(), array.array("d", [0.0]))),
        ("signed bytes", TypeError, (array.array("b", bytes(8)), bytes(8))),
        ("gaps", ValueError, (memoryview(out())[::2], bytes(4))),
        ("backwards", ValueError, (memoryview(out())[::-1], bytes(8))),
        ("two dimensions", ValueError, (memoryview(out()).cast("B", (2, 4)), bytes(8))),
        ("the same buffer", ValueError, (same, same)),
        ("overlap", ValueError, (whole[:5], whole[3:8])),
        ("lengths", ValueError, (out(), bytes(7))),
        ("empty against full", ValueError, (bytearray(), bytes(1))),
    ]


def refused_summarize():
    store = bytearray(32)
    address = ctypes.addressof(ctypes.c_char.from_buffer(store))
    off = memoryview(store)[(1 - address) % 8:]
    return [
        ("no buffer", TypeError, (Strange(),)),
        ("a list", TypeError, ([1.0],)),
        ("floats", TypeError, (array.array("f", [1.0]),)),
        ("integers", TypeError, (array.array("q", [1]),)),
        ("not aligned", ValueError, (off[:16].cast("d"),)),
        ("gaps", ValueError, (memoryview(array.array("d", [1.0] * 4))[::2],)),
        ("empty", ValueError, (array.array("d"),)),
        ("not a number", ValueError, (array.array("d", [1.0, math.nan, 2.0]),)),
    ]


class Errors(unittest.TestCase):
    def test_each_wrong_call_raises_and_changes_nothing(self):
        for function, cases in ((fast.xor_into, refused_xor()), (fast.summarize, refused_summarize())):
            for name, kind, args in cases:
                with self.subTest(function=function.__name__, case=name):
                    before = [bytes(a) for a in args if isinstance(a, (bytes, bytearray))]
                    with self.assertRaises(kind) as caught:
                        function(*args)
                    self.assertIs(type(caught.exception), kind)
                    self.assertEqual(before, [bytes(a) for a in args if isinstance(a, (bytes, bytearray))])


class Counts(unittest.TestCase):
    """Nothing is kept and nothing is given back twice, after a call that works and after one that fails."""

    def loop(self, function, args, kind):
        for _ in range(ROUNDS):
            if kind is None:
                function(*args)
                continue
            try:
                function(*args)
            except kind:
                continue
            self.fail("no exception")

    def cases(self):
        yield "xor_into", fast.xor_into, (bytearray(64), bytes(64)), None
        yield "summarize", fast.summarize, (array.array("d", [1.5] * 8),), None
        for name, kind, args in refused_xor():
            yield "xor_into: " + name, fast.xor_into, args, kind
        for name, kind, args in refused_summarize():
            yield "summarize: " + name, fast.summarize, args, kind

    def test_references(self):
        for name, function, args, kind in self.cases():
            with self.subTest(name):
                seen = [*args, function, fast, None, kind]
                # None's count has to stay as well where None never dies (3.12 on).
                before = [sys.getrefcount(it) for it in seen]
                self.loop(function, args, kind)
                after = [sys.getrefcount(it) for it in seen]
                for a, b in zip(before, after):
                    self.assertLess(abs(a - b), 50, "%d calls: %s, then %s" % (ROUNDS, before, after))

    def test_every_buffer_is_given_back(self):
        # A bytearray or an array refuses to change its size while a buffer of it is lent.
        for name, function, args, kind in self.cases():
            owners = [a for a in args if isinstance(a, (bytearray, array.array))]
            views = [a for a in args if isinstance(a, memoryview)]
            with self.subTest(name):
                self.loop(function, args, kind)
                for owner in owners:
                    owner.extend(owner[:1] or bytes(owner.itemsize if isinstance(owner, array.array) else 1))
                for view in views:
                    view.release()  # BufferError if the view itself is still lent

    def test_memory(self):
        cases = list(self.cases())

        def everything():
            for _, function, args, kind in cases:
                self.loop(function, args, kind)
            gc.collect()

        everything()
        tracemalloc.start()
        self.addCleanup(tracemalloc.stop)
        everything()
        first = tracemalloc.get_traced_memory()[0]
        everything()
        # One small object per call would be tens of kilobytes for a single case.
        self.assertLess(tracemalloc.get_traced_memory()[0] - first, 8192)


class FloatMode(unittest.TestCase):
    UPWARD = 0x800  # FE_UPWARD on x86-64

    def test_rattle_rounds_to_nearest_and_the_caller_keeps_its_mode(self):
        libm = ctypes.CDLL("libm.so.6")
        one, tiny = 1.0, 2.0 ** -60
        values, empty = array.array("d", [one, tiny]), array.array("d")
        self.assertEqual(libm.fesetround(self.UPWARD), 0)
        try:
            # A sum shows the mode. fegetround doesn't: it reads the x87 mode, which no Rattle code uses.
            before = one + tiny
            found = fast.summarize(values)
            after = one + tiny
            try:
                fast.summarize(empty)
            except ValueError:
                after_error = one + tiny
            fast.xor_into(bytearray(1), b"1")
            after_xor = one + tiny
        finally:
            libm.fesetround(0)
        self.assertGreater(before, 1.0)
        self.assertEqual(found, (2, tiny, 1.0, 1.0))
        self.assertEqual((after, after_error, after_xor), (before,) * 3)
        self.assertEqual(one + tiny, 1.0)


class Loading(unittest.TestCase):
    def test_a_second_import_of_the_module(self):
        first = sys.modules.pop("fast")
        try:
            second = importlib.import_module("fast")
            self.assertIsNot(first, second)
            for module in (first, second):
                self.assertEqual(module.summarize(array.array("d", [1.0])), (1, 1.0, 1.0, 1.0))
        finally:
            sys.modules["fast"] = first

    def test_python_threads(self):
        problems = []

        def work(seed):
            for _ in range(200):
                out = bytearray([seed]) * 100
                fast.xor_into(out, b"\xff" * 100)
                if out != bytes([seed ^ 255]) * 100:
                    problems.append(seed)

        threads = [threading.Thread(target=work, args=(seed,)) for seed in range(8)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(problems, [])

    def test_the_interpreter_ends_well(self):
        done = subprocess.run([sys.executable, "-c", "import fast; fast.xor_into(bytearray(3), b'abc')"],
                              capture_output=True, text=True)
        self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "", ""))

    def test_the_wheel_says_what_is_trusted(self):
        about = importlib.metadata.metadata("rattle-fast-example")
        self.assertEqual(about["Version"], "0.1.0")
        for word in ("T1:", "T4:", "H1:", "H8:", "runs no proof"):
            self.assertIn(word, about.get_payload())


if __name__ == "__main__":
    unittest.main(verbosity=2)
