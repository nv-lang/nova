#!/usr/bin/env bash
# Проба «thread-probe-zero-cpu» отчёта 2026-12-09-windows: носитель — гость thread_waiter_bounded.nv.
# Разрыв платформ 5 (sync_primitives.h: нулевое CPU потока прочитано как «замок получен»):
# на дереве, где дефект жив, фикстура печатает строку VIOLATION.
# Выход 0 — носитель зелёный; 1 — красный; 2 — не Windows или нет среды.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../cmd.sh" thread_waiter_bounded
