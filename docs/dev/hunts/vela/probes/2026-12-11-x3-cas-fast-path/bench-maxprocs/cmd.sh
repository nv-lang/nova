#!/usr/bin/env bash
# Проба «bench-maxprocs»: конкурирующие Mutex/Semaphore из
# bench/m_n/wait_primitives.nv при 1, 4 и 8 воркерах (флаг --maxprocs,
# задача X5), до и после слова состояния. Чередование: в каждой клетке
# сторона «до», затем «после», RUNS раз.
#
#   до    — рантайм, std и заголовки базы af68bd78c (каталог BASE:
#           `git archive af68bd78c compiler-codegen/nova_rt std ...`,
#           внутри нужно содержимое подмодуля libuv); драйвер —
#           nova-cli этой ветки (он читает опорные каталоги из
#           NOVA_RT_DIR / NOVA_STD_PATH / NOVA_CG_INCLUDE);
#   после — дерево ветки.
#
# Единица bench — ОДИН замер `measure`: 2000 операций вместе со spawn и
# join четырёх файберов; числа — микросекунды на замер, не на операцию.
# Ядра: 1 и 4 воркера — 0,2,4,6 (четыре P-ядра); 8 воркеров —
# 0,2,4,6,8,10,12,14 (шесть P-ядер и два E-ядра).
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BASE="${BASE:?каталог базы af68bd78c}"
OUT="${OUT:?каталог вывода}"; RUNS="${RUNS:-3}"
NOVA="$ROOT/nova-cli/target/release/nova"
mkdir -p "$OUT"
export TMPDIR="$OUT/tmp" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0; mkdir -p "$TMPDIR"
for mp in 1 4 8; do
    if [ "$mp" = 8 ]; then cpus=0,2,4,6,8,10,12,14; else cpus=0,2,4,6; fi
    for i in $(seq 1 "$RUNS"); do
        for side in before after; do
            echo "=== $side mp=$mp run $i load $(cut -d' ' -f1 /proc/loadavg) $(date +%T)"
            if [ "$side" = before ]; then
                env NOVA_RT_DIR="$BASE/compiler-codegen/nova_rt" NOVA_STD_PATH="$BASE/std" \
                    NOVA_CG_INCLUDE="$BASE/compiler-codegen" \
                    taskset -c "$cpus" timeout 900 "$NOVA" bench run "$ROOT/bench/m_n/wait_primitives.nv" \
                    --maxprocs "$mp" --samples 10 --run-timeout 600 > "$OUT/${side}_mp${mp}_$i.out" 2>&1
            else
                taskset -c "$cpus" timeout 900 "$NOVA" bench run "$ROOT/bench/m_n/wait_primitives.nv" \
                    --maxprocs "$mp" --samples 10 --run-timeout 600 > "$OUT/${side}_mp${mp}_$i.out" 2>&1
            fi
            echo "rc=$?"
        done
    done
done
python3 - "$OUT" <<'PY'
import re, glob, statistics, sys, collections
d = collections.defaultdict(lambda: collections.defaultdict(list))
for f in sorted(glob.glob(f'{sys.argv[1]}/*_mp*_*.out')):
    m = re.search(r'/(\w+)_mp(\d+)_(\d+)\.out$', f)
    for name, val, unit in re.findall(r'^(\w+)\n  median:\s+([\d.]+) (ns|µs|ms)', open(f).read(), re.M):
        d[(m.group(1), m.group(2))][name].append(float(val) * {'ns': .001, 'µs': 1, 'ms': 1000}[unit])
for k in sorted(d):
    print(k, {n: (round(statistics.median(v), 1), round(min(v), 1), round(max(v), 1))
              for n, v in d[k].items() if 'mutex' in n or 'semaphore' in n})
PY
