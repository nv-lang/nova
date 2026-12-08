#!/usr/bin/env bash
# Проба «select-close-while-parked»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить. Фикстура — гостья из spec_tests/conformance/standalone/.
# Выход 0 — ожидаемый исход; 1 — нарушение (в том числе висение: код 124).
# Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
cd "$ROOT" || exit 9
"$ROOT/nova-cli/target/release/nova" build "$ROOT/spec_tests/conformance/standalone/select_close_while_parked_panic.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(timeout 20 "$BIN/probe" 2>&1)"; rc=$?
# Ожидаемый исход — паника: код 101 и её текст; код 0 — дефект (выход без ветви).
[ "$rc" -ne 124 ] || { echo "проба: висение"; exit 1; }
[ "$rc" -eq 101 ] || { echo "проба: код $rc (ожидалась паника, код 101)"; exit 1; }
printf '%s' "$out" | grep -qF 'select: all channels closed' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
