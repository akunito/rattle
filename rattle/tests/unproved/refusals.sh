#!/bin/bash
# Copyright 2026 Anthropic PBC
# SPDX-License-Identifier: Apache-2.0

# Checks that no step but the verdict writes an executable, unless it is given --unproved.
set -euo pipefail

rattle=$(realpath -s "$RATTLE")
core=$(realpath -s "$(dirname "$0")/../../library/core/src/lib.rt")
mkdir -p "$1"
cd "$1"

# step STEP CRATE ARGUMENT...
step() {
    "$rattle" "$1" --crate-name "$2" --library-crates core --output "$2.$1" "${@:3}"
}

# refuses MESSAGE STEP ARGUMENT...
refuses() {
    ! step "$2" app "${@:3}" 2> errors && grep -qF "$1" errors || { echo "$2 should say: $1"; cat errors; exit 1; }
    [[ ! -e app.$2 ]]
}

# needs_flag STEP ARGUMENT...
needs_flag() {
    refuses 'needs `--unproved`' "$@"
    step "$1" app --unproved "${@:2}"
    [[ -x app.$1 ]]
}

echo 'fn main() -> u8 { 7 }' > app.rt
step interface core "$core"
step codegen-interface core "$core"
step object core --baseline "$core"
step object app --baseline --interface core.interface --codegen-interface core.codegen-interface app.rt

needs_flag build "core=$core" app=app.rt,core
needs_flag link {core,app}.object

# Only the build says which crates are the library's.
echo '#[lang = "prelude"] mod prelude {}' > prelude.rt
refuses 'only a crate in `--library-crates`' interface prelude.rt
rm app.build
for name in core os access heap global alloc std; do
    refuses 'only a crate in `--library-crates`' build --unproved --library-crates other "$name=app.rt" app=app.rt,$name
    refuses 'only a crate in `--library-crates`' interface --library-crates other --crate-name $name app.rt
done

# The flag can't skip a verdict.
refuses 'takes `--unproved`' verdict --unproved

# No verdict rests on what an earlier build left in memory.
refuses 'needs `--unproved`' build --incremental
refuses 'takes `--incremental`' verdict --incremental

# The usage is no error, if it is asked for.
"$rattle" --help 2> errors | grep -q '^usage'
[[ ! -s errors ]]

# `--print` answers a question about the compiler, and runs no step.
says() {
    diff - <("$rattle" --print "$@" 2>&1)
}
says target-list << 'END'
x86_64-linux
x86_64-windows
arm64-macos
aarch64-linux
END
says compiler-path <<< "$(realpath "$rattle")"
says cfg --crate-name app --feature app/fast --feature other/slow --no-debug-assertions app --tests << 'END'
feature="fast"
panic="abort"
target_abi=""
target_arch="x86_64"
target_endian="little"
target_env=""
target_family="unix"
target_has_atomic="16"
target_has_atomic="32"
target_has_atomic="64"
target_has_atomic="8"
target_has_atomic="ptr"
target_os="linux"
target_pointer_width="64"
target_vendor="unknown"
test
unix
END
"$rattle" --print cfg | grep -qx debug_assertions
says cfg --target x86_64-windows --no-debug-assertions app --crate-name app << 'END'
panic="abort"
target_abi=""
target_arch="x86_64"
target_endian="little"
target_env=""
target_family="windows"
target_has_atomic="16"
target_has_atomic="32"
target_has_atomic="64"
target_has_atomic="8"
target_has_atomic="ptr"
target_os="windows"
target_pointer_width="64"
target_vendor="pc"
windows
END
says cfg --target windows <<< "error: unknown target \`windows\`"
says sysroot <<< "error: \`--print\` takes \`target-list\`, \`cfg\` or \`compiler-path\`, and not \`sysroot\`"
says target-list --tests <<< "error: this \`--print\` doesn't take \`--tests\`"
says cfg --feature app/fast <<< "error: this option names a crate, so it needs \`--crate-name\`"
for name in $("$rattle" --print target-list); do
    "$rattle" interface --target "$name" --crate-name core --library-crates core --output "$name.interface" "$core"
done

# An option that would do nothing is refused.
for option in --sliced '--axiom Prim.Axiom.lem' '--interface core.interface' '--antt Lib.antt=x'; do
    refuses "doesn't take" build --unproved $option "core=$core" app=app.rt,core
done
for option in '--feature ap/x' '--env ap/X=1' '--no-debug-assertions ap' '--edition ap/2021'; do
    refuses "isn't a crate of this build" build --unproved $option "core=$core" app=app.rt,core
done
refuses "expected CRATE/YEAR" build --unproved --edition app/2016 "core=$core" app=app.rt,core

# Before 2024 the guard outlasts the variable that it borrows.
cat > late.rs << 'END'
struct Guard<'a>(&'a u8);
impl Drop for Guard<'_> {
    fn drop(&mut self) {}
}
fn main() -> u8 {
    let variable = 7;
    *Guard(&variable).0
}
END
refuses "doesn't live long enough" build --unproved --edition app/2021 "core=$core" app=late.rs,core
step build late --unproved --edition late/2024 "core=$core" late=late.rs,core

for name in '' _ 1a self crate super extern; do
    refuses 'crate' build --unproved "core=$core" "$name=app.rt,core" app=app.rt,core
