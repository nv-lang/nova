#!/usr/bin/env bash
# Проба «latch-ready-not-written» отчёта 2026-12-08-rs2-wait-nodes: саботаж одного места, носитель — countdown_latch_state_after_timeout.nv.
# Выход 0 — саботаж пойман (носитель красный); 1 — носитель слеп; 2 — зонд не сработал.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../run_sabotage.sh" sync_countdown_latch.h countdown_latch_state_after_timeout 'countdown latch state after timeout ok' "$HERE/sabotage.py"
