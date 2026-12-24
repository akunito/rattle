#!/usr/bin/env bash
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

# build.sh COMPILER LIBDIR OUT LINKER (those of ../build.sh): links src/walk.rt for Windows into OUT/walk.exe, reads its unwind
# data back with ../check_unwind.py, and requires what the link says of a function whose frame nobody states. On Windows,
# `python -B walk.py OUT\walk.exe` walks the program's stacks.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
compiler=$(realpath "$1"); lib=$(realpath "$2"); out=$(realpath -m "$3"); linker=$(realpath "$4")
libs=core,os,access,heap,global,alloc,std
options=(); for name in ${libs//,/ }; do options+=(--interface "$lib/$name.interface" --codegen-interface "$lib/$name.codegen-interface"); done
common=(--library-crates $libs --crate-name app)
mkdir -p "$out"

# object NAME WORD...: makes OUT/NAME.object of walk.rt
object() {
  "$compiler" object "${common[@]}" --output "$out/$1.object" "${@:2}"
}
# linked NAME OBJECT...: links it with these, and leaves what the link says in OUT/NAME.stderr
linked() {
  "$linker" link --unproved --target x86_64-windows "${common[@]}" --output "$out/$1.exe" "$out/$1.object" "${@:2}" 2> "$out/$1.stderr"
}
# says NAME TEXT
says() {
  grep -qF -- "$2" "$out/$1.stderr" || { echo "FAIL: the link of $1 does not say '$2':"; cat "$out/$1.stderr"; exit 1; }
}

object walk --target x86_64-windows --baseline "${options[@]}" "$here/src/walk.rt"
linked walk "$lib"/*.object || { cat "$out/walk.stderr"; exit 1; }
python3 -B "$here/../check_unwind.py" "$out/walk.exe"

# An object for Linux states no frame, so the link names the first function that has none.
object linux --baseline "${options[@]}" "$here/src/walk.rt"
if linked linux "$lib"/*.object; then echo "FAIL: a program with no frames was linked"; exit 1; fi
says linux 'nothing states the frame of'
[ ! -e "$out/linux.exe" ] || { echo "FAIL: the refused link left a file"; exit 1; }
echo "OK   refused: an object with no frames"

# The generator of `-O3` says that it does not state its frames, and the link passes that on. Its object holds the whole
# program, since the objects of `std` above come from sources and not from bodies.
"$compiler" bodies --target x86_64-windows "${common[@]}" --output "$out/fast.bodies" "${options[@]}" "$here/src/walk.rt"
object fast --target x86_64-windows -O3 --whole-program "$out/fast.bodies" "$lib"/*.bodies
linked fast || { cat "$out/fast.stderr"; exit 1; }
says fast "functions of this program don't state their frames"
echo "OK   fast.exe: $(cat "$out/fast.stderr")"
