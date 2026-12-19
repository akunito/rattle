#!/bin/bash
# Copyright 2026 Anthropic PBC
# SPDX-License-Identifier: Apache-2.0

# check_status_test.sh: check.sh must collect every case script's exit status. A script that prints
# the expected error and then exits with an unexpected status (or succeeds) must fail the harness.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TEST_TMPDIR:-${TMPDIR:-/tmp}}/check_status_test.XXXXXX")
trap 'rm -rf "$work"' EXIT

readme=$work/readme/README.md
unsupported=$work/readme/tests/unsupported
case_dir=$unsupported/case
mkdir -p "$case_dir/src"
cp "$here/compare.awk" "$unsupported/compare.awk"

cat > "$readme" <<'EOF'
# Test

## What is unsupported

- A fake limit.
EOF

cat > "$case_dir/src/lib.rt" <<'EOF'
// Limit: A fake limit.
// Error: fake refusal
pub fn case() {}
EOF

# write_case STATUS: a case script that prints the expected error and exits with STATUS.
write_case() {
  cat > "$work/case.sh" <<EOF
#!/bin/bash
printf 'error: fake refusal\\n --> %s:1:1\\n' "$case_dir/src/lib.rt"
exit $1
EOF
  chmod +x "$work/case.sh"
}

run_check() {
  rm -rf "$work/tmp"
  mkdir -p "$work/tmp"
  (cd "$work" && TEST_TMPDIR="$work/tmp" bash "$here/check.sh" "$readme" case.sh) \
    > "$work/out" 2>&1
}

# An expected refusal (status 1) with the expected error in its log passes.
write_case 1
if ! run_check; then
  cat "$work/out"
  echo "check.sh rejected an expected refusal" >&2
  exit 1
fi

# Printing the expected error and then failing with another status must fail, and name the case.
write_case 7
if run_check; then
  cat "$work/out"
  echo "check.sh ignored a case script that exited with status 7" >&2
  exit 1
fi
grep -q 'case.sh' "$work/out"
grep -q 'status 7' "$work/out"

# Printing the expected error and then exiting successfully must also fail.
write_case 0
if run_check; then
  cat "$work/out"
  echo "check.sh ignored a case script that exited with status 0" >&2
  exit 1
fi
