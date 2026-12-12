#!/usr/bin/env bash
# Проба «unlock-cost-variants»: цена раунда lock+unlock парковочного мьютекса
# при четырёх отпираниях. ВРЕМЕННО переписывает nova_park_mutex_unlock и путь
# сна nova_park_mutex_lock в compiler-codegen/nova_rt/sync.h дерева
# (patch_unlock.py), собирает wait_tail.nv в каждом виде и возвращает файл при
# выходе (trap) — дерево остаётся таким, каким было. Прогоны чередуются.
#
#   xchg        — отпирание дерева (обмен);
#   store       — голый store: ПРОИГРЫВАЕТ ПРОБУДКУ (10 из 10 на носителе);
#   loadstore   — «прочитал; никто не спит; store»: ПРОИГРЫВАЕТ ПРОБУДКУ;
#   store_fence — store, seq_cst-забор, счётчик ожидающих: стоек, дороже.
#
# Переменные: RUNS (12), CPUS (0,2,4,6), NOVA_MAXPROCS. Таблица: медиана
# per-op (нс) по всем операциям всех прогонов стороны.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-12}"; CPUS="${CPUS:-0,2,4,6}"
DIR="$(cd "$(dirname "$0")" && pwd)"
SYNC="$ROOT/compiler-codegen/nova_rt/sync.h"
[ -f "$SYNC" ] || { echo "нет $SYNC"; exit 1; }
WORK="$(mktemp -d)"
cp "$SYNC" "$WORK/sync.h.orig"
restore() { cp "$WORK/sync.h.orig" "$SYNC"; }
trap 'restore; rm -rf "$WORK"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
echo "режим: NOVA_MAXPROCS=${NOVA_MAXPROCS:-умолчание} CPUS=$CPUS RUNS=$RUNS"
for v in xchg store loadstore store_fence; do
    python3 "$DIR/patch_unlock.py" "$SYNC" "$v" || { echo "проба: патч $v не наложился"; exit 1; }
    ( cd "$ROOT" && "$ROOT/nova-cli/target/release/nova" build "$DIR/wait_tail.nv" -o "$WORK/tail_$v" ) >/dev/null 2>&1 || { echo "проба: сборка $v не удалась"; exit 1; }
    restore
done
for r in $(seq 1 "$RUNS"); do
    for v in xchg store loadstore store_fence; do
        timeout 300 taskset -c "$CPUS" "$WORK/tail_$v" > "$WORK/${v}_$(printf %02d "$r").out" 2>/dev/null
        echo "run $r $v rc=$?"
    done
done
python3 - "$WORK" <<'PY'
import glob, statistics, sys
w = sys.argv[1]
vs = ('xchg', 'store', 'loadstore', 'store_fence')
data = {}
for v in vs:
    for f in glob.glob(f'{w}/{v}_*.out'):
        kind, left = None, 0
        for line in open(f):
            parts = line.split()
            if parts and parts[0] == 'KIND':
                kind, left = parts[1], int(parts[2]); continue
            if kind is None or left == 0 or len(parts) != 1 or not parts[0].lstrip('-').isdigit():
                continue
            data.setdefault((kind, v), []).append(int(parts[0])); left -= 1
kinds = []
for (k, v) in data:
    if k not in kinds:
        kinds.append(k)
print('| операция | xchg (дерево) | store | прочитал → store | store + забор + счётчик | забор/xchg |')
print('|---|---:|---:|---:|---:|---:|')
for k in kinds:
    row = [statistics.median(data[(k, v)]) for v in vs]
    print(f'| {k} | ' + ' | '.join(f'{x:.0f}' for x in row) + f' | {row[3] / row[0]:.2f} |')
PY
