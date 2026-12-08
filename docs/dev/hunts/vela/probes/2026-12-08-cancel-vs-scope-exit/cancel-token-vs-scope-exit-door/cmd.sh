#!/usr/bin/env bash
# Проба «cancel-token-vs-scope-exit-door»: собрать пробу из дерева $NOVA_REPO_ROOT
# и запустить N раз с NOVA_MAXPROCS=2. Выход 0 — каждый прогон напечатал
# ожидаемую строку; 1 — хотя бы один прогон напечатал нарушение, упал или
# повисил (тогда дефект жив). На дереве с дефектом нарушение печатается в
# каждом прогоне: проба держит отменяющего дверью (точка 5), а владелец
# области выходит и сам докладывает, стоял ли отменяющий ещё у двери.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
# `nova build` ищет nova.toml от текущего каталога: собираем из корня.
cd "$ROOT"
N="${N:-5}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-token-vs-scope-exit-door/cancel_token_vs_scope_exit_door.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
bad=0
for i in $(seq 1 "$N"); do
    out="$(NOVA_MAXPROCS=2 timeout 30 "$BIN/probe" 2>&1)"; rc=$?
    if [ "$rc" -ne 0 ] || [ "$out" != "cancel token vs scope exit ok" ]; then
        bad=$((bad+1)); echo "прогон $i: rc=$rc: $(printf '%s' "$out" | tail -n 1)"
    fi
done
echo "проба: нарушений $bad из $N (NOVA_MAXPROCS=2)"
[ "$bad" -eq 0 ]
