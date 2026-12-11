#!/usr/bin/env bash
# Профиль x10 задачи 375 (HTTP-часть): пачка из conns соединений, пауза 50 мс.
# argv: label binary port minutes conns [VAR=VALUE ...]
source "$(dirname "$0")/common.sh"
label=$1; bin=$2; port=$3; mins=$4; conns=$5; shift 5
env AGGREGATOR_PORT=$port "$@" X4B_STAT_SECS=30 LD_PRELOAD="$X4B_SHIM" "$bin" > "$S/out/$label.out" 2> "$S/out/$label.err" &
srv=$!
for i in $(seq 1 100); do curl -s -m 2 -o /dev/null http://127.0.0.1:$port/ && break; kill -0 $srv 2>/dev/null || break; sleep 0.2; done
: > "$S/out/$label.curl"
( while kill -0 $srv 2>/dev/null; do
      curl -s -m 5 --parallel --parallel-max $conns $(printf -- '-o /dev/null http://127.0.0.1:%d/ ' $port $(seq $conns)) || echo fail >> "$S/out/$label.curl"
      sleep 0.05
  done ) &
load=$!
end=$((SECONDS + mins * 60))
measure "$label" $srv
while [ $SECONDS -lt $end ] && kill -0 $srv 2>/dev/null; do sleep 120; measure "$label" $srv; done
kill $load $srv 2>/dev/null; wait 2>/dev/null
echo "done $label"
