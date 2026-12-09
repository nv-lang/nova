#!/usr/bin/env bash
# Проба «driver-sleep-door» (правило В7, driver.c): собрать носитель из дерева
# $NOVA_REPO_ROOT и запустить его N раз (по умолчанию 20) с дверью сна драйвера
# (NOVA_TEST_DRIVER_SLEEP_DOOR=1) и без кэша сборки. Выход 0 — каждый прогон
# завершился кодом 0 и дверь сыграла (строка «a job was published after the
# sleep declaration»); 1 — хотя бы один прогон упал (сон ~1 с: драйвер спал
# сквозь сигнал), повис либо дверь не сыграла (носитель пуст).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-20}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
rm -rf "$ROOT/target/.nova-cache"
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build \
    "$ROOT/docs/dev/hunts/vela/probes/2026-12-09-cz2-v7-guard/driver-sleep-door/driver-sleep-door.nv" \
    --toolchain clang -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
bad=0
for _ in $(seq 1 "$N"); do
    out="$(NOVA_TEST_DRIVER_SLEEP_DOOR=1 NOVA_GC_INCREMENTAL=0 timeout 20 "$BIN/probe" 2>&1)"; rc=$?
    if [ "$rc" -ne 0 ] || ! printf '%s\n' "$out" | grep -q 'a job was published after the sleep declaration'; then
        bad=$((bad + 1)); echo "  красный прогон: код $rc :: $(printf '%s\n' "$out" | tr '\n' ';' | cut -c1-240)"
    fi
done
[ "$bad" -eq 0 ] || { echo "проба: красных прогонов $bad из $N"; exit 1; }
echo "проба ok: $N из $N, дверь сыграла в каждом"
