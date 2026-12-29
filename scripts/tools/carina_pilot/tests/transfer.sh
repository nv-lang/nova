#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Two confirmed sends, one blocked batch. No BB calls, including on replay.
set -euo pipefail
pilot=$(realpath "${1:?pilot}")
here=${pilot%/target/pilot}
mkdir -m 700 "${2:?fresh scratch}"
cd "$2"
export PATH="$PWD:$PATH" PILOT_WORKER_PROFILE=zcode-mikko-glm54-low
printf '#!/bin/sh\ntouch "%s/contact"\nexit 1\n' "$PWD" >bb
chmod +x bb
git init -q
echo seed >fixture
git add -- fixture
echo 'Seed isolated transfer test' >message
git commit -qs -F "$PWD/message" --only -- fixture
owner=thr_example
home=$PWD/store
pointer=$home/$owner.series
old=$home/series.old
batch=$home/managed.batch
plan=$batch/run/plan
review=$batch/run/wave-1/task-1/try-1
mkdir -p "$old/send-first" "$old/send-managed.first" "$home/managed.first" "$review" "$plan" "$home/series.probe"
echo "$old" >"$pointer"
echo "$PWD" >"$old/repository"
echo "$owner" >"$old/owner"
echo "$owner" >"$batch/focus.owner"
echo "$home/managed.first" >"$old/send-first/target"
echo "$old" >"$home/managed.first/sent"
echo "$batch" >"$old/send-managed.first/target"
echo "$batch" >"$old/current"
echo "$old" >"$batch/sent"
printf 'observed\t1\nfailed\t0\nstop\t0\nnext\tWait\n' >"$old/result"
printf 'total\t1\nwave\t1\nstatus\t14\nnext\tReviewBlocked\n' >"$batch/run/decision"
git rev-parse HEAD >"$batch/base"
cp "$batch/base" "$batch/run/base"
cp "$batch/base" "$plan/base"
echo L113 >"$batch/focus.key"
cp "$batch/focus.key" "$plan/focus"
echo patch >"$plan/1.patch"
cp "$plan/1.patch" "$batch/pending.patch"
(cd "$plan"; sha256sum base focus 1.patch >manifest)
echo true >"$review/reviewer.verified"
echo "REVISE $(sha256sum <"$plan/1.patch" | cut -d' ' -f1)" >"$review/reviewer.report"
args=("$home" "$owner" "$old")
reject() {
    local rc=0
    "$@" >error 2>&1 || rc=$?
    test "$rc" = 2
    test "$(cat "$pointer")" = "$old"
}
reject "$pilot" --transfer-held "${args[@]}"
rc=0
flock -n "$home/managed.lock" "$pilot" --transfer "${args[@]}" || rc=$?
test "$rc" = 73
for mark in stop accepted sending build.action; do
    touch "$batch/$mark"
    reject "$pilot" --transfer "${args[@]}"
    unlink "$batch/$mark"
done
mkdir "$old/send-managed.batch"
reject "$pilot" --transfer "${args[@]}"
rmdir "$old/send-managed.batch"
for file in "$batch/pending.patch" "$old/owner" "$home/managed.first/sent" "$plan/manifest"; do
    cp "$file" saved
    echo changed >"$file"
    reject "$pilot" --transfer "${args[@]}"
    mv saved "$file"
done
"$pilot" --inspect-transfer "${args[@]}" | grep -Fx Transfer
test "$(cat "$pointer")" = "$old"
new=$("$pilot" --transfer "${args[@]}")
test "$new" != "$old"
test "$new" = "$(cat "$pointer")"
test "$new" = "$("$pilot" --transfer "${args[@]}")"
cmp "$old/current" "$new/current"
cmp "$new/predecessor" "$batch/sent"
export PILOT_SERIES_EXECUTOR
PILOT_SERIES_EXECUTOR=$(cat "$new/executor.pin")
boot() {
    "$pilot" --storage "$here/machines/boot.alula.md" "$here/registry/series.md" "$home" "$owner" "$home/series.probe" "$PWD"
}
boot | grep -Fx $'next\tAttach'
mkdir "$old/send-managed.batch"
if boot >error; then exit 1; fi
rmdir "$old/send-managed.batch"
echo changed >"$new/evidence"
if boot >error; then exit 1; fi
test ! -e contact
test ! -e "$batch/accepted"
test ! -e "$batch/stop"
echo 'PASS transfer, exclusive lock, damaged evidence, reserved sends, replay and attach'
