#!/usr/bin/env bash
# Проба «vela_sleep_rule_token» (правило В7, runtime.c, сайт _worker_wake_send):
# прогон фикстуры spec_tests/conformance/standalone/vela_sleep_rule_token.nv
# N раз (по умолчанию 5) из дерева $NOVA_REPO_ROOT. Выход 0 — все прогоны
# прошли. SABOTAGE=1: перед прогоном в runtime.c убирается проверка токена в
# _worker_decide_sleep (обмен остаётся), файл восстанавливается при любом
# выходе; ожидание — висение в каждом прогоне (TIMEOUT), выход 0, если так.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${N:-5}"
RT="$ROOT/compiler-codegen/nova_rt/runtime.c"
KEY='if (__atomic_exchange_n(&w->wake_token, 0, __ATOMIC_ACQ_REL) != 0) return false;'
restore() { if [ -n "${BAK:-}" ] && [ -f "$BAK" ]; then cp "$BAK" "$RT"; fi; }
if [ "${SABOTAGE:-0}" = "1" ]; then
    BAK="$(mktemp)"; trap restore EXIT
    cp "$RT" "$BAK"
    sed -i "s|$KEY|(void)__atomic_exchange_n(\&w->wake_token, 0, __ATOMIC_ACQ_REL);|" "$RT"
    cmp -s "$RT" "$BAK" && { echo "проба: саботаж не применился (строка проверки токена не найдена)"; exit 1; }
fi
pass=0; fail=0
for _ in $(seq 1 "$N"); do
    rm -rf "$ROOT/target/.nova-cache"
    if NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" test spec_tests --filter vela_sleep_rule_token 2>&1 \
            | sed 's/\x1b\[[0-9;]*m//g' | grep -qE '^PASS +spec_tests/conformance/standalone/vela_sleep_rule_token'; then
        pass=$((pass + 1)); else fail=$((fail + 1)); fi
done
[ "${SABOTAGE:-0}" = "1" ] && restore && trap - EXIT
if [ "${SABOTAGE:-0}" = "1" ]; then
    [ "$fail" -eq "$N" ] || { echo "проба: саботаж — красных $fail из $N (ожидалось $N)"; exit 1; }
    echo "саботаж: красный $fail из $N"; exit 0
fi
[ "$fail" -eq 0 ] || { echo "проба: красных $fail из $N"; exit 1; }
echo "проба ok: $pass из $N"
