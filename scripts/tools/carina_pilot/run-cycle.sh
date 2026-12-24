#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Freeze the inputs once. Never reuse receipts from another invocation.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
source "$here/read-bb.sh"
pilot=${1:?pilot}
export PILOT_BIN=$(realpath "$pilot")
plan=${2:?trusted plan directory}
root=${3:?new absolute directory in session scratch}
export PILOT_REPO=$(git rev-parse --show-toplevel)
PILOT_BASE=$(git rev-parse --verify HEAD)
export PILOT_BASE
export PILOT_ROOT=$root
: "${PILOT_PROJECT:?bb project id required}"
[[ $root == /* && -x $plan/accept && -x $pilot ]]
batch=$(dirname "$root")
revisions=()
if [[ -f $batch/focus.owner ]]; then
    owner=$(<"$batch/focus.owner")
    [[ $owner =~ ^thr_[a-z0-9]+$ && -s $plan/focus ]] || exit 2
    key=$(<"$plan/focus")
    [[ $key =~ ^L[0-9]{3}$ ]] || exit 2
    focus_path=$(awk -F '\t' -v k="$key" '$1==k { print $2 }' "$here/../carina-examples-118.tsv")
    [[ -n $focus_path ]] || exit 2
    if [[ -f $batch/focus.required && $(<"$batch/focus.required") != "$key" ]]; then
        echo "Pilot: закреплён другой пример $(<"$batch/focus.required")" >&2
        exit 2
    fi
fi
mkdir "$root"
mkdir "$root/plan"
cp "$plan/accept" "$root/plan/"
printf '%s\n' "$PILOT_BASE" > "$root/base"
shopt -s nullglob
# Human context in progress only: operator text, made harmless before it is frozen.
# One line in, one bounded line out; never part of events, decision or the Alula protocol.
export LC_ALL=C.UTF-8
[[ $(locale charmap) == UTF-8 ]]
# 1: the limit in characters; bash substringing under C.UTF-8 never splits a multibyte character.
safe() {
    local line count=0 limit=${1:-200}
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        line=${line//[[:cntrl:]]/ }
        line=${line//[$'\u200b'-$'\u200f'$'\u202a'-$'\u202e'$'\u2066'-$'\u2069'$'\ufeff']/ }
        count=$((count + 1))
        # A service-looking header would be read as a stage record.
        [[ $count -le 40 && -n ${line//[[:space:]]/} && ! $line =~ ^[[:space:]]*\[[0-9]+/[0-9]+ ]] || continue
        printf '%s\n' "${line:0:limit}"
    done
}
jobs=("$plan"/*.task)
export PILOT_COUNT=${#jobs[@]}
for ((i=1; i<=PILOT_COUNT; i++)); do
    [[ -s $plan/$i.task && -s $plan/$i.paths ]]
    cp "$plan/$i.task" "$plan/$i.paths" "$root/plan/"
    IFS= read -r title < "$plan/$i.task" || [[ -n $title ]]
    printf '%s\n' "$title" | iconv -f UTF-8 -t UTF-8 >/dev/null ||
        { echo "plan/$i.task: first line is not UTF-8" >&2; exit 2; }
    printf '%s\n' "$title" | safe 120 > "$root/plan/$i.title"
    while IFS= read -r path || [[ -n $path ]]; do
        [[ $path =~ ^[a-zA-Z0-9_][a-zA-Z0-9_./-]*$ && $path != *..* && $path != */.git/* ]]
    done < "$plan/$i.paths"
done
if [[ -f $plan/overview ]]; then
    iconv -f UTF-8 -t UTF-8 "$plan/overview" > /dev/null ||
        { echo "plan/overview: not UTF-8" >&2; exit 2; }
    safe < "$plan/overview" > "$root/plan/overview"
fi
# No overview: no block at all.
if [[ -s $root/plan/overview ]]; then
    {
        echo '[plan] Контекст партии'
        while IFS= read -r line; do printf '  | %s\n' "$line"; done < "$root/plan/overview"
    } | pilot_log | tee -a "$root/progress" >&2
fi
if [[ -f $batch/focus.owner ]]; then
    revisions=("$(cat "$batch/base")" "$PILOT_BASE")
    printf '%s\n' "$key" > "$root/plan/focus"
    export PILOT_LEDGER="$(dirname "$batch")/$owner.focus"
    echo "Целевой пример $key — $focus_path" | pilot_log | tee -a "$root/progress" >&2
fi
machine=cycle runner=$here/worker.sh
if [[ -f $plan/verify-only ]]; then
    machine=verify runner=$root/plan/accept
fi
# Parse the exit together with the long-running pipeline. The working tree
# may change during review, so Bash must not read the file again afterwards.
{
    "$pilot" --cycle "$here/machines/$machine.alula.md" "$here/registry/cycle.md" "$PILOT_COUNT" "${revisions[@]}" "$runner" |
        tee "$root/decision"
    exit 0
}
