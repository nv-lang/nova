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
source "$here/read-bb.sh"
read_operator() {
    if ! operator=$(pilot_read_bb "$session" "$pilot" "$here" show "$thread" --json); then
        echo "Не удалось получить состояние $thread. Проверьте подключение к bb и BB_SERVER_URL." >&2
        return 2
    fi
    state=$(jq -er '.thread.status | strings | select(length > 0)' <<<"$operator") || return 2
}
# Explicit integration receipt for a new test file folded into a sibling.
# Bind the reviewed patch and destination blob, and require every test title
# to appear in the added lines of the committed destination.
covers_test_move() {
    local src=$1 dest digest target title
    [[ $src == *_test.nv && -f $root/test-moves.tsv ]] || return 1
    dest=$(awk -F '\t' -v src="$src" '$1==src {print $2}' "$root/test-moves.tsv") || return 1
    [[ $dest =~ ^[a-zA-Z0-9_./-]+_test.nv$ && ${src%/*} == "${dest%/*}" ]] || return 1
    digest=$(git hash-object "$patch") || return 1
    target=$(git rev-parse --verify "$head:$dest") || return 1
    grep -Fxq -- "$(printf '%s\t%s\t%s\t%s' "$src" "$dest" "$digest" "$target")" "$root/test-moves.tsv" || return 1
    awk -v src="$src" '
        /^diff --git / {active=($4=="b/" src); fresh=0}
        active && /^new file mode / {fresh=1}
        active && fresh && /^\+test "/ {print}
    ' "$patch" > "$session/titles" || return 1
    [[ -s $session/titles ]] || return 1
    git diff --no-renames -U0 "$base" "$head" -- ":(top,literal)$dest" > "$session/added" || return 1
    while IFS= read -r title; do
        grep -Fxq -- "$title" "$session/added" || return 1
    done < "$session/titles"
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
        if [[ $rc == 0 ]]; then
            covers_test_move "$path" || { missing_path=$path; return 1; }
        elif [[ $rc != 1 ]]; then return 1; fi
    done < "$session/paths"
}
exec 9>"$home/managed.lock"
flock -n 9 || { echo "Pilot уже работает в этом каталоге."; exit 1; }
mode=${PILOT_MODE:-continuous}
[[ $mode == once || $mode == continuous ]] || exit 2
trap 'echo "Pilot остановлен. Уже выданная работа продолжится в чате."; exit 0' INT TERM
declare -A seen=()
# Display a complete decision once. The raw protocol remains in run/decision.
show_decision() {
    local file=$1
    TZ=Europe/Moscow awk -F "\t" -v t="$(stat -c %Y "$file")" -v plan="$root/run/plan" '
        NF==2 { field[$1]=$2; next }
        NF==1 && length { message=$0 }
        END {
            stamp=strftime("[%H:%M:%S]",t)
            slot=field["slot"]
            if (slot ~ /^[1-9][0-9]*$/ && field["total"] ~ /^[1-9][0-9]*$/) {
                titlefile=plan "/" slot ".title"
                if ((getline title < titlefile)>0)
                    print stamp, "Задача", slot, "из", field["total"], "—", title
                close(titlefile)
            }
            if (message!="") print stamp, message
        }' "$file"
}
flush() {
    for f in "$root/operator.log" "$root/run/progress" "$root/run/decision"; do
        [[ -f $f ]] || continue
        key="$f/$(stat -c %i "$f")"
        n=$(wc -l < "$f")
        old=${seen[$key]:-0}
        if ((n > old)); then
            if [[ $f == "$root/run/decision" ]]; then
                grep -q $'^next\t[A-Za-z]\+$' "$f" || continue
                show_decision "$f"
            elif [[ $f == "$root/run/progress" ]]; then
                sed -n "$((old+1)),${n}p" "$f" | sed -E \
                    '/^(\[[0-9:]{8}\] )?\[[0-9]+\/[0-9]+ · [0-9]+\] ((author|reviewer) thr_[a-z0-9]+: |Жду результат автора: )/d
                     s@^(\[[0-9:]{8}\] )?\[([0-9]+)/0 · 0\]@\1[Волна \2, вся партия]@
                     s@^(\[[0-9:]{8}\] )?\[([0-9]+)/([0-9]+) · ([0-9]+)\]@\1[Волна \2, задача \3, попытка \4]@'
            else
                sed -n "$((old+1)),${n}p" "$f"
            fi
            seen[$key]=$n
        fi
    done
}
session=$(mktemp -d "$home/series.XXXXXXXX")
export session thread here home pilot mode state project previous
previous="начальная партия"
pointer=$home/$thread.series
export pointer
repo=$(git rev-parse --show-toplevel)
"$pilot" --storage "$here/machines/boot.alula.md" "$here/registry/series.md" \
    "$home" "$thread" "$session" "$repo" > "$session/start.result" || {
    cat "$session/start.result" >&2
    if grep -Fxq $'next\tBlocked' "$session/start.result" && grep -Fxq $'reserved\t1' "$session/start.result"; then
        old=$(<"$pointer")
        key=first
        if [[ -s $old/current ]]; then key=$(basename "$(<"$old/current")"); fi
        python3 -IB "$here/intent.py" recover "$old" "$key" "$session/recovered" || { echo INVALID >&2; exit 1; }
        echo "Recovered $session/recovered" >&2
    fi
    exit 1
}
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
    missing_path=
    printf "input/source\tgit\n" > "$session/facts"
    decision=
    idle=0 failed=0 stop=0 ready=0 covered=0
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
            pilot_read_bb "$session" "$pilot" "$here" output "$thread" | pilot_log
            reported=1
        fi
        if [[ -s $root/run/decision ]]; then
            decision=$(awk -F "\t" '$1=="next" {n++; v=$2; if(NF!=2) bad=1} END {if(n==1 && !bad && v~/^[A-Za-z]+$/) print v}' "$root/run/decision")
            [[ -z $decision ]] || ready=1
        fi
        if [[ -d $root/architecture.ready && ! -e $root/accepted && ! -e $root/stop ]]; then
            if [[ ! -s $root/run/decision && -s $root/run-before-review/decision && ! -e $root/run/wave-1/review-1-1.lock ]]; then
                decision=$(awk -F '\t' '$1=="next"{print $2}' "$root/run-before-review/decision")
                observed=1 ready=1
            fi
            if [[ $decision == Replan || $decision == ReviewExhausted ]]; then
                printf 'input/review\tarchitecture\n' >> "$session/facts"
            fi
        fi
        if [[ -s $root/accepted ]]; then
            head=$(git rev-parse HEAD)
            base=$(<"$root/base")
            accepted=$(<"$root/accepted")
            if [[ ! -e $root/metrics.txt && -s $root/packages.decision && -s $root/native.decision ]]; then
                if python3 -IB "$here/batch-metrics.py" "$root" > "$root/metrics.tmp"; then
                    mv -T "$root/metrics.tmp" "$root/metrics.txt"
                    pilot_log < "$root/metrics.txt"
                fi
            fi
            oid="^[0-9a-f]{40}([0-9a-f]{24})?$"
            if [[ $base =~ $oid && $head =~ $oid && $accepted =~ $oid ]]; then
                printf "input/base\t%s\ninput/head\t%s\ninput/accepted\t%s\n" "$base" "$head" "$accepted" >> "$session/facts"
                if covers_candidate; then covered=1; fi
            fi
        fi
    fi
    for key in initial idle failed stop once observed ready covered; do
        printf '%s\t%s\n' "$key" "${!key}"
    done >> "$session/facts"
    [[ -z $decision ]] || printf "input/decision\t%s\n" "$decision" >> "$session/facts"
    [[ -z $missing_path ]] || printf "input/missing\t%s\n" "$missing_path" >> "$session/facts"
    export project
    PILOT_QUEUE="$session" "$pilot" --supervise "$here/machines/series.alula.md" "$here/registry/observer.md" \
        "$session/facts" "$here/series-action.sh" >"$session/result" || { if [[ -s $session/delivery.err ]]; then cat "$session/delivery.err" >&2; fi; cat "$session/result" >&2; echo "Pilot: см. $session" >&2; exit 1; }
    case $(awk -F '\t' '$1=="next" {print $2}' "$session/result") in
        Start|Next|Park)
            previous=$(<"$session/current")
            echo "Carina Pilot · $previous"
            echo "Запрос передан. Ctrl+C остановит выдачу следующих партий."
            seen=()
            initial=0 observed=0 reported=0 ;;
        ResumeReview) seen=() reported=0 ;;
        Wait)
            if ((reported == 1)); then
                awk -F "\t" 'NF==1' "$session/result" | pilot_log
                echo "Каталог партии $root" | pilot_log
                reported=2
            fi ;;
        Finish|Stop) rm -- "$pointer"; echo "Pilot завершён."; exit 0 ;;
        *) exit 2 ;;
    esac
done
