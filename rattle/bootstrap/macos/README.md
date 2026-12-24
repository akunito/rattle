# Rattle on macOS (Apple Silicon `arm64`)

Complete, 100% native, **self-hosted Apple Silicon (`aarch64-apple-darwin`)** community port of Anthropic's **Rattle** compiler, formal **AnTT** prover, AnTT's slow `proved` kernel ([verified through Aeneas by its authors](../../../antt/README.md#trusted-base), not by this port), and a direct ARM64 + Mach-O 64-bit codegen backend.

Every ARM64 Mach-O binary emitted by `rattle` itself (`rattle build`, `rattle verdict`, `rattle arm64-link`, and Stages 2–4 of the compiler) is built and ad-hoc signed directly inside Rattle's own pure-Rattle backend — with **zero C compiler, zero system `ld`, and zero external `codesign` subprocesses**. External Xcode Command Line Tools (`install_name_tool` / `codesign`) are only needed once when building `libantt_facade.dylib` with Cargo (or when signing the initial Stage 0 AnTT bootstrap binary from scratch).

> [!NOTE]
> This is an unofficial Apple Silicon macOS port of [`anthropics/rattle`](https://github.com/anthropics/rattle) under the [Apache License 2.0](../../../LICENSE). Upstream `--target x86_64-linux` ELF cross-compilation remains intact, and `--target aarch64-linux` builds static ARM64 Linux executables. Unlike the upstream x86-64 Linux backend, the ARM64 Mach-O backend itself is not formally verified against a formal ARM64/Darwin processor model — AnTT formal proofs verify programs at the MIR/contract level.

## Optimized Builds

Pass `-O3 --whole-program --no-fallback` with `--target arm64-macos` or `--target aarch64-linux` for optimized programs. The compiler then runs Rattle's MIR passes before native code generation. At every level, the ARM64 emitter uses direct calls, promotes private stack slots to registers, reuses floating-point results and folds redundant branches. Contributed by [bthnmrgz](https://github.com/bthnmrgz). Like the rest of the ARM64 backend, these passes are not formally verified.

A crate that is given already compiled (`NAME=DIR/NAME.rti`) needs its `.rti`, `.rtc` and `.rtb` files beside each other for both ARM64 targets. `rattle bodies` writes the `.rtb`. It is needed at every level, `-O3` included, because the ARM64 backend makes code from a crate's MIR and doesn't read the object files (`.rto`, `.rts`) of other levels.

```sh
# Run the native code generation tests with a compiler
python3 -B rattle/bootstrap/macos/check_native.py build/rattle

# Rebuild after changing compiler sources: three stages, native tests on each,
# and the last two must match byte for byte before `build/rattle` is replaced
python3 -B rattle/bootstrap/macos/rebuild_local.py -j 8
```

`check_programs.py` runs the repository's own tests, which Bazel runs on x86-64 Linux, with a compiler that runs on macOS: every `program_test` at the levels of its rule and in the interpreter, every `errors_test`, and every `rattle_test`. It reads the `BUILD.bazel` files, so it has no list of tests to keep. A test that can't pass on macOS is in `exceptions.json` with the reason, and it is an error if such a test passes.

```sh
python3 -B rattle/bootstrap/macos/check_programs.py --jobs 4               # everything
python3 -B rattle/bootstrap/macos/check_programs.py tests/language/...    # or some of it
```

With `--target aarch64-linux` it builds the same tests for ARM64 Linux. They run on an ARM64 Linux machine, or through a `--runner` command that runs a shell on one, such as a container with an image that you have. Their exceptions are in `linux_exceptions.json`.

On ARM64 Linux a program's stacks follow `ulimit -s`, as on x86-64 Linux, and `--stack-size` sets the size to use where the limit is more than the machine's memory. `main` in a program linked to the C library is the exception: it runs on the stack that Linux made, uses 32 MiB of it at most, and leaves the last 512 KiB to the runtime.

```sh
python3 -B rattle/bootstrap/macos/check_programs.py --target aarch64-linux \
  --runner "docker run --rm -i --init --pull=never --platform linux/arm64 alpine:latest"
```

`rebuild_local.py` starts from the `rattle` and `libantt_facade.dylib` in `build/`, and needs `antt` (`cargo build --release --manifest-path antt/Cargo.toml`). `prepare_std.py` caches the compiled standard library crates in `build/arm64-library/`, keyed by the compiler and the library sources.

## Self-Hosted Fixed-Point Check

Each stage compiles the next compiler natively on Apple Silicon:

* **Stage 1** is the `bootstrap` compiler, made by Stage 0 in AnTT (`RattleReference` and `RattleMacOS`).
* **Stage 2** is the first full `rattle`, built by Stage 1 together with `libantt_facade.dylib`.
* **Stage 3** is `rattle` built by Stage 2, and **Stage 4** is `rattle` built by Stage 3.

Stages 1 and 2 come from other compilers, so their bytes differ. The fixed point is reached when `rattle` compiles itself: Stages 3 and 4 must be the same bytes, and the build stops if they aren't.

## Showcase: Native Apple Silicon Ray Tracer (`examples/ray_tracer`)

Anthropic's 21-crate physically-based path tracer (8-lane SIMD packets, BVH trees, 256-path Monte Carlo integration per pixel, and multi-threading) compiles directly to a **1.7 MB self-signed `arm64` Mach-O executable in ~8 seconds** and saturates all 10 Apple Silicon cores (~970% CPU):

| `town` (480×270, 59.3s @ 976% CPU) | `stairs` (640×360, 53.5s @ 967% CPU) |
|---|---|
| ![Town scene rendered natively on Apple Silicon](assets/town.png) | ![Stairs scene rendered natively on Apple Silicon](assets/stairs.png) |

These times are from v0.1.1. With v0.1.3 and `-O3 --whole-program --no-fallback`, the program compiles in about 5 seconds (2.3 MB) and renders byte-for-byte the same images in 9.8s (`town`) and 9.9s (`stairs`).

<details>
<summary>Compile and render `examples/ray_tracer/demo` yourself</summary>

```sh
mkdir -p build/ray_tracer
(cd rattle && ../build/rattle build --unproved --target arm64-macos \
  -O3 --whole-program --no-fallback \
  --crate-name demo --output ../build/ray_tracer/demo --threads 8 \
  --library-crates core,os,access,heap,global,alloc,std \
  core=library/core/src/lib.rt \
  os=library/os/src/lib.rt,core \
  global=library/global/src/lib.rt,core \
  access=library/access/src/lib.rt,core,os \
  alloc=library/alloc/src/lib.rt,core,global \
  heap=library/heap/src/lib.rt,core,os,access,alloc \
  std=library/std/src/lib.rt,core,os,access,heap,global,alloc \
  lanes=examples/ray_tracer/lanes/src/lib.rt,core \
  width=examples/ray_tracer/avx2/width/src/lib.rt,core \
  kernel=examples/ray_tracer/kernel/src/lib.rt,core,width,lanes \
  routine=examples/ray_tracer/routine/src/lib.rt,core,kernel,lanes \
  machine=examples/ray_tracer/avx2/machine/src/lib.rt,core,kernel,routine \
  optics=examples/ray_tracer/optics/src/lib.rt,core,std \
  darboux=examples/ray_tracer/darboux/src/lib.rt,core,std \
  lemmas=examples/ray_tracer/lemmas/src/lib.rt,core,optics,std \
  equation=examples/ray_tracer/equation/src/lib.rt,core,darboux,lemmas,optics,std \
  ordinary=examples/ray_tracer/ordinary/src/lib.rt,core,equation,lemmas,optics,std \
  plain=examples/ray_tracer/plain/src/lib.rt,core,lemmas,optics,std \
  fast=examples/ray_tracer/fast/src/lib.rt,core,machine,kernel,lanes,lemmas,optics,std \
  scenes=examples/ray_tracer/scenes/src/lib.rt,core,optics,std \
  demo=examples/ray_tracer/demo/src/main.rt,core,fast,optics,ordinary,plain,scenes,std)

./build/ray_tracer/demo fast town 480 270 > town.ppm
./build/ray_tracer/demo fast stairs 640 360 > stairs.ppm
```

</details>

## What Works Natively on Apple Silicon macOS

| Component | Status | Details |
|---|---|---|
| **Self-Hosted Compiler (`build/rattle`)** | Native `arm64` | Full 210-crate Rattle CLI (`build`, `interface`, `codegen-interface`, `mir`, `shims`, `interpret`, `logic`, `contracts`, `theorem`, `typing`, `verdict`, `arm64-link`). Defaults to `--target arm64-macos` while preserving upstream `--target x86_64-linux` ELF cross-compilation. |
| **ARM64 Linux Target (`--target aarch64-linux`)** | Cross-compiled | Static-PIE ELF with no libc, ARMv8.0-A baseline (Raspberry Pi, AWS Graviton), contributed by [Daniel Morris](https://github.com/danieljohnmorris). A program with foreign functions is linked to the system's C library instead: see [the ARM64 Linux folder](../linux-arm64/README.md). |
| **Pure-Rattle ARM64 Mach-O Backend ([`compiler/backend/arm64/`](../../compiler/backend/arm64/))** | Native `arm64` | A `#![never_panics]` crate, in which only `target.rt` knows the differences between macOS and Linux: direct AArch64 ISA encoding, 8–128-bit & wide/carrying/saturating/atomic/SIMD/float ops, 95 `libSystem.B.dylib` imports, Darwin AAPCS64 FFI adapters, deterministic 16 KiB Mach-O + `LC_DYLD_CHAINED_FIXUPS` + `LC_UUID` + embedded SHA-256 ad-hoc `LC_CODE_SIGNATURE` (`CS_ADHOC \| CS_LINKER_SIGNED`). |
| **Embedded AnTT Formal Prover (`build/libantt_facade.dylib`)** | Native `arm64` | Native `aarch64-apple-darwin` dynamic library exporting all 141 `_rattle_shim_*` symbols (`@loader_path/libantt_facade.dylib`). Checks all 42 formal AnTT logic libraries in ~5s, proves contracts/theorems in <1s, rejects false contracts with counterexamples, and writes signed Mach-O or ELF programs via `verdict`. An ARM64 verdict covers the program at the MIR level; no theorem covers the ARM64 code made from it, and `verdict` prints a note that says so. |
| **Standalone AnTT & its `proved` Kernel (`antt/`)** | Native `arm64` | Builds and runs on macOS with no change from this port. [`raw.rs`](../../../antt/kernels/proved/store/src/raw.rs) already translates Linux's `mmap` flags and `madvise` advice for macOS, and pages it gives back read as zero. |
| **Stage 0 Formal Backend (`RattleMacOS`, [`src/`](src/))** | Not verified as a whole | 19 pure-AnTT modules. The 19 theorems in [`src/Proofs.antt`](src/Proofs.antt) are small facts: the sizes of some code sequences, the encodings of seven instructions, that inverting a condition twice gives it back, and the page layout of the Mach-O file, some of it for one sample. None says that the code made from a program is right. `antt check` checks them in the self-test, and `rattle-macos verify` rechecks one with `antt-core --kernel proved` (no axioms are used). |

> **Other monorepo component (`x86-model/`):** The repository's third top-level directory, [`x86-model/`](../../../x86-model/README.md) (the Lean 4 formal x86-64 processor and Linux process model used by upstream x86-64 proofs — not used by the ARM64 macOS backend), also builds natively on Apple Silicon with Lean 4.33.1 (`lake build` on `@x86`, `@x86-user`, and `@x86-demo`).

### System calls and `std`

Rattle's runtime names 309 Linux system calls ([`calls.rt`](../../compiler/backend/runtime/src/calls.rt)). `lookup_syscall` in [`darwin.rt`](../../compiler/backend/arm64/src/darwin.rt) says what becomes of each of them on a Mac:

* **Mapped**: 141 of them reach `libSystem`.
* **Absent**: 1 of them (`copy_file_range`) returns "Function not implemented" (`ENOSYS`), and `std` goes on without it.
* **Refused**: a program that can reach one of the other 167 isn't built. The error names each such call and says why. Code that the program can't reach doesn't count.

So a program that uses one of these parts of `std` isn't built for a Mac yet:

* **Processes and signals**: `std::process::Command`, which needs `fork`, `execve` and `wait4`, and `std::signal`, which needs signal descriptors.
* **`std::os::linux`**: calls that only Linux has or that aren't translated yet, such as `io_uring`, `epoll`, `inotify`, extended attributes, record locks, and mapping a file into memory.

`std::env::current_exe` is built, but fails when it runs: it reads `/proc/self/exe`, which a Mac doesn't have.

The mappings in `darwin.rt` and [`darwin_runtime.rt`](../../compiler/backend/arm64/src/darwin_runtime.rt) are machine code written by hand. New support for macOS goes into files `NAME.macos.rt` of `std`, which are Rattle code that calls `libSystem` as foreign functions, as `NAME.windows.rt` files do for Windows. **Follow-up: move the older mappings into such files**, so that only the calls that every program needs stay in the backend.

For both ARM64 targets, the `cfg` conditions in `.rs` files are still those of `x86_64-linux`: `target_arch` is `"x86_64"` and `target_os` is `"linux"`. `rattle --print cfg --target arm64-macos` shows them.

### Calls to C

A program can call the functions that it imports from C, and the calls can take and give numbers, pointers to data and structs. It isn't built yet if it can reach one of these:

* A pointer for C to a function, for example the comparison that `qsort` calls.
* A call through a pointer to an `extern "C"` function.
* A function that the program both imports from C and defines itself. With `--image`, the import is that of the image.
* A static of C, such as `environ`.

### Copies of code, and their limits

x86-64 makes types as the program runs. ARM64 makes a copy of a function for each set of types. Code that needs the type behind a `dyn` value has a copy for each type behind that trait in the program, and compares the value's table to find the right one. Examples are a call of a generic method, or a `&dyn Named` made from a `&dyn Shape` when `Shape: Named`.

A program that can reach code past one of these limits isn't built for ARM64, and the error names the limit. Nothing else is put in its place.

* One generic function can have 65,536 sets of types. A function that calls itself with two types made from its own can need more.
* A trait whose `dyn` values are opened like this can have 4,096 types behind it.
* A function that opens `dyn` values inside one another can have 65,536 copies of what is inside. With two types behind the trait, that is about 15 values at once.

The generator also has no code for the SHA-256 instructions, for carry-less multiplication, for the bits that a mask picks, and for an `await` where a `dyn` value is open. So far the front end makes none of these for ARM64. `compiler/backend/arm64/tests` checks that they are refused too, as is MIR that means nothing.

A type can have 128 levels, and a type argument 256. A program that gets past that aborts, as on x86-64.

## Quick Usage

> If you downloaded a prebuilt release tarball, unpack `rattle` and `libantt_facade.dylib` into `build/` (and `chmod +x build/rattle`). Otherwise, follow **Building From Scratch** below.

```sh
# Run full self-test (signature, native arm64 & x86_64-linux builds, formal AnTT theorem+verdict, Stage 0 proofs)
# With a prebuilt release, the Stage 0 proofs step is skipped until you build `antt` with Cargo
./rattle/bootstrap/macos/rattle-macos self-test

# Compile a Rattle program directly to a signed native arm64 Mach-O binary (zero C compiler/ld/codesign)
./rattle/bootstrap/macos/rattle-macos build rattle/tests/programs/hello/src/main.rt -o build/hello --profile std
./build/hello

# Cross-compile from macOS to x86_64-linux static-PIE ELF
./rattle/bootstrap/macos/rattle-macos build rattle/tests/programs/operations/src/main.rt -o build/ops.elf --profile core --target x86_64-linux

# Cross-compile from macOS to an ARM64 Linux static-PIE ELF (copy it to the Linux machine and run it there)
./rattle/bootstrap/macos/rattle-macos build rattle/tests/programs/hello/src/main.rt -o build/hello-linux --target aarch64-linux

# Formally prove a Rattle program with AnTT (`logic` -> `theorem` -> `verdict`) and write an arm64 Mach-O.
# The proof covers the program's MIR, not the arm64 code
./rattle/bootstrap/macos/rattle-macos prove rattle/bootstrap/macos/tests/proved_demo/proved_demo.rt \
  -o build/proved_demo \
  --proof Lib.antt=rattle/bootstrap/macos/tests/proved_demo/proofs.antt
./build/proved_demo; echo "exit=$?"   # exit=42, as proved of the program's MIR

# Run the MIR interpreter natively (takes compiled `.mir` units)
./build/rattle interpret --crate-name operations --output build/ops.out \
  build/stage4/core.mir build/verify/operations.mir

# Rebuild Stage 3 -> Stage 4 and re-check byte-for-byte fixed-point self-hosting (~2 min)
./rattle/bootstrap/macos/rattle-macos self-host -j 8
```

## Building From Scratch on Apple Silicon macOS

### Prerequisites
- Apple Silicon Mac (`arm64` macOS)
- Xcode Command Line Tools (`xcode-select --install`) — only needed for building the Rust `libantt_facade.dylib` (`install_name_tool` + `codesign`) and signing the initial Stage 0 `stage1/bootstrap` binary; binaries emitted by `rattle` itself are self-signed in pure Rattle
- Rust toolchain matching [`antt/rust-toolchain.toml`](../../../antt/rust-toolchain.toml) (`rustup` automatically selects `nightly-2026-08-15` inside `antt/`)
- Python 3.9 or later (the `python3` that ships with macOS works)

### Full Bootstrap (Stage 0 → Stage 1 → Stage 2 → Stage 3 == Stage 4)

```sh
# 1. Build native macOS AnTT (`antt` and `antt-core`, which runs the slow `proved` kernel)
cargo build --release --manifest-path antt/Cargo.toml

# 2. Generate AnTT mounts and computed Rattle compiler sources
python3 rattle/bootstrap/macos/generate_mounts.py
python3 rattle/bootstrap/macos/generate_sources.py

# 3. Bootstrap Stage 1 native arm64 bootstrap compiler via Stage 0 AnTT (RattleMacOS)
python3 rattle/bootstrap/macos/build_rattle.py write-manifest compiler/cli/bootstrap build/stage1/bootstrap.crates
python3 rattle/bootstrap/macos/compile.py -j 8 --work build/stage1/bootstrap.work \
  build/stage1/bootstrap.crates build/stage1/bootstrap

# 4. Self-host Stage 2 -> Stage 3 -> Stage 4 and install `build/rattle` + `build/libantt_facade.dylib`
python3 rattle/bootstrap/macos/build_rattle.py self-host build/stage1/bootstrap -j 8

# 5. Verify everything end-to-end
./rattle/bootstrap/macos/rattle-macos self-test
```

## Architecture Highlights

* **Dedicated Registers**: `X0`–`X7` working/args, `X8` indirect return pointer, `X15` internal offset scratch, `X16` call/jump target, `X26` TLS delta (`TLS_REG`), `X27` Mach-O image load base (`BASE_REG`), `X28` stack limit (`LIMIT_REG`), `X29` frame pointer (`FP`), `X30` link register (`LR`). `X26`–`X29` are AAPCS64 callee-saved across `libSystem.B.dylib` and `libantt_facade.dylib` calls.
* **Mach-O 16 KiB Apple Silicon Layout ([`compiler/backend/arm64/src/macho.rt`](../../compiler/backend/arm64/src/macho.rt))**:
  * `__PAGEZERO` (`4 GiB`)
  * `__TEXT`: Mach-O header (`LC_UUID`, `LC_BUILD_VERSION`, `LC_MAIN` 32 MiB stack, `LC_LOAD_DYLIB`s, `LC_DYLD_CHAINED_FIXUPS`, `LC_CODE_SIGNATURE`) + `Pointers` + `Rodata` + `Text`
  * `__DATA`: 16 KiB `__got` (`DYLD_CHAINED_PTR_64_OFFSET`) + `Data` + zerofill `Bss` / `Tables` / `ThreadLocals`
  * `__LINKEDIT`: chained fixups + empty exports trie + strtab + pure-Rattle SHA-256 ad-hoc `LC_CODE_SIGNATURE`
* **Darwin Runtime & Syscalls ([`darwin.rt`](../../compiler/backend/arm64/src/darwin.rt), [`runtime.rt`](../../compiler/backend/arm64/src/runtime.rt))**: Maps Rattle's Linux syscall intrinsics (`read`, `write`, `openat`, `fstat`, `newfstatat`, `getdents64`, `mmap`/`munmap`/`mremap`, `clock_gettime`, `futex` → `os_sync_wait_on_address`/`os_sync_wake_by_address_*`, `clone` → `pthread_create`, etc.) onto `libSystem.B.dylib`, and translates structs, flags and errors. [Not every call is mapped](#system-calls-and-std).
