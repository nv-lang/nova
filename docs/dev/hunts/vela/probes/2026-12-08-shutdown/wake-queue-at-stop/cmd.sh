#!/usr/bin/env bash
# Проба «wake-queue-at-stop»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить.
# Выход 0 — ожидаемая строка напечатана; 1 — нарушение (в том числе висение:
# оно и есть дефект — таймаут 20 с). Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-shutdown/wake-queue-at-stop/wake-queue-at-stop.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(env NOVA_MAXPROCS=1 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (124 = висение, 139 = SIGSEGV)"; exit 1; }
printf '%s' "$out" | grep -qx 'second ran' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
