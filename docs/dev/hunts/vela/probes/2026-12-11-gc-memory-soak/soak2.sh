#!/usr/bin/env bash
# Профиль Канопуса на HTTP-примере aggregator (репозитория), 3 запроса GET /
# раз в 5 с, новое соединение на запрос; X4B_IDLE=1 -- без нагрузки.
# argv: label binary port minutes [VAR=VALUE ...]
source "$(dirname "$0")/common.sh"
label=$1; bin=$2; port=$3; mins=$4; shift 4
env AGGREGATOR_PORT=$port "$@" X4B_STAT_SECS=60 LD_PRELOAD="$X4B_SHIM" "$bin" > "$S/out/$label.out" 2> "$S/out/$label.err" &
srv=$!
for i in $(seq 1 100); do curl -s -m 2 -o /dev/null http://127.0.0.1:$port/ && break; kill -0 $srv 2>/dev/null || break; sleep 0.2; done
: > "$S/out/$label.curl"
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
