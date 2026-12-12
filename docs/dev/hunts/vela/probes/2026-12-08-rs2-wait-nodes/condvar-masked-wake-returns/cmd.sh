#!/usr/bin/env bash
# Проба «condvar-masked-wake-returns» отчёта 2026-12-08-rs2-wait-nodes: правило перепарковки Condvar
# откачено к поведению базы (пустое пробуждение возвращает из ожидания); носитель — masked_cancel_condvar_wait_for.nv.
# Выход 0 — носитель красный под откатом (правило держит его); 1 — слеп; 2 — зонд не сработал.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../run_sabotage.sh" sync_condvar.h masked_cancel_condvar_wait_for 'masked cancel condvar wait for ok' "$HERE/sabotage.py" 5
