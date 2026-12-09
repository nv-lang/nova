#!/usr/bin/env bash
# Проба «word-sleep-build» отчёта 2026-12-09-windows: носитель — гость mutex_unlock_removes_waiter.nv.
# Разрывы платформ 1–3 (sync.h: блок сна на слове, synchronization.lib, nanosleep дверей):
# на дереве, где дефект жив, рантайм не собирается (CC-FAIL).
# Выход 0 — носитель зелёный; 1 — красный; 2 — не Windows или нет среды.
# Гость — запись фикстуры на дереве охоты; гоняется носитель корпуса тем же именем.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../cmd.sh" mutex_unlock_removes_waiter
