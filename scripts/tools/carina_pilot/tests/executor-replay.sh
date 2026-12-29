#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Discard the first completed Agent response, after the real CLI durably
# recorded the result. The BB double in handoff.sh counts every tell.
set -euo pipefail
export pilot=${1:?absolute pilot} real=${2:?absolute alula}
root=${3:?new scratch directory}
mkdir -m 700 "$root"
export PILOT_EXECUTOR_CLI="$root/cli"
cat > "$PILOT_EXECUTOR_CLI" <<'STUB'
#!/bin/bash
set -eu
if [[ $1 != resume ]]; then exec "$real" "$@"; fi
echo "$2" >> resumes
"$real" "$@" > response
if [[ ! -e dropped ]]; then
    touch dropped
    exit 1
fi
cat response
STUB
chmod 700 "$PILOT_EXECUTOR_CLI"
bash "$(dirname "$0")/handoff.sh" "$root/series" "$pilot"
session=$(cat "$root/series/thr_test.series")
dir=$session/send-first/tell.agent
test -s "$dir/receipt"
test -e "$dir/dropped"
test "$(wc -l < "$dir/resumes")" = 2
test "$(sort -u "$dir/resumes" | wc -l)" = 1
cmp "$dir/response" "$dir/completed"
test "$(wc -l < "$root/series/requests")" = 2
echo 'PASS lost Agent reply and one tell per intent'
