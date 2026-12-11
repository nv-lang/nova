#!/usr/bin/env bash
# Проба отчёта 2026-12-11-x2-tsan-core, дополнение: детектор гонок на фикстуре-носителе слова
# тестовой дверцы парковки (_nova_test_park_door_state.scope): заметка о
# выходе процесса против close_cb сна драйвера. Красная сторона — коммит правки
# дверцы (bcbc68037), откаченный поверх остальных правок.
#
#   cmd.sh [прогонов, по умолчанию 6]
#
# Сайты: python3 -I classify.py tsan-run-*.log (пара "доступ -> предыдущий доступ").
# Каждый прогон — scripts/tools/tsan-smoke.sh (сборка рантайма пофайлово с
# -fsanitize=thread, живые аннотации minicoro), вывод — в tsan-run-N.log,
# число отчётов TSan — строкой RESULT. Красная сторона — то же на дереве
# без правки дверцы; сайты различает classify.py (в ../tsan-cancel-walk/).
# Секреты не читает; tmp — приватный, чтобы чужая уборка /tmp не рвала прогон.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../../../../.." && pwd)"
N="${1:-6}"
SCR="${SCRATCH_DIR:-$HERE/.scratch}"
mkdir -p "$SCR/tmp"
export TMPDIR="$SCR/tmp"
ulimit -c 0
cd "$ROOT"
FIX=spec_tests/conformance/standalone/io_ready_wins_process_wait.nv
for i in $(seq 1 "$N"); do
  bash scripts/tools/tsan-smoke.sh "$FIX" > "$HERE/tsan-run-$i.log" 2>&1
  rc=$?
  n=$(grep -c 'WARNING: ThreadSanitizer' "$HERE/tsan-run-$i.log")
  echo "RESULT run=$i rc=$rc tsan_reports=$n load=$(cut -d' ' -f1-3 /proc/loadavg)"
done
