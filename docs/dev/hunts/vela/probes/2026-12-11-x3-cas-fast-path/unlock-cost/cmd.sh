#!/usr/bin/env bash
# Проба «unlock-cost»: цена раунда lock+unlock неконкурирующих Mutex и
# Semaphore и хвост конкурирующих (четыре файбера на одном примитиве).
# Чередованные раунды ДВУХ бинарников wait_tail.nv (A, B), порядок
# зеркалится через раунд (A B, B A, ...), так что дрейф и load падают на
# обе стороны поровну. Каждый бинарник -- своё дерево рантайма:
#
#   A -- старая база 91266613e (эталон 34/43 нс): дерево, выгруженное
#        `git archive 91266613e`, собранное своим `cargo build --release`
#        (в каталоге старого дерева нужно содержимое подмодуля libuv);
#   B -- дерево ветки.
#
# Переменные: A, B (пути бинарников), ROUNDS (12), CPUS (0,2,4,6 -- четыре
# P-ядра), OUT (каталог вывода), TAG_A, TAG_B. Перед каждым прогоном
# пишется load1. Итог: tailstat.py --summary -- медиана медиан прогонов,
# худший p99 прогонов, доля операций дороже 3 мкс (прошли через парк).
# Режим: NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0, NOVA_MAXPROCS без лимита
# (uv_available_parallelism учитывает taskset: 4 воркера).
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
A="${A:?бинарник A (старая база)}"; B="${B:?бинарник B (дерево ветки)}"
ROUNDS="${ROUNDS:-12}"; CPUS="${CPUS:-0,2,4,6}"
OUT="${OUT:?каталог вывода}"; TAG_A="${TAG_A:-old}"; TAG_B="${TAG_B:-new}"
DIR="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$OUT"
export TMPDIR="$OUT/tmp" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
mkdir -p "$TMPDIR"
echo "load1 на старте: $(cut -d' ' -f1 /proc/loadavg)"
for r in $(seq 1 "$ROUNDS"); do
    if [ $((r % 2)) -eq 1 ]; then first="$TAG_A"; second="$TAG_B"; else first="$TAG_B"; second="$TAG_A"; fi
    for tag in "$first" "$second"; do
        if [ "$tag" = "$TAG_A" ]; then bin="$A"; else bin="$B"; fi
        l1="$(cut -d' ' -f1 /proc/loadavg)"
        timeout 300 taskset -c "$CPUS" "$bin" > "$OUT/${tag}_$(printf %02d "$r").out" 2>/dev/null
        echo "run $r $tag rc=$? load1=$l1"
    done
done
echo "load1 в конце: $(cut -d' ' -f1 /proc/loadavg)"
python3 "$DIR/tailstat.py" --summary "$OUT" "$TAG_A" | sed "s/^/[$TAG_A] /"
python3 "$DIR/tailstat.py" --summary "$OUT" "$TAG_B" | sed "s/^/[$TAG_B] /"
