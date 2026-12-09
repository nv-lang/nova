#!/usr/bin/env bash
# Carrier runs for the deferred park-unlock TLS pair (report 2026-12-09-tl-park-unlock-tls-slot).
#   run_cells.sh <dir with binaries> [runs per cell, default 40]
# One process at a time. A hung run is `timeout` 120 s (exit 124); the watchdog dump is
# armed (NOVA_WATCHDOG_DUMP_SECS=2 NOVA_WATCHDOG_DUMP_IDLE_SECS=2) and kept for every
# hang. Before each cell the script waits for a 1-minute load below LOAD_MAX (checked
# once a minute, at most LOAD_WAIT_MIN minutes, then the cell runs anyway and the log
# says so). Exit 3 = a binary is missing: nothing was run.
set -uo pipefail
S="${1:?dir}"; N="${2:-40}"
LOAD_MAX="${LOAD_MAX:-24}"; LOAD_WAIT_MIN="${LOAD_WAIT_MIN:-15}"
LOG="$S/run_cells.log"; : > "$LOG"
cd "$S" || exit 2

run() {  # <binary> <maxprocs|0> <run>
  local fx="$1" mp="$2" i="$3"
  [ -f "$fx" ] && [ -x "$fx" ] || { echo "run: no executable $fx" >&2; exit 3; }
  if [ "$mp" = 0 ]; then
    env -u NOVA_MAXPROCS NOVA_WATCHDOG_DUMP_SECS=2 NOVA_WATCHDOG_DUMP_IDLE_SECS=2 NOVA_GC_INCREMENTAL=0 timeout 120 "./$fx" > "out.$i.txt" 2>&1
  else
    NOVA_MAXPROCS="$mp" NOVA_WATCHDOG_DUMP_SECS=2 NOVA_WATCHDOG_DUMP_IDLE_SECS=2 NOVA_GC_INCREMENTAL=0 timeout 120 "./$fx" > "out.$i.txt" 2>&1
  fi
}

wait_load() {
  local tries=0 l
  while :; do
    l=$(cut -d' ' -f1 /proc/loadavg)
    if awk -v l="$l" -v m="$LOAD_MAX" 'BEGIN{exit !(l < m)}'; then echo "$l"; return; fi
    tries=$((tries+1))
    if [ "$tries" -ge "$LOAD_WAIT_MIN" ]; then echo "$l (waited $LOAD_WAIT_MIN min, load stayed above $LOAD_MAX)"; return; fi
    sleep 60
  done
}

for spec in "tls-slot-stress:cell-release-clang/bin" "mpmc-ring-stress:ring-release-clang"; do
  name="${spec%%:*}"; fx="${spec#*:}"
  for mp in 2 4 0; do
    l=$(wait_load)
    ok=0; bad=0; hang=0; i=0
    echo "cell $name MAXPROCS=$mp runs=$N load1=$l start=$(date +%T)" | tee -a "$LOG"
    while [ "$i" -lt "$N" ]; do
      i=$((i+1))
      run "$fx" "$mp" "$i"; rc=$?
      case $rc in
        0)   ok=$((ok+1)); rm -f "out.$i.txt" ;;
        124) hang=$((hang+1)); cp "out.$i.txt" "HANG.$name.MAXPROCS$mp.run$i.txt" ;;
        *)   bad=$((bad+1)); cp "out.$i.txt" "FAIL.$name.MAXPROCS$mp.run$i.rc$rc.txt" ;;
      esac
      [ $((i % 10)) -eq 0 ] && echo "  $i done: ok=$ok fail=$bad hang=$hang load1=$(cut -d' ' -f1 /proc/loadavg) $(date +%T)" | tee -a "$LOG"
    done
    echo "RESULT $name MAXPROCS=$mp ok=$ok fail=$bad hang=$hang" | tee -a "$LOG"
  done
done
echo "ALL DONE $(date +%T)" | tee -a "$LOG"
