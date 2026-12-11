#!/usr/bin/env bash
# Проба отчёта 2026-12-11-x2-tsan-core: группы носителей отложенного
# отпирания после того, как обнуление TLS-пары в nova_gopark убрано
# (park, mutex, lock, wake, condvar, supervised, nested, detach, exit,
# cancel, chan).
#
#   cmd.sh [каталог логов, по умолчанию $SCRATCH_DIR/groups]
#
# Группы идут по одной; перед каждой ждёт минутной нагрузки не выше 24
# (не дольше 15 минут). Каждая — `nova test spec_tests std --filter <группа>`
# с NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0, stdout/stderr — в <группа>.log,
# итог — строка RESULT. Выход 0 — все группы прошли, 1 — есть FAIL.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../../../../.." && pwd)"
OUT="${1:-$SCR/groups}"
SCR="${SCRATCH_DIR:-$HERE/.scratch}"
mkdir -p "$OUT" "$SCR/tmp"
export TMPDIR="$SCR/tmp" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
ulimit -c 0
cd "$ROOT"
rc_all=0
for g in park mutex lock wake condvar supervised nested detach exit cancel chan; do
  waited=0
  while awk -v l="$(cut -d' ' -f1 /proc/loadavg)" 'BEGIN{exit !(l>24)}'; do
    [ "$waited" -ge 900 ] && break
    sleep 30; waited=$((waited+30))
  done
  nova-cli/target/release/nova test spec_tests std --filter "$g" > "$OUT/$g.log" 2>&1
  rc=$?
  [ "$rc" -ne 0 ] && rc_all=1
  echo "RESULT group=$g rc=$rc pass=$(grep -c '^PASS: ' "$OUT/$g.log") fail=$(grep -c '^FAIL' "$OUT/$g.log") load=$(cut -d' ' -f1-3 /proc/loadavg)"
done
exit $rc_all
