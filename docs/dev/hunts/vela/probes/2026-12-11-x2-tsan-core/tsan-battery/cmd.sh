#!/usr/bin/env bash
# Проба отчёта 2026-12-11-x2-tsan-core: батарея детектора гонок целиком
# (scripts/guards/tsan_concurrency.sh, 35 фикстур: парка, nvchan, синхронные
# ожидания и отмена под маской) на дереве с правками нити.
#
#   cmd.sh
#
# Вывод — в tsan-battery.log, число чистых фикстур и фикстур с отчётами —
# строкой RESULT. Выход 0 — батарея зелёная.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../../../../.." && pwd)"
SCR="${SCRATCH_DIR:-$HERE/.scratch}"
mkdir -p "$SCR/tmp"
export TMPDIR="$SCR/tmp"
ulimit -c 0
cd "$ROOT"
bash scripts/guards/tsan_concurrency.sh > "$HERE/tsan-battery.log" 2>&1
rc=$?
echo "RESULT rc=$rc clean=$(grep -c 'tsan-smoke: clean' "$HERE/tsan-battery.log") with_reports=$(grep -c 'TSan reports: [1-9]' "$HERE/tsan-battery.log") load=$(cut -d' ' -f1-3 /proc/loadavg)"
exit $rc
