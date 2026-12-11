#!/usr/bin/env bash
# Одна длинная фаза выделений без парковок (phase_garbage, phase_keep):
# GCSTAT каждые 2 с, одна принудительная полная сборка на X4B_GCONCE-й секунде.
# argv: label binary seconds [VAR=VALUE ...]
source "$(dirname "$0")/common.sh"
label=$1; bin=$2; secs=$3; shift 3
X4B_STAT_SECS=2 X4B_GCONCE=$((secs - 4)) env "$@" LD_PRELOAD="$X4B_SHIM" timeout $((secs + 2)) "$bin" > "$S/out/$label.out" 2> "$S/out/$label.err"
echo "== $label: $(tail -1 "$S/out/$label.out")"
grep -E "^(GCSTAT|GCONCE)" "$S/out/$label.err" | cut -c1-200
