#!/usr/bin/env bash
# Проба «dump-env-exit-segv»: ту же пробу nested-scope-channel-hang запустить
# по N раз с переменными дампа наблюдателя (NOVA_WATCHDOG_DUMP_SECS=2
# NOVA_WATCHDOG_DUMP_IDLE_SECS=2) и без них. Выход 0 — с переменными увиден
# хотя бы один SIGSEGV (код 139) после строки «finished», а без них — ни одного;
# 1 — иначе. Кадр падения на этой машине: nova_runtime_shutdown -> uv_run.
# Без ограничения NOVA_MAXPROCS: при =2 почти каждый прогон виснет и до
# выхода не доходит, а падение случается именно на выходе.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-10}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
"$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-08-w6-mech/nested-scope-channel-hang/nested-scope-channel-hang.nv" \
    -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
count() { # $1 = режим; печатает "<segv> <hang> <ok>"
    local segv=0 hang=0 ok=0 rc out
    for i in $(seq 1 "$N"); do
        if [ "$1" = dump ]; then
            out="$(NOVA_WATCHDOG_DUMP_SECS=2 NOVA_WATCHDOG_DUMP_IDLE_SECS=2 timeout 15 "$BIN/probe" 2>/dev/null)"; rc=$?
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
echo "проба: с дампом n=$N — segv=$sd висений=$hd ok=$od; без дампа n=$N — segv=$sp висений=$hp ok=$op"
[ "$sd" -gt 0 ] && [ "$sp" -eq 0 ]
