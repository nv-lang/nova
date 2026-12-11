#!/usr/bin/env bash
# Проба «test-build-missing-dir» (раннер, nova test-build): каталог nova_tests-<pid> не создан
# Прогоняет `nova test-build` N раз из дерева $NOVA_REPO_ROOT. Выход 0 —
# каждая сборка удалась; 1 — хотя бы одна с CODEGEN-FAIL «failed to write
# …/nova_tests-<pid>/<имя>.c: No such file or directory»: каталог раннер не
# создал. Не зависит от TMPDIR (с обычным /tmp то же). Тот же файл через
# `nova test … --filter` собирается.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
NOVA="$ROOT/nova-cli/target/release/nova"
N="${N:-3}"
FIX="${1:-spec_tests/conformance/standalone/io_ready_wins_process_wait.nv}"
cd "$ROOT"; bad=0
for i in $(seq 1 "$N"); do
    rm -rf target/.nova-cache
    out="$(NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 ulimit -c 0; timeout 300 "$NOVA" test-build "$FIX" 2>&1)"; rc=$?
    if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -q 'FAIL: 0'; then
        bad=$((bad+1)); echo "прогон $i: rc=$rc: $(printf '%s' "$out" | grep -E 'failed to write|CODEGEN-FAIL' | head -n 1 | cut -c1-220)"
    fi
done
echo "проба: красных $bad из $N"
[ "$bad" -eq 0 ]
