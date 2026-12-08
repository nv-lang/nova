#!/usr/bin/env bash
# Проба «io-cancel-fs-inflight» (правила В5/В6, fs.c): отмена open, заблокированного внутри системного вызова (FIFO): токен и тайм-аут, затем поздний колбэк
# Прогоняет носитель корпуса N раз из дерева $NOVA_REPO_ROOT. Выход 0 —
# каждый прогон зелёный; 1 — хотя бы один красный (тогда дефект жив: на
# дереве до правки зависание до убийства раннером — TIMEOUT).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
NOVA="$ROOT/nova-cli/target/release/nova"
N="${N:-5}"
FIX="$(basename "$(dirname "$0")")"; FIX="${FIX//-/_}"   # каталог пробы назван по фикстуре
bad=0
for i in $(seq 1 "$N"); do
    rm -rf "$ROOT/target/.nova-cache"
    out="$(NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 timeout 120 "$NOVA" test spec_tests --filter "$FIX" --timeout 20 2>&1)"; rc=$?
    if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -q 'PASS: 1  FAIL: 0'; then
        bad=$((bad+1)); echo "прогон $i: rc=$rc: $(printf '%s' "$out" | grep -E 'TIMEOUT|WRONG|FAIL|error' | head -n 1 | cut -c1-200)"
    fi
done
echo "проба: красных $bad из $N"
[ "$bad" -eq 0 ]
