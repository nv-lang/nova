#!/usr/bin/env bash
# Пробы охоты 2026-12-17: ожидания запросов (CancelToken.wait,
# AppEvents.wait_shutdown_request) под структурной отменой и счётчики стража
# дисциплины ожидания на ленивом обработчике сигналов.
# Собрать каждую пробу из дерева $NOVA_REPO_ROOT и запустить N раз (по
# умолчанию 5) при 1 и 4 воркерах. Считает прогоны с ожидаемой строкой и без
# VIOLATION. «нарушено N из N» — свойство не держится (RED на этой базе).
#   request-wait-cancel-child-body   — дитя ждёт чужой токен, область отменили (база RED)
#   request-wait-cancel-direct-body  — то же в теле владельца области
#   request-wait-completes-control   — контроль: ожидание завершено своим событием, код после него идёт
#   shutdown-wait-cancel-child-body  — ожидание запроса остановки в теле дитяти (база RED)
#   shutdown-wait-cancel-direct-body — то же в теле владельца области
# Все прогоны: NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${1:-5}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
HERE="$(cd "$(dirname "$0")" && pwd)"
NOVA="$ROOT/nova-cli/target/release/nova"
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
for p in request-wait-cancel-child-body request-wait-cancel-direct-body request-wait-completes-control shutdown-wait-cancel-child-body shutdown-wait-cancel-direct-body; do
  want="$(grep -m1 '^// EXPECT_STDOUT' "$HERE/$p/$p.nv" | sed 's|^// EXPECT_STDOUT ||')"
  if ! "$NOVA" build "$HERE/$p/$p.nv" -o "$BIN/$p" >"$BIN/$p.build" 2>&1; then
    echo "$p: сборка не удалась"; head -5 "$BIN/$p.build"; continue
  fi
  for mp in 1 4; do
    ok=0; bad=0
    for i in $(seq 1 "$N"); do
      out="$(NOVA_MAXPROCS=$mp timeout 20 "$BIN/$p" 2>&1)"; rc=$?
      if [ $rc -eq 0 ] && printf '%s\n' "$out" | grep -qF -- "$want"; then ok=$((ok+1)); else bad=$((bad+1)); fi
    done
    echo "$p (NOVA_MAXPROCS=$mp): свойство держится $ok из $N, нарушено $bad"
  done
done
