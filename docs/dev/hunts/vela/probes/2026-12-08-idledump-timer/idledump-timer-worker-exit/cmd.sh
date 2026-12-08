#!/usr/bin/env bash
# Проба «idledump-timer-worker-exit»: программу с вложенной областью
# supervised на воркере запустить по N раз с NOVA_WATCHDOG_DUMP_IDLE_SECS и
# без неё. Выход 0 — дефект виден: с переменной хотя бы один SIGSEGV (код
# 139) после строки «finished», без неё ни одного; 1 — иначе.
# На дереве до исправления 15 из 15 против 0 из 15, после — 0 из 15.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-15}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-idledump-timer/idledump-timer-worker-exit/idledump-timer-worker-exit.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
count() { # $1 = режим; печатает "<segv> <hang> <ok>"
    local segv=0 hang=0 ok=0 rc out
    for i in $(seq 1 "$N"); do
        if [ "$1" = dump ]; then
            out="$(NOVA_WATCHDOG_DUMP_IDLE_SECS=2 timeout 15 "$BIN/probe" 2>/dev/null)"; rc=$?
        else
            out="$(timeout 15 "$BIN/probe" 2>/dev/null)"; rc=$?
        fi
        case "$rc" in
            139) segv=$((segv+1)); printf '%s' "$out" | grep -q finished || echo "проба: SIGSEGV до строки finished";;
            124) hang=$((hang+1));;
            0) ok=$((ok+1));;
        esac
    done
    echo "$segv $hang $ok"
}
read -r sd hd od <<<"$(count dump)"
read -r sp hp op <<<"$(count plain)"
echo "проба: с переменной n=$N — segv=$sd висений=$hd ok=$od; без n=$N — segv=$sp висений=$hp ok=$op"
[ "$sd" -gt 0 ] && [ "$sp" -eq 0 ]
