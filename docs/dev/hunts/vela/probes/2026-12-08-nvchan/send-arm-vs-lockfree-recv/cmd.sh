#!/usr/bin/env bash
# Проба «send-arm-vs-lockfree-recv»: собрать фикстуру из дерева $NOVA_REPO_ROOT и запустить.
# Выход 0 — ожидаемый исход; 1 — нарушение (висение включено: оно и есть дефект
# на дереве без исправления; таймаут 20 с). Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build "$ROOT/spec_tests/conformance/standalone/nvchan_send_arm_vs_lockfree_recv_stress.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ $rc -eq 0 ] || { echo "проба: код $rc (124 = висение, 101 = паника)"; exit 1; }
printf '%s' "$out" | grep -q 'stress ok' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
