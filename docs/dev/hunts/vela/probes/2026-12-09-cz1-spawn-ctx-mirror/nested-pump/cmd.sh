#!/usr/bin/env bash
# Проба «nested-pump»: гостевая фикстура `m2211_2048_nested_pump_enclosing_fiber.nv` (`spec_tests/conformance/standalone/`), прогон 3 раза
# из дерева $NOVA_REPO_ROOT. Считает зелёной стороной 3 прохода из 3; TIMEOUT, VIOLATION, иной код — красная.
# Фикстура ловит расхождение зеркала NovaSpawnCtxBase только задев слово состояния; полный
# носитель — проба mirror-drift рядом. Режим: NOVA_GC_INCREMENTAL=0, NOVA_CACHE=0.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
ok=0; bad=0
for i in 1 2 3; do
    if env NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 "$ROOT/nova-cli/target/release/nova" test spec_tests --filter m2211_2048_nested_pump_enclosing_fiber > /dev/null 2>&1; then ok=$((ok+1)); else bad=$((bad+1)); fi
done
echo "nested-pump: свойство держится $ok из 3, нарушено $bad"
[ $bad -eq 0 ]
