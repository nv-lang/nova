#!/usr/bin/env bash
# Проба «cancel-one-entry» (cancel token vs scope exit ok): собрать фикстуру из дерева $NOVA_REPO_ROOT и запустить.
# Выход 0 — ожидаемая строка напечатана; 1 — нарушение (в том числе висение:
# оно и есть дефект — таймаут 20 с). Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/spec_tests/conformance/standalone/cancel_token_vs_scope_exit_door.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
out="$(NOVA_GC_INCREMENTAL=0 NOVA_MAXPROCS=2 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
[ "$rc" -eq 0 ] || { echo "проба: код $rc (124 = висение)"; exit 1; }
printf '%s' "$out" | grep -qx 'cancel token vs scope exit ok' || { echo "проба: unexpected output: $out"; exit 1; }
echo "проба ok"
