#!/usr/bin/env bash
# Проба «merged-os-cu» (process.c): сливной CU std/src/os (d324 + d453, в нём один неудачный спавн)
# Прогоняет CU N раз из дерева $NOVA_REPO_ROOT. Выход 0 — каждый прогон зелёный.
# Оговорка носителя: CU зелёный на дереве ДО правки тоже — дорожка stdout
# принимает любой код выхода, а без нагрузки освобождённый блок не занят.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
NOVA="$ROOT/nova-cli/target/release/nova"
N="${N:-10}"
TMPDIR_ROOT="${TMPDIR_ROOT:-/tmp}"; TMP="$TMPDIR_ROOT/x1-probe-$$"; mkdir -p "$TMP"
bad=0
for i in $(seq 1 "$N"); do
    rm -rf "$ROOT/target/.nova-cache"
    out="$(cd "$ROOT" && TMPDIR="$TMP" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 ulimit -c 0; timeout 300 "$NOVA" test spec_tests std --filter d453 --timeout 60 2>&1)"; rc=$?
    if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -q 'FAIL: 0'; then
        bad=$((bad+1)); echo "прогон $i: rc=$rc: $(printf '%s' "$out" | grep -E 'Assertion|FAIL|error' | head -n 1 | cut -c1-200)"
    fi
done
rm -rf "$TMP"
echo "проба: красных $bad из $N"
[ "$bad" -eq 0 ]
