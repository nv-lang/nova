#!/usr/bin/env bash
# Проба «codegen-cleanup-shapes»: две формы очистки consume, которые проходят
# `nova check` и падают в C-компиляции. Выход 0 — обе ещё падают с названной
# ошибкой (дефект жив); 1 — иначе (тогда записи реестра закрываются).
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
HERE="$ROOT/docs/dev/hunts/vela/probes/2026-12-08-w6-mech/codegen-cleanup-shapes"
live=0
check() { # $1 = файл, $2 = подстрока ошибки C
    local log; log="$(mktemp)"
    if ! "$ROOT/nova-cli/target/release/nova" check "$HERE/$1" >"$log" 2>&1; then
        echo "проба: $1 больше не проходит nova check — прочитать диагностическую строку:"; tail -3 "$log"; rm -f "$log"; return
    fi
    if "$ROOT/nova-cli/target/release/nova" test "$HERE/$1" >"$log" 2>&1; then
        echo "проба: $1 собирается и проходит — дефект не воспроизводится"
    elif grep -q "$2" "$log"; then
        echo "проба: $1 падает в C-компиляции: $2"; live=$((live+1))
    else
        echo "проба: $1 падает с другой ошибкой:"; tail -3 "$log" | cut -c1-200
    fi
    rm -f "$log"
}
check fn_field_call.nv "called object type 'void \*'"
check lambda_self_in_cleanup.nv "use of undeclared identifier 'nova_self'"
[ "$live" -eq 2 ]
