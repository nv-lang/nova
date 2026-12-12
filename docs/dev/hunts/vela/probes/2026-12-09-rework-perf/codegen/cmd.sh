#!/usr/bin/env bash
# Пробы кодогена замыкания bench (реестр 221.1, запись «Кодоген: формы,
# проходящие `nova check` и падающие в C-компиляции», пункты 4–5): каждая
# проходит `nova check` и падает в C-компиляции под `nova bench run`; файл
# none_via_fn.nv — контроль (зелёный). Дерево — $NOVA_REPO_ROOT.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
DIR="$(cd "$(dirname "$0")" && pwd)"
NOVA="${NOVA_BIN:-$ROOT/nova-cli/target/release/nova}"
rc_all=0
for f in nvchan_in_measure none_duration_in_measure none_via_fn; do
    chk=$("$NOVA" check "$DIR/$f.nv" 2>&1 | grep -c "error:")
    out=$(cd "$ROOT" && NOVA_CACHE=0 timeout 120 "$NOVA" bench run "$DIR/$f.nv" --samples 2 --time-budget 1 2>&1); rc=$?
    c=$(printf '%s' "$out" | grep -c " error:")
    first=$(printf '%s' "$out" | grep " error:" | head -1 | sed 's/.*: error: //' | cut -c1-90)
    echo "$f: nova check ошибок=$chk; bench rc=$rc, ошибок C=$c ${first:+— $first}"
done
