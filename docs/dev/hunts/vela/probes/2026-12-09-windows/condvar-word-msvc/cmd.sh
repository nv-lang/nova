#!/usr/bin/env bash
# Проба «condvar-word-msvc» отчёта 2026-12-09-windows: носитель — гость mutex_cancel_mask_handoff.nv.
# Разрыв платформ 4 (sync_condvar.h: файбер не может взять слово cv->mu под MSVC):
# на дереве, где дефект жив, фикстура виснет (TIMEOUT).
# Выход 0 — носитель зелёный; 1 — красный; 2 — не Windows или нет среды.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../cmd.sh" mutex_cancel_mask_handoff
