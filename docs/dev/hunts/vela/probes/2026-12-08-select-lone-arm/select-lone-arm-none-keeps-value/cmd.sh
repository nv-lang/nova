#!/usr/bin/env bash
# Проба «select-lone-arm-none-keeps-value»: собрать пробу из дерева $NOVA_REPO_ROOT и запустить. Фикстура — гостья из spec_tests/conformance/standalone/.
# Выход 0 — ожидаемый исход; 1 — нарушение (в том числе висение: код 124).
# Никакого собранного бинаря не несёт.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
cd "$ROOT" || exit 9
"$ROOT/nova-cli/target/release/nova" build "$ROOT/spec_tests/conformance/standalone/select_lone_arm_none_keeps_value.nv" -o "$BIN/probe" >/dev/null 2>&1 || { echo "проба: сборка не удалась"; exit 1; }
ok=0
for i in 1 2 3 4 5 6 7 8 9 10; do
    out="$(timeout 20 "$BIN/probe" 2>&1)"; rc=$?
    [ "$rc" -ne 124 ] || { echo "проба: висение (прогон $i)"; exit 1; }
    [ "$rc" -eq 0 ] || { echo "проба: код $rc"; exit 1; }
    printf '%s' "$out" | grep -qF 'drained Some(7)' || { echo "проба: значение съедено ветвью None: $out"; exit 1; }
    printf '%s' "$out" | grep -qF 'closed seen' || { echo "проба: ветвь None не сработала: $out"; exit 1; }
    ok=$((ok+1))
done
echo "проба ok ($ok из 10)"
