#!/bin/bash
# Copyright 2026 Anthropic PBC
# SPDX-License-Identifier: Apache-2.0

# check.sh README SCRIPT...: each limit that the README lists has a case, and that still fails.
#
# A case starts with two comments. "Limit:" has the first sentence of its line in the README, and
# "Error:" has words from its error. Any other error fails the test. A third, "Wrong:", says why a
# program must never prove.
#
# Each script is a .dev script for a crate that proofs don't support yet. The compiler refuses it,
# so the script is expected to exit with status 1 after printing its errors. Any other status fails
# the test, even if the log has the expected errors.
set -eu
readme=$1
shift

pids=()
scripts=()
logs=()
if [ "$#" -gt 0 ]; then
  for script in "$@"; do
    state=$TEST_TMPDIR/$(basename "$script")
    log=$state.log
    RATTLE_DEV_STATE="$state" "./$script" > "$log" 2>&1 &
    pids+=("$!")
    scripts+=("$script")
    logs+=("$log")
  done
fi

failed=0
if [ "${#pids[@]}" -gt 0 ]; then
  for i in "${!pids[@]}"; do
    status=0
    wait "${pids[$i]}" || status=$?
    if [ "$status" -ne 1 ]; then
      echo "error: ${scripts[$i]} exited with status $status, expected 1; log: ${logs[$i]}" >&2
      cat "${logs[$i]}" >&2
      failed=1
    fi
  done
fi

here=$(dirname "$readme")/tests/unsupported
if ! awk -f "$here/compare.awk" "$readme" "$here"/*/src/*.rt "$TEST_TMPDIR"/*.log; then
  failed=1
fi
[ "$failed" -eq 0 ]
