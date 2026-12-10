#!/usr/bin/env bash
# Проба «wake-latency»: задержка «будящий опубликовал -> пробуждённый
# стартовал», 10 000 проб, p50/p99/p999/max в наносекундах (часы — uv_hrtime).
# Выход 0 — распечатаны три строки LAT: (а) домашний воркер свободен,
# (б) оба воркера заняты файберами, которые уступают через runtime.yield(),
# (в) оба воркера заняты файберами БЕЗ точек приостановки: эта конфигурация
# на дереве пробы не завершается (пробуждённый не стартует) — таймаут 30 с
# считается ответом, а не ошибкой пробы. Числа — в отчёте нити, не в каноне.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$ROOT/docs/dev/hunts/vela/probes/2026-12-08-w6-mech/wake-latency"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
one() { # $1 = имя, $2 = BUSY, $3 = YIELD, $4 = таймаут секунд
    mkdir -p "$BIN/$1"
    sed "s/@BUSY@/$2/; s/@FLOOD@/0/; s/@YIELD@/$3/" "$HERE/wake_latency.template.nv" > "$BIN/$1/probe.nv"
    "$ROOT/nova-cli/target/release/nova" build "$BIN/$1/probe.nv" -o "$BIN/$1/probe" >/dev/null 2>&1 || { echo "проба: сборка $1 не удалась"; return 1; }
    NOVA_MAXPROCS=2 timeout "$4" "$BIN/$1/probe" 2>/dev/null | grep '^LAT' || echo "LAT $1: не завершилась за $4 с (NOVA_MAXPROCS=2)"
}
one idle 0 0 60
one busy-yielding 2 1 120
one busy-no-safepoint 2 0 30
