#!/usr/bin/env bash
# Проба «tail-send-join-hang» (побочная находка, не исправлена): собрать пробу
# из дерева $NOVA_REPO_ROOT и запустить N раз (по умолчанию 5). Выход 1 —
# программа висит на каждом прогоне (дефект жив), 0 — каждый прогон печатает
# «after» (дефекта нет).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-5}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cz2-v7-guard/tail-send-join-hang/tail_send_join_hang.nv" \
    --toolchain clang -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
hang=0; ok=0
for _ in $(seq 1 "$N"); do
    out="$(NOVA_GC_INCREMENTAL=0 timeout 10 "$BIN/probe" 2>&1)"; rc=$?
    if [ "$rc" -eq 0 ] && printf '%s\n' "$out" | grep -qx 'after'; then ok=$((ok + 1)); else hang=$((hang + 1)); fi
done
if [ "$hang" -eq "$N" ]; then echo "дефект жив: висение $hang из $N"; exit 1; fi
if [ "$hang" -eq 0 ]; then echo "дефекта нет: прошли $ok из $N"; exit 0; fi
echo "смешанно: висение $hang из $N, прошли $ok"; exit 1
