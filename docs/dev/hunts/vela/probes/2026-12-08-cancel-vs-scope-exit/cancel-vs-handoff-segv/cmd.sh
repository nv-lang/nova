#!/usr/bin/env bash
# Проба «cancel-vs-handoff-segv»: собрать пробу из дерева $NOVA_REPO_ROOT и
# запустить N раз с NOVA_MAXPROCS=2. Выход 0 — увиден хотя бы один SIGSEGV
# (код 139) или висение (код 124): дефект жив; 1 — N чистых прогонов (дефект
# не воспроизводится: тогда проба обязана стать фикстурой корпуса, а запись
# реестра — закрыться). Собранного бинаря проба не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
# `nova build` ищет nova.toml от текущего каталога: собираем из корня.
cd "$ROOT"
N="${N:-30}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-cancel-vs-scope-exit/cancel-vs-handoff-segv/cancel-vs-handoff-segv.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
segv=0; hang=0; ok=0; bad=0
for i in $(seq 1 "$N"); do
    out="$(NOVA_MAXPROCS=2 timeout 45 "$BIN/probe" 2>/dev/null)"; rc=$?
    case "$rc" in
        139) segv=$((segv+1));;
        124) hang=$((hang+1));;
        0) if printf '%s' "$out" | grep -q finished; then ok=$((ok+1)); else bad=$((bad+1)); fi;;
        *) bad=$((bad+1));;
    esac
done
echo "проба: segv=$segv висений=$hang ok=$ok иных=$bad из $N (NOVA_MAXPROCS=2)"
[ "$segv" -gt 0 ] || [ "$hang" -gt 0 ] || [ "$bad" -gt 0 ]
