# gpu-core

What launching a kernel on an NVIDIA GPU needs and no GPU: the shape of a launch, a kernel's parameters as its PTX declares them, and the check of the arguments against them. It has no `unsafe` code. [`gpu`](../gpu/README.md) does the calls of the driver. Tracked in [#297](https://github.com/openrattleorg/rattle/issues/297).

**Nothing here is proved.**
