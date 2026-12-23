# python

Python modules written in Rattle, as wheels ([RFC 0075](../../rfcs/0075-python-interop.md), [#302](https://github.com/openrattleorg/rattle/issues/302)).

- [`fast/`](fast) is an example module: two functions in Rattle with contracts, and a hand-written C file that binds them to Python through its stable ABI.
- `wheel.py` builds such a crate and writes a wheel, which `pip` installs without a network.

```sh
python3 stack/python/wheel.py stack/python/fast --compiler PACKAGE
python3 -m venv /tmp/try
/tmp/try/bin/pip install --no-index stack/python/fast/target/wheels/*.whl
/tmp/try/bin/python stack/python/fast/test_fast.py
```

It needs Python 3.11 or later with its headers, a C compiler that makes x86-64 Linux files (`$CC`, or `cc`), and a compiler package that has `rattle archive` (`--compiler`, or the active toolchain).

## Your own module

Copy `fast/`. `Rattle.json` names the crate, with `"crate-type": ["staticlib"]`. `pyproject.toml` has the name and version, and says what is bound:

```toml
[tool.rattle]
crate = "fast"          # the crate in Rattle.json
module = "fast"         # what Python imports
binding = "binding.c"   # defines PyInit_fast
```

`wheel.py` refuses a key that it doesn't know. Follow the rules of the RFC in the Rattle code: an exported function has no `requires`, never panics, always returns, and reports a wrong argument by its result. The binding does the rest: it checks and borrows buffers, refuses overlapping ones, sets the float mode, and turns results into exceptions.

## What is proved, and what is trusted

- **Stated in contracts:** `fast_xor_into` changes `out` to the exclusive-or of both, or leaves it alone if the lengths differ. `fast_summarize` counts the values, refuses an empty list, and writes nothing when it refuses. `#![total]` adds that both always return. The proofs are in `fast/proofs`; They passed the checker once, run by hand; `bazel build //:fast` in `fast/` is to check them, and nobody has run that yet. No CI job checks them, so a later change could break them unnoticed.
- **Only tested:** that the least, the greatest and the sum are right. The sum is a NaN if both infinities are among the values.
- **Trusted:** the C binding, CPython, the C compiler and linker, and the code generator where no theorem covers the build. No proof looks at `binding.c`: a mistake there can break memory whatever the contracts say. The wheel's own `METADATA` lists all of it, with the hypotheses H1 to H8 of the RFC.

`wheel.py` runs no proof, and says so each time.

## Limits

- x86-64 Linux with glibc, and a processor with AVX2, BMI2 and FMA. The tag is `linux_x86_64`, not `manylinux`, so a package index refuses the wheel.
- You write the binding by hand. A generator (`rattle pyext`) is the RFC's next step.
- CPython with the GIL, which is held during a call.
- Two such modules in one process are two runtimes, and nobody has tested that.

## Tests

`python3 -m unittest discover -s stack/python/tests` tests `wheel.py` with stand-ins for the compilers. With `$RATTLE_COMPILER` set to a package for Linux, it also builds the example, installs it into a fresh environment and runs `fast/test_fast.py`, which calls each function thousands of times and checks results, errors, reference counts, released buffers and memory.
