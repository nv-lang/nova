#!/usr/bin/env bash
# Проба «nested-scope-channel-hang»: собрать пробу из дерева $NOVA_REPO_ROOT и
# запустить N раз с NOVA_MAXPROCS=2. Выход 0 — висение увидено хотя бы раз
# (дефект жив); 1 — ни одного висения (дефект не воспроизводится: тогда проба
# обязана стать фикстурой корпуса и запись реестра — закрытой).
# Висение — это код 124 от таймаута 15 с. Собранного бинаря проба не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-6}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-w6-mech/nested-scope-channel-hang/nested-scope-channel-hang.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
hangs=0; other=0
for i in $(seq 1 "$N"); do
    NOVA_MAXPROCS=2 timeout 15 "$BIN/probe" >/dev/null 2>&1; rc=$?
    case "$rc" in 124) hangs=$((hangs+1));; 0) other=$((other+1));; *) echo "проба: прогон $i: код $rc"; other=$((other+1));; esac
done
echo "проба: висений $hangs из $N (NOVA_MAXPROCS=2)"
[ "$hangs" -gt 0 ]
