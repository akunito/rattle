# The crates of stack/, run on Windows

`stack/rattle.sh` builds each crate of `stack/` with the Rattle compiler for Linux and runs its tests there. This folder does the
same for Windows: `build.py` builds the crates, their tests and their programs on Linux, and `run.py` runs them on a Windows machine.
[`windows-programs.yml`](../../../../.github/workflows/windows-programs.yml) does both in CI.

    # on Linux: COMPILER is a `rattle`, LINKER the program `link_windows`, REPOSITORY the checkout
    python3 build.py COMPILER LINKER REPOSITORY out
    # on Windows, in a checkout, with `out/run` copied over:
    python run.py out\run

The list of crates is the one in `stack/test.sh` and the test harness is `rattle/bazel/harness`, so nothing is listed twice. Nothing is
proved, since nothing models Windows yet, and the baseline generator builds everything.

## What does not work yet

`known.txt` names each test that fails on Windows only, with the reason. What fails on Linux too stays in the lists of `stack/rattle.sh`;
`build.py` copies them beside the programs. A failure that is in neither list ends `run.py` with an error, and so does a line of `known.txt`
whose test works: whoever repairs it deletes the line in the same change.

Each test is a process of its own, in the folder `stack/` as on Linux, with an empty folder as its temporary one. It has 300 seconds, not the
60 of Linux: the baseline generator makes slow code, and `run.py` runs four at a time on a small machine.
