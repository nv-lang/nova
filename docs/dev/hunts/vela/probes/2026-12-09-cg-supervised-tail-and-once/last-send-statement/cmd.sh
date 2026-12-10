#!/usr/bin/env bash
# Проба «last-send-statement»: отправка в канал — последний оператор тела
# `supervised`, стоящего оператором (значение области отброшено). Печатают,
# сколько запусков из RUNS повисли (выход 124) и сколько напечатали ответ
# ребёнка. Дерево «дефект жив» — откат правки `emit_c.rs` патчем
# (`git apply -R`) и пересборка `nova-cli`; «после» — дерево с правкой.
# Выход 0 скрипта — если программа ни разу не повисла и каждый запуск
# получил ответ ребёнка.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-10}"
NOVA="$ROOT/nova-cli/target/release/nova"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
rm -rf "$ROOT/target/.nova-cache"
"$NOVA" build "$ROOT/spec_tests/conformance/standalone/supervised_last_send_statement.nv" -o "$BIN/a" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
hangs=0; answered=0
for i in $(seq 1 "$RUNS"); do
  out="$(NOVA_MAXPROCS=1 timeout 20 "$BIN/a" 2>/dev/null)"; rc=$?
  [ "$rc" -eq 124 ] && hangs=$((hangs+1))
  printf '%s' "$out" | grep -qx 'child got 7' && answered=$((answered+1))
done
echo "висений $hangs/$RUNS; ответ ребёнка получен $answered/$RUNS"
[ "$hangs" -eq 0 ] && [ "$answered" -eq "$RUNS" ]
