#!/usr/bin/env bash
# Проба «interp-overflow-msvc» отчёта 2026-12-09-windows: наследственное, не исправлено.
# Минимальная программа: println("v=${x}") для int паникует «integer overflow: +» под MSVC
# (на дереве до переделки 91266613e — то же). Для сравнения именованные int складываются без паники.
# Выход 0 — паника воспроизведена (дефект жив); 1 — не воспроизведена; 2 — нет среды.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../cmd.sh" build-run:interp-overflow-msvc
