#!/usr/bin/env bash
# Проба «sleep-rule-token»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить.
# Выход 0 — воркер не уснул на неотданном пробуждении (строка двери и «second ran»);
# 1 — нарушение (висение — потерянная побудка: воркер уснул, сигнал съеден).
# Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-rr-runtime-c/sleep-rule-token/sleep-rule-token.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(env NOVA_TEST_SLEEP_DOOR=1 NOVA_MAXPROCS=1 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (124 = висение: воркер уснул, побудка потеряна)"; exit 1; }
printf '%s\n' "$out" | grep -q 'signal consumed after the drain' || { echo "проба: дверь не сыграла — правило не проверено"; exit 1; }
printf '%s\n' "$out" | grep -qx 'second ran' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
