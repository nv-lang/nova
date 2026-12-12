#!/usr/bin/env bash
# Проба «condvar-timer-outcome-missing» отчёта 2026-12-08-rs2-wait-nodes: саботаж одного места, носитель — condvar_state_after_timeout.nv.
# Выход 0 — саботаж пойман (носитель красный); 1 — носитель слеп; 2 — зонд не сработал.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../run_sabotage.sh" sync_condvar.h condvar_state_after_timeout 'condvar state after timeout ok' "$HERE/sabotage.py"
