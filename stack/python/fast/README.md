# rattle-fast-example

Two functions written in Rattle, as the Python module `fast`:

```python
import array, fast

out = bytearray(b"\x0f\xf0")
fast.xor_into(out, b"\xff\xff")                         # out is now b"\xf0\x0f"
fast.summarize(array.array("d", [2.0, 0.5, 4.0]))       # (3, 0.5, 4.0, 6.5)
```

`xor_into` raises `ValueError` if the lengths differ or the two buffers overlap. `summarize` raises it for
no values and for a NaN. The sum of values that hold both infinities is a NaN, as in Python. A wrong type of buffer, or an `out` that can't be written, is a `TypeError`.

It needs CPython 3.11 or later on x86-64 Linux with glibc, and a processor with AVX2, BMI2 and FMA. It
doesn't load in a free-threaded build of Python.
