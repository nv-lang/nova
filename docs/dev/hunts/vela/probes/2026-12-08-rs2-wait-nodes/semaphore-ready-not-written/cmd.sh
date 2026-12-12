#!/usr/bin/env bash
# Проба «semaphore-ready-not-written» отчёта 2026-12-08-rs2-wait-nodes: саботаж одного места, носитель — semaphore_state_after_timeout.nv.
# Выход 0 — саботаж пойман (носитель красный); 1 — носитель слеп; 2 — зонд не сработал.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../run_sabotage.sh" sync_semaphore.h semaphore_state_after_timeout 'semaphore state after timeout ok' "$HERE/sabotage.py"
