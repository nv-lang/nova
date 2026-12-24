#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Run from the repository root with a fresh scratch path and official 0.2.4 archives.
set -eu
pilot=$1
assets=$2
root=$3
tree=$4
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir "$root"
src=$assets/nova-carina-0.2.4-src.tar.gz
seed=$assets/nova-carina-0.2.4-linux-x86_64.tar.gz
run() {
    "$pilot" --prepare "$here/machines/archive.alula.md" "$here/registry/archive.md" "$@"
}
hold() {
    rc=0
    run "$@" >"$root/log" || rc=$?
    test "$rc" = 2
    grep -Fxq $'next\tHold' "$root/log"
}
hold "$(git rev-parse HEAD)" "$src" "$seed" "$root/commit"
test ! -e "$root/commit"
hold "$tree" "$seed" "$seed" "$root/wrong-source"
hold "$tree" "$src" "$src" "$root/wrong-seed"
test ! -e "$root/wrong-source/source"
test ! -e "$root/wrong-seed/source"
run "$tree" "$src" "$seed" "$root/ok" >"$root/prepared"
grep -Fxq $'next\tPrepared' "$root/prepared"
cmp "$seed" "$root/ok/seed.tgz"
git show "$tree:novac/src/main.nv" | cmp - "$root/ok/source/novac/src/main.nv"
hold "$tree" "$src" "$seed" "$root/ok"
cmp "$seed" "$root/ok/seed.tgz"
echo 'PASS reviewed tree, rejected commit, both digest mutations, exclusive reservation'
