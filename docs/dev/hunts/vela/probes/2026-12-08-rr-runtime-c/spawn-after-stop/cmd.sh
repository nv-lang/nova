#!/usr/bin/env bash
# Проба «spawn-after-stop»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить.
# Выход 0 — spawn после остановки отказал с явной ошибкой (panic «spawn refused»);
# 1 — нарушение (файбер молча исполнился кооперативно, код выхода 0).
# Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-rr-runtime-c/spawn-after-stop/spawn-after-stop.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(env NOVA_MAXPROCS=2 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
printf '%s\n' "$out" | grep -q 'spawn refused: the worker pool is stopping' || { echo "проба: отказа нет, код $rc, вывод: $out"; exit 1; }
[ "$rc" -ne 0 ] || { echo "проба: отказ печатается, но код выхода 0"; exit 1; }
printf '%s\n' "$out" | grep -q 'never ran' && { echo "проба: файбер после отказа всё же исполнился"; exit 1; }
echo "проба ok (код $rc)"
