#!/bin/bash
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0

# Checks what build writes with --diagnostic-format json. A strict reader parses each report, and each place that it
# names has to be that text in the source.
set -euo pipefail

rattle=$(realpath -s "$RATTLE")
core=$(realpath -s "$(dirname "$0")/../../library/core/src/lib.rt")
mkdir -p "$1"
cd "$1"

# build ARGUMENT...
build() {
    "$rattle" build --unproved --crate-name app --library-crates core --output app "core=$core" "$@"
}

cat > check.py << 'END'
"""check.py REPORT EXPRESSION: the expression holds of the report. In it, at(PLACE) is the source text there."""
import json, sys


def refuse(name):
    raise ValueError(name + " is not JSON")


def once(pairs):
    names = [name for name, _ in pairs]
    assert len(names) == len(set(names)), names
    return dict(pairs)


def at(place):
    with open(place["file"], "rb") as source:
        return source.read()[place["start_byte"]:place["end_byte"]].decode("utf-8")


with open(sys.argv[1], "rb") as file:
    text = file.read().decode("utf-8")
assert text.endswith("}\n") and text.count("\n") == 1, text
report = json.loads(text, parse_constant=refuse, object_pairs_hook=once)
assert list(report) == ["version", "error_count", "diagnostics"], report
assert report["version"] == 1, report
found = report["diagnostics"]
for it in found:
    assert list(it) == ["severity", "kind", "code", "message", "location", "macro_expansion"], it
    assert it["severity"] == "error" and it["message"], it
    assert it["code"] is None or it["code"], it
first = found[0] if found else None
if not eval("(" + sys.argv[2] + ")"):
    sys.exit(sys.argv[2] + " doesn't hold of " + text)
END

# reports EXPRESSION ARGUMENT...: the build fails, and the text form has the same first message.
reports() {
    local holds=$1
    shift
    if build --diagnostic-format json "$@" > report 2> errors; then echo "this should fail: $*"; exit 1; fi
    [[ $(grep -v '^note: ' errors) == 'error: the build failed, and its report says why' ]]
    python3 check.py report "$holds"
    [[ ! -e app ]]

    if build --diagnostic-format text "$@" > output 2> errors; then echo "this should fail: $*"; exit 1; fi
    [[ ! -s output ]]
    python3 - << 'END'
import json, re

first = json.load(open("report", encoding="utf-8"))["diagnostics"][0]
text = open("errors", encoding="utf-8").read()
head = "error[%s]: " % first["code"] if first["code"] else "error: "
start = re.search(r"^error", text, re.M).start()
assert text[start:].startswith(head + first["message"]), (first, text)
END
}

echo 'fn main() -> u8 { 7 }' > app.rt
build --diagnostic-format json app=app.rt,core > report 2> errors
python3 check.py report 'report["error_count"] == 0 and found == []'
[[ -x app ]]
rm app

# A place counts bytes and not characters.
echo '/* é, 語 */ fn main() -> u8 { not_there }' > wrong.rt
reports 'report["error_count"] == len(found) == 1 and first["kind"] == "resolve" and first["macro_expansion"] == []
    and first["location"]["file"] == "wrong.rt" and at(first["location"]) == "not_there"' app=wrong.rt,core

# What no source has wrong has no place.
nowhere='len(found) == 1 and first["kind"] == "build" and first["location"] is None and first["code"] is None'
reports "$nowhere and 'missing.rt' in first['message']" app=missing.rt,core
cp app.rt app
if build --diagnostic-format json app=app,core > report 2> errors; then exit 1; fi
python3 check.py report "$nowhere and 'would overwrite an input' in first['message']"
cmp app.rt app
rm app

# Names and sources may have what JSON escapes, and what it doesn't.
odd=$'odd "é" \\ \t\x01\x7f 語.rt'
cp wrong.rt "$odd"
reports 'first["location"]["file"] == "odd \"é\" \\ \t\x01\x7f 語.rt" and at(first["location"]) == "not_there"' \
    "app=$odd,core"
reports "$nowhere"' and "no \"é\" \\ \t\x01 語.rt" in first["message"]' "app="$'no "é" \\ \t\x01 語.rt',core

# An error in what a macro wrote has its place there, and that of the call.
cat > macros.rt << 'END'
macro_rules! wrong { () => { not_there } }
macro_rules! outer { () => { wrong!() } }
fn main() -> u8 { outer!() }
END
reports 'at(first["location"]).startswith("outer!") and at(first["macro_expansion"][0]) == "not_there"
    and any(at(it).startswith("wrong!") for it in first["macro_expansion"][1:])' app=macros.rt,core

# Like the text, a report has the first hundred errors and counts the rest.
{
    for number in {1..120}; do echo "fn f$number() -> u8 { missing_$number }"; done
    echo 'fn main() -> u8 { 7 }'
} > many.rt
reports 'report["error_count"] == 120 and len(found) == 100 and at(first["location"]) == "missing_1"' app=many.rt,core

# On any number of threads, the first crate with an error is the one in the report.
echo 'pub fn f() -> u8 { in_a_body }' > a.rt
echo 'pub fn g() -> InAnInterface { 2 }' > b.rt
echo 'mod missing;' > c.rt
for threads in 1 4; do
    reports 'at(first["location"]) == "in_a_body"' --threads $threads \
        a=a.rt,core b=b.rt,core c=c.rt,core app=app.rt,core,a,b,c
    reports 'at(first["location"]) == "InAnInterface"' --threads $threads \
        b=b.rt,core c=c.rt,core a=a.rt,core app=app.rt,core,a,b,c
done

# refuses MESSAGE STEP ARGUMENT...
refuses() {
    if "$rattle" "$2" --crate-name app --library-crates core --output app "${@:3}" > output 2> errors; then
        echo "$2 should say: $1"
        exit 1
    fi
    grep -qF -- "$1" errors
    [[ ! -s output ]]
}
single='only `build` takes `--diagnostic-format json`'
refuses "$single" interface --diagnostic-format json app.rt
refuses "$single" build --unproved --diagnostic-format json --incremental "core=$core" app=app.rt,core
refuses "$single" build --unproved --diagnostic-format json --watch "core=$core" app=app.rt,core
refuses 'takes `text` or `json`, and not `xml`' build --unproved --diagnostic-format xml "core=$core" app=app.rt,core
