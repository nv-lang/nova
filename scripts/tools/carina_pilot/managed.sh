#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Follow successive accepted batches. Never replay a failed request.
set -euo pipefail
umask 077
thread=${1:?operator thread id}
home=${2:?absolute session scratch directory}
here=$(cd "$(dirname "$0")" && pwd)
pilot=${3:-$here/target/pilot}
[[ $pilot == /* && -x $pilot ]] || { echo "Missing pilot binary: $pilot" >&2; exit 2; }
[[ $home == /* && -d $home && $thread =~ ^thr_[a-z0-9]+$ ]]
read_operator() {
    if ! operator=$(bb thread show "$thread" --json); then
        echo "Не удалось получить состояние $thread. Проверьте подключение к bb и BB_SERVER_URL." >&2
        return 2
    fi
    state=$(jq -er '.thread.status | strings | select(length > 0)' <<<"$operator") || return 2
}
# A personal acceptance may include fixes on top of the reviewed delta.
# Every candidate path must still be represented in the committed changes.
covers_candidate() {
    local wave patch path
    wave=$(awk -F '\t' '$1=="wave" {print $2}' "$root/run/decision")
    [[ $wave =~ ^[1-9][0-9]*$ && -f $root/run/base && $(<"$root/run/base") == "$base" ]] || return 1
    patch=$root/run/wave-$wave/candidate.patch
    git -C "$(git rev-parse --show-toplevel)" apply --numstat -- "$patch" > "$session/paths" || return 1
    [[ -s $session/paths ]] || return 1
    while IFS=$'\t' read -r added removed path; do
        [[ $path =~ ^[a-zA-Z0-9_./-]+$ ]] || return 1
        local rc=0
        git diff --quiet "$base" "$head" -- ":(top,literal)$path" || rc=$?
        [[ $rc == 1 ]] || return 1
    done < "$session/paths"
}
exec 9>"$home/managed.lock"
flock -n 9 || { echo "Pilot уже работает в этом каталоге."; exit 1; }
mode=${PILOT_MODE:-continuous}
[[ $mode == once || $mode == continuous ]] || exit 2
trap 'echo "Pilot остановлен. Уже выданная работа продолжится в чате."; exit 0' INT TERM
declare -A seen=()
flush() {
    for f in "$root/operator.log" "$root/run/progress" "$root/run/decision"; do
        [[ -f $f ]] || continue
        n=$(wc -l < "$f")
        old=${seen[$f]:-0}
        if ((n > old)); then sed -n "$((old+1)),${n}p" "$f"; seen[$f]=$n; fi
    done
}
session=$(mktemp -d "$home/series.XXXXXXXX")
export session thread here home pilot mode state project previous
previous="начальная партия"
pointer=$home/$thread.series
export pointer
"$here/boot.sh" snapshot
session=$(<"$pointer")
initial=1
if [[ -s $session/current ]]; then
    previous=$(<"$session/current")
    initial=0
    echo "Pilot продолжает наблюдение за $previous"
fi
once=0
if [[ $mode == once ]]; then once=1; fi
observed=0
reported=0
while true; do
    read_operator
    project=$(jq -er '.thread.projectId | select(test("^proj_[a-zA-Z0-9_-]+$"))' <<<"$operator")
    idle=0 failed=0 stop=0 ready=0 accepted=0
    case $state in
        idle) idle=1 ;;
        error|interrupted|blocked) failed=1 ;;
    esac
    if [[ -s $session/current ]]; then
        root=$(<"$session/current")
        flush
        if [[ -e $root/stop ]]; then stop=1; fi
        if [[ $idle == 0 || -s $root/operator.log || -s $root/run/decision ]]; then observed=1; fi
        if ((idle && observed && !reported)); then
            bb thread output "$thread"
            reported=1
        fi
        if [[ -f $root/run/decision ]] && grep -Fxq $'next\tReadyForIntegrator' "$root/run/decision"; then ready=1; fi
        if [[ -s $root/accepted ]]; then
            head=$(git rev-parse HEAD)
            base=$(<"$root/base")
            if [[ $head != "$base" && $(<"$root/accepted") == "$head" ]] &&
                git merge-base --is-ancestor "$base" "$head" && covers_candidate; then accepted=1; fi
        fi
    fi
    for key in initial idle failed stop once observed ready accepted; do
        printf '%s\t%s\n' "$key" "${!key}"
    done > "$session/facts"
    "$pilot" --supervise "$here/machines/series.alula.md" "$here/registry/series.md" \
        "$session/facts" "$here/series-action.sh" >"$session/result" || { if [[ -s $session/delivery.err ]]; then cat "$session/delivery.err" >&2; fi; cat "$session/result" >&2; echo "Pilot: см. $session" >&2; exit 1; }
    case $(awk -F '\t' '$1=="next" {print $2}' "$session/result") in
        Start|Next)
            previous=$(<"$session/current")
            echo "Carina Pilot · $previous"
            echo "Запрос передан. Ctrl+C остановит выдачу следующих партий."
            seen=()
            initial=0 observed=0 reported=0 ;;
        Wait)
            if ((reported == 1)); then
                echo "Жду подтверждения приёмки в $root/accepted и решения ReadyForIntegrator."
                reported=2
            fi ;;
        Finish|Stop) rm -- "$pointer"; echo "Pilot завершён."; exit 0 ;;
        *) exit 2 ;;
    esac
done
