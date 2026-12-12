#!/usr/bin/env bash
# Проба «bench-maxprocs» (X5, 2026-12-11): `nova bench run --maxprocs N`
# ставит NOVA_MAXPROCS для процесса бенчмарка; по умолчанию — 1, как раньше.
# Печатает медиану и минимум mutex_uncontended и mutex_contended_4 для N=1 и
# N=4. Машина общая: числа годятся для «режимы различаются», не для рекордов.
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
NOVA="$ROOT/nova-cli/target/release/nova"
OUT="$(mktemp -d)"; trap 'rm -rf "$OUT"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
for mp in 1 4; do
  "$NOVA" bench run "$ROOT/bench/m_n/wait_primitives.nv" --maxprocs "$mp" --samples 20 --warmup-ms 200 --time-budget 2 --out "$OUT/b$mp.json" >/dev/null 2>&1 || { echo "проба: bench run --maxprocs $mp не удался"; exit 1; }
  python3 - "$OUT/b$mp.json" "$mp" <<'PY'
import json, sys, statistics
d = json.load(open(sys.argv[1]))
for b in d.get("benches", []):
    if b["name"] in ("mutex_uncontended", "mutex_contended_4"):
        s = b["raw_ns"]
        print(f"--maxprocs {sys.argv[2]}  {b['name']:20s} median {statistics.median(s):9.0f} ns  min {min(s):9.0f} ns  n={len(s)}")
PY
done
