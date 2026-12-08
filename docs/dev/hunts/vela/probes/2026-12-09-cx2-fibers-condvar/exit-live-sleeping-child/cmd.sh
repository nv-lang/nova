#!/usr/bin/env bash
# Проба «exit-live-sleeping-child»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить 5 раз.
# Считает строки с «shutdown returned» — зелёная сторона; всё остальное (другой вывод,
# висение) — красная. Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
P="$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cx2-fibers-condvar/exit-live-sleeping-child/exit-live-sleeping-child.nv"
"$ROOT/nova-cli/target/release/nova" build "$P" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
ok=0; bad=0
for i in $(seq 1 5); do
    out="$(env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 NOVA_MAXPROCS=2 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
    if [ $rc -ne 124 ] && printf '%s\n' "$out" | grep -q -- 'shutdown returned'; then ok=$((ok+1)); else bad=$((bad+1)); fi
done
echo "exit-live-sleeping-child: свойство держится $ok из 5, нарушено $bad"
[ $bad -eq 0 ]
