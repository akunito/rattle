# gpu

Runs kernels on NVIDIA GPUs through the CUDA driver: it loads a module of PTX, allocates the device's memory, copies to and from it, and launches kernels, at once or on a stream that events time. It loads `nvcuda.dll` or `libcuda.so.1` when a program asks for a GPU, so it needs no CUDA toolkit, and a program that has it starts on a machine with no driver. Tracked in [#297](https://github.com/openrattleorg/rattle/issues/297).

**Nothing here is proved.** It trusts the driver, the GPU and the declarations of `src/driver.rs`. On Linux `libcuda.so.1` is found by name, as by every CUDA program, so whoever sets `LD_LIBRARY_PATH` for the process chooses the library. A launch is `unsafe`: the number and types of a kernel's arguments are checked against its PTX, and nothing checks what the kernel does with them.

The PTX may come from [`emit_ptx`](../../rattle/docs/REFERENCE.md), which writes it from Rattle, or be written by hand. `gpu FILE.ptx` runs the kernel `vector_add` of a module and compares each sum with the host's.

## Tests

The tests that launch kernels need a GPU. Where there is none, as on CI, they say so and launch nothing, so CI checks that this builds and refuses cleanly, not that kernels run. They were run on Windows 11 with an RTX 5070. No one has run them on Linux.
