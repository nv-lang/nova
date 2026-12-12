#!/usr/bin/env bash
# Проба «cancel-race» (X5c, 2026-12-12): остаток №2050: отмена токена наперегонки с выходом его области -- join висит. Голая форма supervised(cancel: tok) { spawn { tok.cancel() } ... }, 3000 раундов.
# Воспроизводится и на дереве до правки X5c (код этой формы от правки не зависит); под вариантом Б носитель m2211_2050_cancel_racing_scope_exit попадает в ту же гонку примерно в половине запусков.
# Выход 0 -- ни одного висения; выход 1 с числом висений -- дефект жив.
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-40}"
NOVA="$ROOT/nova-cli/target/release/nova"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
rm -rf "$ROOT/target/.nova-cache"
cd "$ROOT" || exit 9
"$NOVA" build "$ROOT/docs/dev/hunts/vela/probes/2026-12-12-x5c-supervised-tail-b/cancel-race/cancel_race.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
bad=0
for i in $(seq 1 "$RUNS"); do
  out="$(NOVA_MAXPROCS=2 timeout 20 "$BIN/probe" 2>/dev/null)"; rc=$?
  [ "$rc" -eq 124 ] && bad=$((bad+1))
done
echo "висений $bad/$RUNS"
[ "$bad" -eq 0 ]
