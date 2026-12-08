#!/usr/bin/env bash
# Проба «barrier-release-skips-wake» отчёта 2026-12-08-rs2-wait-nodes: саботаж одного места, носитель — barrier_round_wakes_all.nv.
# Выход 0 — саботаж пойман (носитель красный); 1 — носитель слеп; 2 — зонд не сработал.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../run_sabotage.sh" sync_barrier.h barrier_round_wakes_all 'barrier round wakes all ok' "$HERE/sabotage.py"
