#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Coordinator publishes a closed plan. Only the series supervisor may consume it.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
root=${2:?absolute batch directory}
[[ $root == /* && -d $root && ! -e $root/accepted && ! -e $root/stop ]]
cd "$(git rev-parse --show-toplevel)"
base=$(git rev-parse HEAD)
[[ $base == "$(<"$root/base")" ]]
plan=$root/architecture.ready
old=$root/run
if [[ -d $root/run-before-review ]]; then old=$root/run-before-review; fi
[[ $(<"$old/base") == "$base" ]]
decision=$(awk -F '\t' '$1=="next"{print $2}' "$old/decision")
[[ $decision == Replan || $decision == ReviewExhausted ]]
files=(1.task 1.paths 1.check 1.patch accept overview focus rationale base)
case $1 in
publish)
    [[ ! -e $plan && ! -e $root/run-before-review ]]
    tmp=$(mktemp -d "$root/architecture.XXXXXXXX")
    for f in "${files[@]}"; do
        [[ -s $3/$f && -f $3/$f && ! -L $3/$f ]]
        cp "$3/$f" "$tmp/"
    done
    [[ $(<"$tmp/base") == "$base" && -x $tmp/accept ]]
    cmp "$root/plan/focus" "$tmp/focus"
    bash -n "$tmp/1.check"
    # Reject the old implementation even if context or line numbers changed.
    identity() { git patch-id --stable < "$1" | cut -d' ' -f1; }
    current=$(identity "$tmp/1.patch")
    [[ $current =~ ^[0-9a-f]+$ ]]
    found=0
    for patch in "$old"/wave-*/task-*/try-*/change.patch; do
        [[ -s $patch ]] || continue
        [[ $current != "$(identity "$patch")" ]]
        found=1
    done
    ((found))
    (cd "$tmp"; sha256sum "${files[@]}" > manifest)
    mv -T "$tmp" "$plan"
    ;;
resume)
    exec 8>"$root/architecture.lock"
    flock -n 8 || exit 1
    [[ -d $plan && ! -L $plan ]]
    (cd "$plan"; sha256sum "${files[@]}" | cmp - manifest)
    [[ $(<"$plan/base") == "$base" ]]
    cmp "$root/plan/focus" "$plan/focus"
    if [[ $old == "$root/run" ]]; then mv -T "$old" "$root/run-before-review"; fi
    # The worker reserves review before contacting bb. Preserve interrupted checks.
    if [[ -d $root/run && ! -s $root/run/decision && ! -e $root/run/wave-1/review-1-1.lock ]]; then
        saved=$(mktemp -d "$root/interrupted.XXXXXXXX")
        mv -T "$root/run" "$saved/run"
    fi
    [[ ! -e $root/run ]]
    source "$here/read-bb.sh"
    printf "%s\n" "Возобновляю независимое ревью решения координатора. Повторной выдачи автору нет." | pilot_log >> "$root/operator.log"
    export PILOT_ARCHITECTURE="$plan" PILOT_PROJECT="${project:?}" BB_THREAD_ID="${thread:?}"
    rc=0
    bash "$here/run-cycle.sh" "${pilot:?}" "$plan" "$root/run" || rc=$?
    if ((rc)); then
        # A terminal refusal is a decision, not a lost acting call.
        grep -Eq $'^next\t(Refused|ReviewBlocked)$' "$root/run/decision" || exit "$rc"
        printf '%s\n' "Решение отклонено. Повтор и самосборка закрыты. См. $root/run/decision" | pilot_log >> "$root/operator.log"
    fi
    ;;
*) exit 2 ;;
esac