done

# An output that names another file of the step is left alone.
cp core.codegen-interface core.rtc
refuses 'would overwrite' interface --codegen-interface core.rtc --codegen-output core.rtc app.rt
refuses 'would overwrite' logic --logic-hashes core.rtc --output core.rtc
refuses 'both outputs' interface --codegen-output core.rtc --output core.rtc app.rt
refuses 'both outputs' bodies --export-output app.rtg --output app.rtg app.rt
refuses 'would overwrite' bodies --interface app.rtg --export-output app.rtg app.rt
rm app.object
refuses 'would overwrite' object -O3 --profile core.rtc --output core.rtc app.rt
cmp core.rtc core.codegen-interface

# The first crate with an error is the one that is reported, on any number of threads.
echo 'pub fn f() -> u8 { in_a_body }' > a.rt
echo 'pub fn g() -> InAnInterface { 2 }' > b.rt
echo 'mod missing;' > c.rt
for threads in 1 4; do
    refuses 'in_a_body' build --unproved --threads $threads "core=$core" a=a.rt,core b=b.rt,core c=c.rt,core app=app.rt,core,a,b,c
    refuses 'InAnInterface' build --unproved --threads $threads "core=$core" b=b.rt,core c=c.rt,core a=a.rt,core app=app.rt,core,a,b,c
done

# Names that are not spelled alike still name the same file.
refuses 'would overwrite' object -O3 --profile ./core.rtc --output core.rtc app.rt
refuses 'would overwrite' object -O3 --profile "$PWD/core.rtc" --output core.rtc app.rt
refuses 'would overwrite' object -O3 --profile core.rtc --output ./core.rtc app.rt
ln -s core.rtc link.rtc
refuses 'would overwrite' object -O3 --profile core.rtc --output link.rtc app.rt
ln core.rtc hard.rtc
refuses 'would overwrite' object -O3 --profile core.rtc --output hard.rtc app.rt
refuses 'would overwrite' object -O3 --profile ./missing.rtc --output missing.rtc app.rt
mkdir folder
ln -s folder linked
refuses 'would overwrite' object -O3 --profile folder/missing.rtc --output linked/missing.rtc app.rt
refuses 'both outputs' interface --codegen-output ./both.rtc --output both.rtc app.rt
cmp core.rtc core.codegen-interface
[[ $(cat link.rtc) == "$(cat core.codegen-interface)" ]]
[[ $(cat hard.rtc) == "$(cat core.codegen-interface)" ]]

# An image and an output with different spellings are one file too.
mkdir -p build
echo kept > build/rattle
if "$rattle" link --unproved --crate-name app --library-crates core --image ./build/rattle --output build/rattle 2> errors; then
    echo 'link should have refused to overwrite its image'
    exit 1
fi
grep -qF 'writing build/rattle would overwrite an input' errors
[[ $(cat build/rattle) == kept ]]

# So are a crate's root in `build` and an output that is a link to it.
ln app.rt root
refuses 'would overwrite' build --unproved --output root "core=$core" app=app.rt,core
cmp app.rt root

# A verdict's list of axioms is an output. An executable with no verdict doesn't keep an old one, and any other step
# leaves such a file alone.
echo kept > foo.axioms
if "$rattle" verdict --crate-name app --library-crates core --output foo --image foo.axioms app.rt 2> errors; then
    echo 'verdict should have refused to overwrite its axiom list'
    exit 1
fi
grep -qF 'writing foo.axioms would overwrite an input' errors
[[ $(cat foo.axioms) == kept ]]
echo kept > app.interface.axioms
step interface app --interface core.interface --codegen-interface core.codegen-interface app.rt
[[ $(cat app.interface.axioms) == kept ]]

echo stale > app.build.axioms
step build app --unproved "core=$core" app=app.rt,core
[[ ! -e app.build.axioms ]]
rm app.build

# A partial executable has a unique name, so a file at the old fixed name is left alone.
"$rattle" build --unproved --crate-name app --library-crates core --output app "core=$core" app=app.rt,core
echo kept > app.partial
# The incremental loop builds once before reading input, and once per line.
printf '\n' | "$rattle" build --unproved --incremental --crate-name app --library-crates core --output app \
    "core=$core" app=app.rt,core > incremental.out 2> errors
[[ $(grep -c '^ok$' incremental.out) == 2 ]]
[[ $(cat app.partial) == kept ]]
[[ -x app ]]

# A session whose last build fails leaves neither the old executable nor the name that it had meanwhile.
echo 'fn main() -> u8 { 7 }' > again.rt
mkfifo requests answers
"$rattle" build --unproved --incremental --crate-name again --library-crates core --output again \
    "core=$core" again=again.rt,core < requests > answers 2> errors &
session=$!
exec 3> requests 4< answers
read -r answer <&4
[[ $answer == ok && -x again ]]
echo 'fn main() -> u8 { in_a_body }' > again.rt
echo >&3
read -r answer <&4
[[ $answer == failed ]]
exec 3>&-
if wait "$session"; then
    echo 'the session should have failed'
    exit 1
fi
exec 4<&-
[[ ! -e again ]]
[[ -z $(compgen -G 'again.*.partial') ]]
