#!/usr/bin/env bash
# Проба «codegen-*»: собрать probe.nv (лежит рядом) компилятором дерева
# $NOVA_REPO_ROOT. Выход 0 — собирается; 1 — ошибка компилятора (дефект
# кодогена: носитель — сама ошибка сборки).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
log="$BIN/log"
"$ROOT/nova-cli/target/release/nova" build "$HERE/probe.nv" -o "$BIN/probe" >"$log" 2>&1
rc=$?
if [ "$rc" -ne 0 ]; then
    echo "проба: дефект жив — компилятор не собрал программу (код $rc):"
    grep -E "error:|INTERNAL" "$log" | grep -v "compiler error:" | head -2 | cut -c1-200
    exit 1
fi
echo "проба ok"
