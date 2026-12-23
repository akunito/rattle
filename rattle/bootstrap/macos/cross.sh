#!/bin/bash
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
#
# cross.sh COMPILER: builds the compiler for an Apple silicon Mac on x86-64 Linux, so that a Mac has little left to do.
# COMPILER is a Rattle compiler that runs here. As in ../../bootstrap.sh it only builds stage 1 and is then trusted.
#
# It leaves in the repository's build/stage3 the compiler and antt.shims, the source of the library that it loads. On the
# Mac, `build_rattle.py reproduce` builds that library, has the compiler build itself, and compares the two.
set -euo pipefail

if [ $# -ne 1 ] || [ ! -x "$1" ]; then echo "usage: cross.sh COMPILER" >&2; exit 2; fi
given=$(realpath "$1")
cd "$(dirname "$0")/../.."
source bootstrap/steps.sh

rm -rf build/stage1 ../build/stage3
mkdir -p build/stage1
export ANTT_CACHE_DIR=$PWD/build/stage1/antt-cache

echo "Stage 0"
build_antt --config profile.release.lto=false --config profile.release.codegen-units=16
generate_sources
bootstrap/mounts/generate.sh

echo "Stage 1"
compile "$given" build/stage1 compiler/cli/bootstrap
link "$given" build/stage1 bootstrap

echo "The compiler for macOS"
python3 -B bootstrap/macos/build_rattle.py cross build/stage1/bootstrap ../build/stage3 -j "$(nproc)"

echo "The proofs of the Stage 0 backend for macOS"
antt check bootstrap/macos/src
