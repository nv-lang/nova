#!/usr/bin/env bash
# Проба «join-outlives-stop»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить.
# Дефект не исправлен (норма не выбрана — §16.1): выход 0 — дефект жив,
# runtime.shutdown() не вернулся за 20 с; 1 — на этом дереве не воспроизводится.
# Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-rr-runtime-c/join-outlives-stop/join-outlives-stop.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(env NOVA_MAXPROCS=2 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
if [ "$rc" -eq 124 ]; then echo "дефект жив: runtime.shutdown() не вернулся (висение)"; printf '%s\n' "$out" | tail -2; exit 0; fi
echo "дефект не воспроизведён: код $rc, вывод: $out"; exit 1
