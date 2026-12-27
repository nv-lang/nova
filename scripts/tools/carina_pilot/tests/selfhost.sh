#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# No compiler. Substitute only the physical operations, leaving decisions intact.
set -eu
pilot=$(realpath "$1")
here=$(cd "$(dirname "$0")/.." && pwd)
root=$2
mkdir "$root" "$root/prepared"
tree=1111111111111111111111111111111111111111
echo "$tree" >"$root/prepared/tree.id"
echo Build >"$root/build.action"
printf '%064d\n' 0 >"$root/build.inputs"
printf 'input/decision\tReadyForIntegrator\ninput/candidate\t%s\ninput/reviewed\t%s\ninput/inputs\t%064d\ncomplete\t1\n' "$tree" "$tree" 0 >"$root/build.facts"
printf '%064d  %s/prepared/%s\n' 0 "$root" seed.tgz 0 "$root" source/novac/src/main.nv 0 "$root" source/std/nova.toml >"$root/build.manifest"
check() {
    local rc=0
    sed -E "s/build_step\\(\"run\"\\)/$2/g;s/build_step\\(\"early\"\\)/$3/g;s/build_step\\(\"late\"\\)/$4/g;s/build_step\\(\"$5\"\\)/1/g;s/build_step\\(\"[a-z]+\"\\)/0/g" "$here/machines/selfhost.alula.md" >"$root/machine"
    "$pilot" --selfhost "$root/machine" "$here/registry/selfhost.md" "$root" >"$root/result" || rc=$?
    grep -Fxq $'next\t'"$1" "$root/result"
    if [[ $1 == ReadyForPackages ]]; then
        test "$rc" = 0
        grep -Fxq $'generation\t'"$6" "$root/result"
    else test "$rc" = 2; fi
}
check ReadyForPackages 0 0 2 none 2
check ReadyForPackages 0 1 0 none 3
check Hold 0 1 1 none
check Hold 0 2 0 none
check BuildFailed 1 0 0 none
check Hold 256 0 0 none
for step in manifest claim receipt smoke; do check Hold 0 0 0 "$step"; done
echo Reuse >"$root/build.action"
check Hold 0 0 0 none
echo Build >"$root/build.action"
echo different >"$root/prepared/tree.id"
check Hold 0 0 0 none
echo 'PASS selfhost admission, two fixed points, failure, timeout, missing evidence and drift'
# Exercise the real bindings. A changed input must fail before claiming a slot.
echo "$tree" >"$root/prepared/tree.id"
mkdir -p "$root/prepared/source/novac/src" "$root/prepared/source/std"
files=("$root/prepared/seed.tgz" "$root/prepared/source/novac/src/main.nv" "$root/prepared/source/std/nova.toml")
touch "${files[@]}"
sha256sum "${files[@]}" >"$root/build.manifest"
sha256sum <"$root/build.manifest" | cut -d' ' -f1 >"$root/build.inputs"
sed -i "s/^input\\/inputs.*/input\\/inputs\\t$(cat "$root/build.inputs")/" "$root/build.facts"
refuse() {
    local rc=0
    "$pilot" --selfhost "$here/machines/selfhost.alula.md" "$here/registry/selfhost.md" "$root" >"$root/result" || rc=$?
    test "$rc" = 2
    grep -Fxq $'next\tHold' "$root/result"
    test ! -e "$root/bootstrap"
}
echo changed >"${files[0]}"
refuse
test ! -e "$root/build.claim"
: >"${files[0]}"
mkdir "$root/build.claim"
refuse
grep -Fq 'Не удалось занять' "$root/result"
echo 'PASS manifest mismatch before launch and duplicate claim'
# The bootstrap rejects a synthetic archive before extraction or linking.
repo="$root/prepared/source"
mkdir -p "$repo/compiler-codegen/nova_rt/gc/extra" "$repo/compiler-codegen/nova_rt/libuv/include"
touch "$repo/compiler-codegen/nova_rt/gc/extra/gc.c" "$repo/compiler-codegen/nova_rt/libuv/include/uv.h"
rc=0
"$pilot" --bootstrap "$repo" "${files[0]}" "$root/bootstrap" >"$root/result" 2>&1 || rc=$?
test "$rc" = 1
grep -Fxq 'Expected the official Carina 0.2.4 linux-x86_64 archive' "$root/result"
test ! -e "$root/bootstrap"
echo 'PASS unpinned bootstrap archive refused before extraction'
rmdir "$root/build.claim"
rc=0
"$pilot" --selfhost "$here/machines/selfhost.alula.md" "$here/registry/selfhost.md" "$root" >"$root/result" 2>&1 || rc=$?
test "$rc" = 2
grep -Fxq $'next\tBuildFailed' "$root/result"
grep -Fxq 'Expected the official Carina 0.2.4 linux-x86_64 archive' "$root/result"
test ! -e "$root/bootstrap"
echo 'PASS selfhost launches the Nova bootstrap and reports its refusal'
