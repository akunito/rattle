#!/usr/bin/env bash
# unit.sh COMPILER CRATE...: builds each crate with its tests and runs them, each in a process of its own.
set -eo pipefail
cd "$(dirname "$0")/../../.."
source bootstrap/steps.sh
compiler=$(realpath "$1"); shift
built=$PWD/build/unit; mkdir -p "$built"
libs=core,os,access,heap,global,alloc,std
status=0
for crate; do
  n=$(name "$crate"); own=$built/tests-$n; mkdir -p "$own/harness"
  compile "$compiler" "$built" "$crate" > "$own/log" 2>&1 || { tail -40 "$own/log"; echo "FAIL $n does not build"; status=1; continue; }
  below=(); objects=()
  for it in $(crates "$crate" | sed '$d'); do
    it=$built/$(name "$it"); objects+=("$it.object")
  done
  for it in $(dependencies "$crate"); do
    it=$built/$(name "$it"); below+=(--interface "$it.interface" --codegen-interface "$it.codegen-interface")
  done
  std=(); for it in ${libs//,/ }; do std+=(--interface "$built/$it.interface" --codegen-interface "$built/$it.codegen-interface"); done
  make() { # NAME ROOT WORD...
    local crate_name=$1 root=$2 kind extra; shift 2
    for kind in interface codegen-interface object; do
      extra=(); [ $kind = object ] && extra=(--baseline)
      "$compiler" $kind --library-crates $libs --crate-name "$crate_name" --output "$own/$crate_name.$kind" "${extra[@]}" "$@" "$root"
    done
  }
  cp bazel/harness/plain.rt bazel/harness/protocol.rt "$own/harness/"
  if ! { make "$n" "$(root "$crate")" --tests "${below[@]}" &&
    "$compiler" test-list --tests --library-crates $libs --crate-name "$n" --output "$own/$n.tests" "${below[@]}" "$(root "$crate")" &&
    make unit_harness "$own/harness/plain.rt" "${std[@]}" --interface "$own/$n.interface" --codegen-interface "$own/$n.codegen-interface" &&
    "$compiler" link --unproved --library-crates $libs --crate-name unit_harness --output "$own/run" "$own"/*.object "${objects[@]}"; } > "$own/log" 2>&1; then
    tail -40 "$own/log"; echo "FAIL $n: its tests do not build"; status=1; continue
  fi
  total=0
  while read -r id test; do
    total=$((total + 1)); code=0
    timeout 600 "$own/run" "$id" > "$own/out" 2>&1 || code=$?
    [ $code = 50 ] || { echo "FAIL $n $test (exit $code)"; tail -20 "$own/out"; status=1; }
  done < "$own/$n.tests"
  echo "$n: $total tests ran"; [ $total -gt 0 ] || status=1
done
exit $status
