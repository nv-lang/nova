#!/usr/bin/env bash
# Проба «carriers»: носители потери пробуждения слова состояния (Vela X3).
# Три фикстуры корпуса, каждая -- против своего саботажа; саботаж
# переписывает заголовок рантайма ВРЕМЕННО (patch_word.py), фикстура
# собирается в этом виде, файл возвращается при выходе (trap). Прямые
# запуски бинарника, по RUNS (10) на NOVA_MAXPROCS 1, 2, 4 и без лимита.
#
#   park_mutex_unlock_late_sleeper  поздний спящий между чтением слова и
#                                   записью освобождения парковочного
#                                   мьютекса (дверь парка, точка 7);
#   mutex_release_sees_queued_waiter узел ожидания опубликован ДО освобождения;
#   mutex_waiter_after_release      освобождение упало между попыткой ждущего
#                                   на слове и его публикацией.
#
#   semaphore_try_acquire_no_false_refusal (C5=1) захват неблокирующего
#                                   Semaphore: CAS по устаревшему слову не
#                                   должен давать отказ.
#
# Ожидание: правильное дерево -- зелёные все; саботаж -- красен свой
# носитель (потерян RUNS из RUNS в каждой клетке).
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-10}"; MPS="${MPS:-1 2 4 default}"
DIR="$(cd "$(dirname "$0")" && pwd)"
SYNC="$ROOT/compiler-codegen/nova_rt/sync.h"
PRIM="$ROOT/compiler-codegen/nova_rt/sync_primitives.h"
SEM="$ROOT/compiler-codegen/nova_rt/sync_semaphore.h"
FIX="$ROOT/spec_tests/conformance/standalone"
NOVA="$ROOT/nova-cli/target/release/nova"
WORK="$(mktemp -d)"; mkdir -p "$WORK"
export TMPDIR="$WORK/tmp" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
mkdir -p "$TMPDIR"
cp "$SYNC" "$WORK/sync.h.orig"; cp "$PRIM" "$WORK/prim.h.orig"; cp "$SEM" "$WORK/sem.h.orig"
restore() { cp "$WORK/sync.h.orig" "$SYNC"; cp "$WORK/prim.h.orig" "$PRIM"; cp "$WORK/sem.h.orig" "$SEM"; }
trap 'restore; rm -rf "$WORK"' EXIT
# variant : fixture : sabotage header
build() { # name fixture header sabotage
    local name="$1" fix="$2" hdr="$3" sab="$4"
    [ "$sab" = none ] || python3 "$DIR/patch_word.py" "$hdr" "$sab" || { echo "проба: патч $sab не наложился"; exit 1; }
    rm -rf "$ROOT/target/.nova-cache"
    ( cd "$ROOT" && "$NOVA" build "$FIX/$fix.nv" -o "$WORK/$name" ) > "$WORK/$name.build.log" 2>&1 || { echo "проба: сборка $name не удалась"; exit 1; }
    restore
}
build c1_tree   park_mutex_unlock_late_sleeper "$SYNC" none
build c1_store  park_mutex_unlock_late_sleeper "$SYNC" pm_store
build c1_ls     park_mutex_unlock_late_sleeper "$SYNC" pm_loadstore
build c2_tree   mutex_release_sees_queued_waiter "$PRIM" none
build c2_store  mutex_release_sees_queued_waiter "$PRIM" mu_store
build c3_tree   mutex_waiter_after_release      "$PRIM" none
build c3_nolook mutex_waiter_after_release      "$PRIM" mu_no_look
build c3_store  mutex_waiter_after_release      "$PRIM" mu_store
build c4_tree   mutex_handoff_not_barged         "$PRIM" none
build c4_barge  mutex_handoff_not_barged         "$PRIM" mu_barge
build c5_tree   semaphore_try_acquire_no_false_refusal "$SEM" none
build c5_oneshot semaphore_try_acquire_no_false_refusal "$SEM" sem_one_shot
load1="$(cut -d' ' -f1 /proc/loadavg)"
for v in ${ONLY:-c1_tree c1_store c1_ls c2_tree c2_store c3_tree c3_nolook c3_store ${C5:+c5_tree c5_oneshot}}; do
    for mp in $MPS; do
        ok=0; red=""; n=0
        for i in $(seq 1 "$RUNS"); do
            n=$((n+1))
            if [ "$mp" = default ]; then
                out="$(env -u NOVA_MAXPROCS timeout 20 "$WORK/$v" 2>&1)"; rc=$?
            else
                out="$(NOVA_MAXPROCS=$mp timeout 20 "$WORK/$v" 2>&1)"; rc=$?
            fi
            last="$(printf '%s\n' "$out" | tail -1)"
            if [ "$rc" = 0 ] && printf '%s' "$last" | grep -q ' ok$'; then ok=$((ok+1)); else
                [ -n "$red" ] || red="rc=$rc :: $(printf '%s\n' "$out" | grep -E 'LOST|VIOLATION|BAD ORDER|panic|nova:' | tr '\n' ' ')"
            fi
        done
        echo "$v NOVA_MAXPROCS=$mp: зелёных $ok/$RUNS, красных $((RUNS-ok))/$RUNS ${red:+| пример: $red}"
    done
done
# The handoff carrier needs four workers (the releaser and the stopped
# waiter must not share one); with fewer it reports BAD ORDER.
if [ -n "${C4:-}" ]; then
    for v in c4_tree c4_barge; do
        for mp in ${C4_MPS:-4 default}; do
            ok=0; red=""
            for i in $(seq 1 "$RUNS"); do
                if [ "$mp" = default ]; then out="$(env -u NOVA_MAXPROCS timeout 20 "$WORK/$v" 2>&1)"; rc=$?
                else out="$(NOVA_MAXPROCS=$mp timeout 20 "$WORK/$v" 2>&1)"; rc=$?; fi
                last="$(printf '%s\n' "$out" | tail -1)"
                if [ "$rc" = 0 ] && printf '%s' "$last" | grep -q ' ok$'; then ok=$((ok+1)); else
                    [ -n "$red" ] || red="rc=$rc :: $(printf '%s\n' "$out" | grep -E 'LOST|VIOLATION|BAD ORDER|panic|nova:' | tr '\n' ' ')"
                fi
            done
            echo "$v NOVA_MAXPROCS=$mp: зелёных $ok/$RUNS, красных $((RUNS-ok))/$RUNS ${red:+| пример: $red}"
        done
    done
fi
echo "load1 на старте прогонов: $load1"
