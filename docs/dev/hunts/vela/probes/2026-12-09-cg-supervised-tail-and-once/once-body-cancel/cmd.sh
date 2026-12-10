#!/usr/bin/env bash
# Проба «once-body-cancel» (контроль, нить CG 2026-12-09): тело
# `OnceCell.get_or_init` / `Lazy.force`, вышедшее броском CANCEL, отравляет
# клетку и перевыбрасывается тем же CANCEL. Носители — фикстуры корпуса
# `oncecell_body_cancelled_poison`, `lazy_body_cancelled_poison`. RUNS
# запусков раннером; печатает PASS и FAIL по каждой.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-3}"
NOVA="$ROOT/nova-cli/target/release/nova"
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
rc=0
for f in oncecell_body_cancelled_poison lazy_body_cancelled_poison; do
  pass=0; fail=0
  for i in $(seq 1 "$RUNS"); do
    rm -rf "$ROOT/target/.nova-cache"
    if "$NOVA" test spec_tests --filter "$f" >/dev/null 2>&1; then pass=$((pass+1)); else fail=$((fail+1)); fi
  done
  echo "$f: PASS $pass/$RUNS; FAIL $fail/$RUNS"
  [ "$fail" -ne 0 ] && rc=1
done
exit "$rc"
