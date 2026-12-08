#!/usr/bin/env bash
# Проба «nvchan-select-close-hang»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить. Файл пробы лежит рядом.
# Выход 0 — ожидаемый исход; 1 — нарушение (в том числе висение: код 124).
# Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
cd "$ROOT" || exit 9
"$ROOT/nova-cli/target/release/nova" build "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-channels/nvchan-select-close-hang/nvchan_select_close_hang.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(NOVA_MAXPROCS=1 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (124 = висение)"; exit 1; }
printf '%s' "$out" | grep -qF 'after done=' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
