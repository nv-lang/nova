#!/usr/bin/env bash
# Проба «pmutex-unlock-late-sleeper»: поздний сонля отпирания парковочного
# мьютекса. Носитель — фикстура корпуса
# spec_tests/conformance/standalone/park_mutex_unlock_late_sleeper.nv (дверь
# парка, точка 7: отпирающий поток держится прямо перед записью освобождения,
# пока соперник не опубликует «сплю» и не уснёт в ядре).
#
#   зелёная сторона: отпирание дерева (обмен) — фикстура проходит;
#   саботаж (sync.h переписывается ВРЕМЕННО, файл возвращается при выходе):
#     store      — голый store: соперник не разбужен, фикстура красна;
#     loadstore  — «прочитал; никто не спит; store», дверь между чтением и
#                  записью: красна;
#     store_fence— store + seq_cst-забор + счётчик ожидающих: зелёная.
#
# Числа: по 10 прямых прогонов бинарника на NOVA_MAXPROCS 1, 2, 4 и без
# лимита (MPS="1 2 4 default"; default — переменная снята).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-10}"; MPS="${MPS:-1 2 4 default}"
DIR="$(cd "$(dirname "$0")" && pwd)"
SYNC="$ROOT/compiler-codegen/nova_rt/sync.h"
FIX="$ROOT/spec_tests/conformance/standalone/park_mutex_unlock_late_sleeper.nv"
PATCH="$DIR/../unlock-cost-variants/patch_unlock.py"
[ -f "$FIX" ] || { echo "нет фикстуры $FIX"; exit 1; }
WORK="$(mktemp -d)"
cp "$SYNC" "$WORK/sync.h.orig"
restore() { cp "$WORK/sync.h.orig" "$SYNC"; }
trap 'restore; rm -rf "$WORK"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
for v in xchg store loadstore store_fence; do
    python3 "$PATCH" "$SYNC" "$v" || { echo "проба: патч $v не наложился"; exit 1; }
    ( cd "$ROOT" && "$ROOT/nova-cli/target/release/nova" build "$FIX" -o "$WORK/fix_$v" ) >/dev/null 2>&1 || { echo "проба: сборка $v не удалась"; exit 1; }
    restore
done
for v in xchg store loadstore store_fence; do
    for mp in $MPS; do
        ok=0
        for i in $(seq 1 "$RUNS"); do
            if [ "$mp" = default ]; then
                out="$(env -u NOVA_MAXPROCS timeout 12 "$WORK/fix_$v" 2>/dev/null)"
            else
                out="$(NOVA_MAXPROCS=$mp timeout 12 "$WORK/fix_$v" 2>/dev/null)"
            fi
            [ "$out" = "late sleeper woken ok" ] && ok=$((ok+1))
        done
        echo "$v NOVA_MAXPROCS=$mp: разбужен $ok/$RUNS, потерян $((RUNS - ok))/$RUNS"
    done
done
