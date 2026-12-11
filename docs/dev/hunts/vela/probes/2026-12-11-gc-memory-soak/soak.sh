#!/usr/bin/env bash
# Профиль Канопуса на простом TCP-сервере sink.nv (3 запроса curl раз в 5 с,
# новое соединение на запрос; X4B_IDLE=1 -- без нагрузки).
# argv: label binary minutes [VAR=VALUE ...]
source "$(dirname "$0")/common.sh"
label=$1; bin=$2; mins=$3; shift 3
env "$@" X4B_STAT_SECS=60 LD_PRELOAD="$X4B_SHIM" "$bin" > "$S/out/$label.out" 2> "$S/out/$label.err" &
srv=$!
for i in $(seq 1 50); do grep -q READY "$S/out/$label.out" 2>/dev/null && break; sleep 0.2; done
port=$(grep -o "READY [0-9]*" "$S/out/$label.out" | cut -d' ' -f2)
[ -n "$port" ] || { echo "no READY ($label)"; kill $srv; exit 1; }
( while kill -0 $srv 2>/dev/null; do
      for r in 1 2 3; do curl -s -m 5 -o /dev/null http://127.0.0.1:$port/ || echo fail >> "$S/out/$label.curl"; done
      sleep 5
  done ) &
load=$!
[ -n "${X4B_IDLE:-}" ] && kill $load 2>/dev/null
end=$((SECONDS + mins * 60))
measure "$label" $srv
while [ $SECONDS -lt $end ] && kill -0 $srv 2>/dev/null; do sleep 300; measure "$label" $srv; done
kill $load $srv 2>/dev/null; wait 2>/dev/null
echo "done $label"
