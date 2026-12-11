#!/usr/bin/env bash
# Проба «process-spawn-fail-handle-leaves-loop» (process.c, os_process_run): неудачный спавн, затем настоящие; на выходе обход цикла
# Прогоняет носитель N раз из дерева $NOVA_REPO_ROOT дорожкой выхода (--full). Выход 0 —
# каждый прогон зелёный; 1 — хотя бы один красный (на дереве до правки
# NEG-WRONG-EXIT: ожидается 0, программа падает SIGABRT в uv_close).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
NOVA="$ROOT/nova-cli/target/release/nova"
N="${N:-5}"
FIX="process_spawn_fail_handle_leaves_loop"
TMPDIR_ROOT="${TMPDIR_ROOT:-/tmp}"; TMP="$TMPDIR_ROOT/x1-probe-$$"; mkdir -p "$TMP"
bad=0
for i in $(seq 1 "$N"); do
    rm -rf "$ROOT/target/.nova-cache" "$ROOT/target/rt-archive-cache"
    out="$(cd "$ROOT" && TMPDIR="$TMP" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 ulimit -c 0; timeout 120 "$NOVA" test spec_tests --filter "$FIX" --full --timeout 60 2>&1)"; rc=$?
    if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -q 'PASS: 1  FAIL: 0'; then
        bad=$((bad+1)); echo "прогон $i: rc=$rc: $(printf '%s' "$out" | grep -E 'WRONG|FAIL|error' | head -n 1 | cut -c1-200)"
    fi
done
rm -rf "$TMP"
echo "проба: красных $bad из $N"
[ "$bad" -eq 0 ]
