#!/usr/bin/env bash
# Проба «masked-cancel-sites»: 18 фикстур корпуса «отмена под маской» (по одной
# на переведённое ожидание) одним фильтром. Выход 0 — все зелёные; 1 — иначе.
# Доказательство в обе стороны — в сообщении коммита фикстур: на дереве до
# фикса d2a13afa2 краснеют 16 из 18, две дверные (двери там ещё нет) — краснеют
# на сломанном условии nova_sync_wait_handoff.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
"$ROOT/nova-cli/target/release/nova" test spec_tests --filter masked_cancel >/dev/null 2>&1 || {
    echo "проба: есть красная фикстура masked_cancel_*"; exit 1; }
echo "проба ok"
