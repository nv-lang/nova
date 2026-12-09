#!/usr/bin/env bash
# Проба «panic-parked-child» отчёта 2026-12-09-windows: наследственное, не исправлено.
# Паника внутри supervised при живом запаркованном ребёнке: процесс виснет, а не выходит.
# Выход 0 — зависание воспроизведено (дефект жив); 1 — процесс вышел; 2 — нет среды.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec bash "$HERE/../cmd.sh" build-run:panic-parked-child
