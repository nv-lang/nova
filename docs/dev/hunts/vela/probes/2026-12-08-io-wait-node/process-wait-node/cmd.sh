#!/usr/bin/env bash
# Проба «process-wait-node» (правило В2, process.c): прогнать живые тесты std из дерева $NOVA_REPO_ROOT.
# Дочерний процесс: run/wait читает exit по указателю, потоки — по узлу канала трубы.
# Выход 0 — все файлы зелёные; 1 — хотя бы один красный (висение = таймаут
# раннера, и есть дефект).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
NOVA="$ROOT/nova-cli/target/release/nova"
rc_all=0
for f in std/src/os/d453_os_process_run_test.nv std/src/os/proc_streams/proc_streams_test.nv; do
    rm -rf "$ROOT/target/.nova-cache"
    out="$(NOVA_GC_INCREMENTAL=0 timeout 300 "$NOVA" test "$ROOT/$f" --full 2>&1)"
    if printf '%s' "$out" | grep -q 'FAIL: 0'; then
        echo "проба ok: $f"
    else
        echo "проба FAIL: $f"; printf '%s\n' "$out" | tail -6 | cut -c1-300; rc_all=1
    fi
done
exit $rc_all
