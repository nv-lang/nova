#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Local acceptance only. Never contacts a network remote.
p=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${1:?pilot}")
d=${2:?scratch directory}
set -euo pipefail
r=$(mktemp -d "$d/isolated.XXXXXXXX")
cd "$r"
git init -q -b bb/trial
echo a >a;echo b >b
git add -- a b
echo 'test: initialize a private checkpoint fixture' >"$r/msg"
git -C "$PWD" commit -s -F "$r/msg" --only -- a b
cli=("$pilot" --checkpoint "$p/machines/checkpoint.alula.md" "$p/registry/checkpoint.md")
before=$(git rev-parse HEAD)
echo 1 >>a;echo unrelated >>b;git add -- b
echo 'test: isolate one path' >"$r/msg"
"${cli[@]}" local bb/trial "$before" "$r/msg" a >log || { cat log;exit 1; }
grep Saved log
git log -1 --format=%B|grep Signed-off-by
test "$(git diff --cached --name-only)" = b
if "${cli[@]}" save bb/trial "$before" "$r/msg" a;then exit 1;fi
if "${cli[@]}" retry bb/foreign "$(git rev-parse HEAD)";then exit 1;fi
echo 2 >>a
"${cli[@]}" save bb/trial "$(git rev-parse HEAD)" "$r/msg" a >log || { cat log;exit 1; }
grep NoOrigin log
git init -q --bare "$r/upstream"
git remote add origin "$r/upstream"
"${cli[@]}" retry bb/trial "$(git rev-parse HEAD)" |grep Pushed
echo 3 >>a
"${cli[@]}" save bb/trial "$(git rev-parse HEAD)" "$r/msg" a |grep Pushed
test "$(git rev-parse HEAD)" = "$(git --git-dir=upstream rev-parse refs/heads/bb/trial)"
test "$(git diff --cached --name-only)" = b
test -z "$(git --git-dir=upstream tag)"
echo OK
# A failed update preserves the local commit. A retry sends that same SHA.
echo 4 >>a
git remote set-url origin "$r/not-there"
if "${cli[@]}" save bb/trial "$(git rev-parse HEAD)" "$r/msg" a >log;then exit 1;fi
grep CheckRemote log
saved=$(git rev-parse HEAD)
git remote set-url origin "$r/upstream"
"${cli[@]}" retry bb/trial "$saved" |grep Pushed
test "$saved" = "$(git rev-parse HEAD)"
test "$saved" = "$(git --git-dir=upstream rev-parse refs/heads/bb/trial)"
mkdir -p scripts/tools/carina_pilot
ln -s unrelated scripts/tools/carina_pilot/go
git add -- scripts/tools/carina_pilot/go
for invalid in scripts scripts/tools/carina_pilot/go absent; do
    if "${cli[@]}" local bb/trial "$saved" "$r/msg" "$invalid"; then exit 1; fi
    test "$saved" = "$(git rev-parse HEAD)"
done
ln -sfn target/pilot scripts/tools/carina_pilot/go
rm -- a
"${cli[@]}" local bb/trial "$saved" "$r/msg" scripts/tools/carina_pilot/go a | grep Saved
test "$(git show HEAD:scripts/tools/carina_pilot/go)" = target/pilot
test -z "$(git ls-tree HEAD -- a)"
test "$(git diff --cached --name-only)" = b
echo 'PASS explicit deletion and native launcher'
