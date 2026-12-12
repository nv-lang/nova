#!/usr/bin/env bash
# Проба «wait_tail»: хвост ОДНОЙ операции ожидания, до и после переделки
# Vela. Собирает wait_tail.nv двумя деревьями и чередует прогоны: до
# (дерево $NOVA_BEFORE_ROOT) и после (дерево $NOVA_REPO_ROOT). Одно дерево
# (переменная не задана) — только «после». Каждая сторона: RUNS прогонов
# (по умолчанию 15), процесс на четырёх P-ядрах (CPU — перемененная CPUS),
# NOVA_GC_INCREMENTAL=0 NOVA_CACHE=0. Таблица: медиана per-op, p99 и p99.9
# по всем операциям всех прогонов стороны.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория (после)}"
BEFORE="${NOVA_BEFORE_ROOT:-}"
RUNS="${RUNS:-15}"; CPUS="${CPUS:-0,2,4,6}"
DIR="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
export NOVA_GC_INCREMENTAL=0 NOVA_CACHE=0
echo "режим: NOVA_MAXPROCS=${NOVA_MAXPROCS:-умолчание} CPUS=$CPUS RUNS=$RUNS"
mkdir -p "$WORK/src_after"; cp "$DIR/wait_tail.nv" "$WORK/src_after/"
( cd "$ROOT" && "$ROOT/nova-cli/target/release/nova" build "$WORK/src_after/wait_tail.nv" -o "$WORK/tail_after" ) >/dev/null 2>&1 \
    || { echo "проба: сборка «после» не удалась"; exit 1; }
if [ -n "$BEFORE" ]; then
    mkdir -p "$WORK/src_before"; cp "$DIR/wait_tail.nv" "$WORK/src_before/"
    ( cd "$BEFORE" && "$BEFORE/nova-cli/target/release/nova" build "$WORK/src_before/wait_tail.nv" -o "$WORK/tail_before" ) >/dev/null 2>&1 \
        || { echo "проба: сборка «до» не удалась"; exit 1; }
fi
for r in $(seq 1 "$RUNS"); do
    for side in before after; do
        [ "$side" = before ] && [ -z "$BEFORE" ] && continue
        timeout 300 taskset -c "$CPUS" "$WORK/tail_$side" > "$WORK/${side}_$(printf %02d "$r").out" 2>/dev/null
        echo "run $r $side rc=$?"
    done
done
python3 - "$WORK" <<'PY'
import glob, sys
w = sys.argv[1]
def pct(v, p):
    v = sorted(v); k = (len(v) - 1) * p; f = int(k); c = min(f + 1, len(v) - 1)
    return v[f] + (v[c] - v[f]) * (k - f)
data = {}
bad = 0
for side in ('before', 'after'):
    for f in glob.glob(f'{w}/{side}_*.out'):
        kind, left = None, 0
        for line in open(f):
            parts = line.split()
            if parts and parts[0] == 'KIND':
                kind, left = parts[1], int(parts[2])
                continue
            if kind is None or left == 0 or len(parts) != 1 or not parts[0].lstrip('-').isdigit():
                if line.strip():
                    bad += 1
                continue
            data.setdefault((kind, side), []).append(int(parts[0]))
            left -= 1
kinds = []
for (k, s) in data:
    if k not in kinds:
        kinds.append(k)
print(f'строк вне формата: {bad}')
print('| операция | медиана до | медиана после | после/до | p99 до | p99 после | после/до | p99.9 до | p99.9 после | max до | max после |')
for k in kinds:
    r = {}
    for side in ('before', 'after'):
        runs = data.get((k, side), [])
        allv = sorted(runs)
        r[side] = (len(runs), pct(allv, .5), pct(allv, .99), pct(allv, .999), max(allv)) if allv else (0, 0, 0, 0, 0)
    b, a = r['before'], r['after']
    ratio = (lambda x, y: f'{x / y:.3f}' if y else '—')
    print(f'| {k} | {b[1]:.0f} | {a[1]:.0f} | {ratio(a[1], b[1])} | {b[2]:.0f} | {a[2]:.0f} | {ratio(a[2], b[2])} | {b[3]:.0f} | {a[3]:.0f} | {b[4]:.0f} | {a[4]:.0f} | n={b[0]}/{a[0]} |')
PY
