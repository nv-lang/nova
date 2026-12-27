#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
set -euo pipefail
pilot=$(realpath "${1:-$(dirname "$0")/../target/pilot}")
pilot_log() { local line; while IFS= read -r line || [[ -n $line ]]; do "$pilot" --stamp "$line"; done; }
line='[06:37:08] [plan] Контекст партии'
[[ $(printf '%s\n' "$line" | pilot_log | pilot_log) == "$line" ]]
[[ $(printf '%s' '[06:37:09] [06:37:08]   | plan' | pilot_log) == '[06:37:08]   | plan' ]]
[[ $(printf '%s' '[23:59:59] [1/2 · 3] stage' | pilot_log) == '[23:59:59] [1/2 · 3] stage' ]]
for raw in '[plan] title' '[25:61:77] text' '[12:34:56]suffix' 'plain'; do
    stamped=$(printf '%s' "$raw" | pilot_log | pilot_log)
    [[ ${stamped:11} == "$raw" ]]
done
echo 'PASS one producer timestamp after forwarding'
