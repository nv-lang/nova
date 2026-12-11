#!/usr/bin/env bash
# Проба «detach-cancel-noise» (X5, 2026-12-11): detach, отменённый по
# исчертании срока выхода, не печатает «detach orphan fiber error
# (LogAndDrop): scope cancelled». Два носителя — exit_detach_grace_parked и
# exit_detach_grace_work (у exit_detach_grace_blocked строки не было: там
# нет safepoint). RUNS запусков на носитель; печатает, сколько запусков
# принесли строку и сколько напечатали отчёт выхода. Выход 0 — строка не
# напечатана ни разу. «Дефект жив» — дерево до f2bb4fcd3.
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
RUNS="${RUNS:-10}"
NOVA="$ROOT/nova-cli/target/release/nova"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
rc=0
for f in parked work; do
  src="$ROOT/spec_tests/conformance/standalone/exit_detach_grace_$f.nv"
  "$NOVA" build "$src" -o "$BIN/$f" >/dev/null 2>&1 || { echo "проба: сборка $f не удалась"; exit 1; }
  noise=0; report=0
  for i in $(seq 1 "$RUNS"); do
    NOVA_EXIT_GRACE_MS=300 timeout 20 "$BIN/$f" 2>"$BIN/$f.err" >/dev/null
    grep -q "detach orphan fiber error (LogAndDrop): scope cancelled" "$BIN/$f.err" && noise=$((noise+1))
    grep -q "did not finish within the exit grace" "$BIN/$f.err" && report=$((report+1))
  done
  echo "$f: строка шума $noise/$RUNS; отчёт выхода $report/$RUNS"
  [ "$noise" -eq 0 ] && [ "$report" -eq "$RUNS" ] || rc=1
done
exit $rc
