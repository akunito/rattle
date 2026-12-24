#!/usr/bin/env bash
# same.sh GIVEN BEFORE AFTER OUT: the two checkouts' compilers make the same files for Linux of AFTER's sources. GIVEN builds both.
set -eo pipefail
given=$(realpath "$1"); before=$(realpath "$2"); after=$(realpath "$3"); out=$(realpath -m "$4")
mkdir -p "$out"/{before,after}
( cd "$after/rattle"; source bootstrap/steps.sh; export ANTT_CACHE_DIR=$PWD/build/antt-cache
  build_antt --config profile.release.lto=false --config profile.release.codegen-units=16; generate_sources ) > "$out/antt.log" 2>&1 || { tail -30 "$out/antt.log"; exit 1; }
# Each file that a compiler writes names the sources of that compiler. Here both name the same.
( cd "$before/rattle"; mkdir -p build/cargo/release; cp "$after/rattle/build/cargo/release/antt" build/cargo/release/; source bootstrap/steps.sh
  export ANTT_CACHE_DIR=$PWD/build/antt-cache; generate_sources; cp "$after/rattle/build/compiler/cli/source-hash/src/lib.rt" build/compiler/cli/source-hash/src/lib.rt ) > "$out/antt.log" 2>&1 || { tail -30 "$out/antt.log"; exit 1; }
for which in before after; do
  ( cd "${!which}/rattle"; source bootstrap/steps.sh; mkdir -p "$out/$which/compiler"
    compile "$given" "$out/$which/compiler" compiler/cli/bootstrap; link "$given" "$out/$which/compiler" bootstrap
    # The bootstrap compiler has only the baseline generator, so this is the second stage of ../../bootstrap.sh.
    bootstrap/mounts/generate.sh; mkdir -p build/stage2; compile_with_prover "$out/$which/compiler/bootstrap" build/stage2; build_image
    link "$out/$which/compiler/bootstrap" build/stage2 rattle --image $image ) > "$out/$which.log" 2>&1 || { tail -40 "$out/$which.log"; exit 1; }
done
cd "$after/rattle"; source bootstrap/steps.sh
for which in before after; do
  compiler=$out/$which/compiler/bootstrap; full=${!which}/rattle/build/stage2/rattle
  # All crates of the compiler by the baseline generator, linked.
  mkdir -p "$out/$which"/{baseline,default,O3}
  compile "$compiler" "$out/$which/baseline" compiler/cli/bootstrap > /dev/null; link "$compiler" "$out/$which/baseline" bootstrap
  # The library by the two others.
  for level in default O3; do
    compile "$full" "$out/$which/$level" library/std bodies > /dev/null
    option=(); [ $level = O3 ] && option=(-O3)
    for crate in $(crates library/std); do optimize_crate "$full" "$out/$which/$level" "$crate" "${option[@]}"; done
  done
done
status=0
for level in baseline default O3; do
  count=0; bytes=0
  for file in "$out/before/$level"/*; do
    cmp "$file" "$out/after/$level/$(basename "$file")" || status=1
    count=$((count + 1)); bytes=$((bytes + $(stat -c %s "$file")))
  done
  [ "$(ls "$out/after/$level" | wc -l)" = $count ] || { echo "FAIL: other files"; status=1; }
  echo "$level: $count files of $bytes bytes compared (objects: $(ls "$out/before/$level" | grep -c 'object$')), status $status"
done
cmp "$out/before/compiler/bootstrap" "$out/after/compiler/bootstrap" > /dev/null && { echo "FAIL: both compilers are the same, so this compares nothing"; status=1; }
exit $status
