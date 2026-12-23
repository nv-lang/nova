#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Freeze the inputs once. Never reuse receipts from another invocation.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
pilot=${1:?pilot}
plan=${2:?trusted plan directory}
root=${3:?new absolute directory in session scratch}
export PILOT_REPO=$(git rev-parse --show-toplevel)
export PILOT_BASE=$(git rev-parse --verify HEAD)
export PILOT_ROOT=$root
: "${PILOT_PROJECT:?bb project id required}"
[[ $root == /* && -x $plan/accept && -x $pilot ]]
mkdir "$root"
mkdir "$root/plan"
cp "$plan/accept" "$root/plan/"
printf '%s\n' "$PILOT_BASE" > "$root/base"
shopt -s nullglob
jobs=("$plan"/*.task)
export PILOT_COUNT=${#jobs[@]}
for ((i=1; i<=PILOT_COUNT; i++)); do
    [[ -s $plan/$i.task && -s $plan/$i.paths ]]
    cp "$plan/$i.task" "$plan/$i.paths" "$root/plan/"
    while IFS= read -r path || [[ -n $path ]]; do
        [[ $path =~ ^[a-zA-Z0-9_][a-zA-Z0-9_./-]*$ && $path != *..* && $path != */.git/* ]]
    done < "$plan/$i.paths"
done
"$pilot" --cycle "$here/machines/cycle.alula.md" "$here/registry/cycle.md" "$PILOT_COUNT" "$here/worker.sh" |
    tee "$root/decision"
