#!/usr/bin/env bash
# Проба «mpmc-ring-stress»: стресс-носитель заморозки MPMC, 20 прогонов.
# Фикстура — гостья из spec_tests/conformance/standalone/. Выход 0 — все 20
# пройдены; 1 — есть непройденные (висение — таймаут — и есть дефект на дереве
# без исправления). NOVA_MAXPROCS действует на все прогоны.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
ok=0; bad=0
for i in $(seq 1 20); do
  "$ROOT/nova-cli/target/release/nova" test spec_tests --filter nvchan_mpmc_ring_stress --timeout 20 > /dev/null 2>&1 && ok=$((ok+1)) || bad=$((bad+1))
done
echo "проба: пройдено $ok из 20, не пройдено $bad"
[ $bad -eq 0 ]
