#!/usr/bin/env bash
# Проба «tail-placement» (X5c, 2026-12-12): хвост области до join: значение хвоста не видит работы детей, вложенная область видит. Дерево «дефект жив» -- откат правки emit_c.rs патчем и пересборка nova-cli; там хвост печатает 1.
# Выход 0 -- каждый запуск напечатал «tail saw 0» и «nested scope saw 1».
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-20}"
NOVA="$ROOT/nova-cli/target/release/nova"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
rm -rf "$ROOT/target/.nova-cache"
cd "$ROOT" || exit 9
"$NOVA" build "$ROOT/docs/dev/hunts/vela/probes/2026-12-12-x5c-supervised-tail-b/tail-placement/tail_value.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
bad=0
for i in $(seq 1 "$RUNS"); do
  out="$(NOVA_MAXPROCS=1 timeout 20 "$BIN/probe" 2>/dev/null)"; rc=$?
  printf '%s' "$out" | grep -qx 'tail saw 0' && printf '%s' "$out" | grep -qx 'nested scope saw 1' || bad=$((bad+1))
done
echo "верных запусков $((RUNS - bad))/$RUNS"
[ "$bad" -eq 0 ]
