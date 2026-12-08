#!/usr/bin/env bash
# Проба «wake-after-stop»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить.
# Выход 0 — пробуждение после остановки отказало с диагностикой, код выхода 0;
# 1 — нарушение (139 = SIGSEGV в освобождённом массиве воркеров; 124 = висение
# на выходе: слив отцепленных ждёт файбер, который больше не запустится).
# Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-rr-runtime-c/wake-after-stop/wake-after-stop.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(env NOVA_MAXPROCS=8 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (139 = SIGSEGV, 124 = висение)"; exit 1; }
printf '%s\n' "$out" | grep -q 'wake refused: the worker pool is stopped' || { echo "проба: отказа нет, вывод: $out"; exit 1; }
printf '%s\n' "$out" | grep -qx 'after send' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
