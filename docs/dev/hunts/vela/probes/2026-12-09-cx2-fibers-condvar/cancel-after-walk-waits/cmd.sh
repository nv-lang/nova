#!/usr/bin/env bash
# Проба «cancel-after-walk-waits»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить 10 раз.
# Считает строки с «cancel after the walk still interrupts the waits» — зелёная сторона; всё остальное (другой вывод,
# висение) — красная. Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
P="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx2-fibers-condvar/cancel-after-walk-waits/cancel-after-walk-waits.nv"
"$ROOT/nova-cli/target/release/nova" build "$P" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
ok=0; bad=0
for i in $(seq 1 10); do
    out="$(env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 NOVA_MAXPROCS=2 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
    if [ $rc -ne 124 ] && printf '%s\n' "$out" | grep -q -- 'cancel after the walk still interrupts the waits'; then ok=$((ok+1)); else bad=$((bad+1)); fi
done
echo "cancel-after-walk-waits: свойство держится $ok из 10, нарушено $bad"
[ $bad -eq 0 ]
