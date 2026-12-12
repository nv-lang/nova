#!/usr/bin/env bash
# Проба «trailing-placement»: три размещения последнего выражения тела
# `supervised` на одном носителе (`supervised_trailing_parfor_placement`):
# оператор — до join; значение области употреблено — после join (D414 §4);
# unit-хвост — до join. RUNS запусков раннером; печатает PASS и FAIL.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-3}"
NOVA="$ROOT/nova-cli/target/release/nova"
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
pass=0; fail=0
for i in $(seq 1 "$RUNS"); do
  rm -rf "$ROOT/target/.nova-cache"
  if "$NOVA" test spec_tests --filter supervised_trailing_parfor_placement >/dev/null 2>&1; then pass=$((pass+1)); else fail=$((fail+1)); fi
done
echo "PASS $pass/$RUNS; FAIL $fail/$RUNS"
[ "$fail" -eq 0 ]
