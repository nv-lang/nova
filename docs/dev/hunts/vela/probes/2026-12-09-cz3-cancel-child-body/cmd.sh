#!/usr/bin/env bash
# Пробы CZ3 (правило V5: отмена — флаг, код после прерванного ожидания не
# исполняется). Собрать каждую пробу из дерева $NOVA_REPO_ROOT и запустить N раз
# (по умолчанию 5). Считает прогоны с ожидаемой строкой и без VIOLATION.
#   cancel-child-body-exits       — дитя спит в вызванной функции: «ran past» (база RED)
#   cancel-child-waits-leave-body — recv / Mutex.lock / accept в теле дитяти (на базе красно плечо I/O)
#   cancel-child-io-fs-waits      — read / write_all / recv_from / FIFO-open в теле дитяти (на откате красны все четыре)
#   once-body-cancel-kind         — Once.call_once с телом, вышедшим по отмене (RED без правки Once)
#   barrier-action-cancel-kind    — действие барьера под ОБЫЧНЫМ Supervisor (не принята, не фикстура)
# «До» — патч откачен `git apply -R` на том же дереве. Все прогоны: NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
N="${1:-5}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
HERE="$(cd "$(dirname "$0")" && pwd)"
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
for p in cancel-child-body-exits cancel-child-waits-leave-body cancel-child-io-fs-waits once-body-cancel-kind; do
  want="$(grep -m1 '^// EXPECT_STDOUT' "$HERE/$p/$p.nv" | sed 's|^// EXPECT_STDOUT ||')"
  if ! "$ROOT/nova-cli/target/release/nova" build "$HERE/$p/$p.nv" -o "$BIN/$p" >"$BIN/$p.build" 2>&1; then
    echo "$p: сборка не удалась"; continue
  fi
  ok=0; bad=0
  for i in $(seq 1 "$N"); do
    out="$(timeout 40 "$BIN/$p" 2>&1)"; rc=$?
    if [ $rc -eq 0 ] && printf '%s\n' "$out" | grep -qF -- "$want" && ! printf '%s\n' "$out" | grep -q VIOLATION; then ok=$((ok+1)); else bad=$((bad+1)); fi
  done
  echo "$p: свойство держится $ok из $N, нарушено $bad"
done
# Действие барьера: носитель не принят, считаем первую строку выхода.
"$ROOT/nova-cli/target/release/nova" build "$HERE/barrier-action-cancel-kind/barrier-action-cancel-kind.nv" -o "$BIN/ba" >/dev/null 2>&1 || { echo "barrier-action-cancel-kind: сборка не удалась"; exit 1; }
kinds=0
for i in $(seq 1 "$N"); do
  out="$(timeout 40 "$BIN/ba" 2>&1)"
  printf '%s\n' "$out" | grep -q 'scope cancelled' && kinds=$((kinds+1))
done
echo "barrier-action-cancel-kind: CANCEL вышел со словом Fail ($kinds из $N)"
# Гонки (не свойство выхода): копия cancel_after_walk_interrupts_waits под
# детектором — три сайта по строкам в отчёте и в реестре.
"$ROOT/nova-cli/target/release/nova" build "$HERE/cancel-after-walk-interrupts-waits/cancel-after-walk-interrupts-waits.nv" -o "$BIN/aw" >/dev/null 2>&1 || echo "cancel-after-walk-interrupts-waits: сборка не удалась"
echo "TSan (по одному прогону; отчёты — норма на слитом дереве, пока три сайта не починены):"
for i in 1 2 3; do
  out="$(cd "$ROOT" && bash scripts/tools/tsan-smoke.sh "$HERE/cancel-after-walk-interrupts-waits/cancel-after-walk-interrupts-waits.nv" 2>&1)"
  echo "  прогон $i: $(printf '%s\n' "$out" | grep -m1 'tsan-smoke: rc=')"
done
