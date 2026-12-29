#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Real Process and worker. Lose one response only after the effect happened.
set -euo pipefail
export PILOT_BIN=${1:?absolute pilot} real=${2:?absolute alula}
mkdir -m 700 "${3:?new scratch directory}"
cd "$3"
git init -q repo
echo base > repo/tracked
git -C repo add -- tracked
echo 'Seed the Process replay fixture' > message
git -C repo commit -qs -F "$PWD/message" --only -- tracked
export PILOT_BASE=$(git -C repo rev-parse HEAD)
export PILOT_EXECUTOR_CLI=$PWD/cli PILOT_REPO=$PWD/repo
cat > cli <<'CLI'
#!/bin/bash
set -eu
if [[ $1 == resume && -f "$PILOT_ROOT/drop" ]]; then
    "$real" "$@" > answer
    rm "$PILOT_ROOT/drop"
    exit 1
fi
exec "$real" "$@"
CLI
cat > checker <<'CHECK'
#!/bin/sh
echo run >> "$1/runs"
if [ "$2" = truncate ]; then head -c 65537 /dev/zero; exit 0; fi
printf out
printf err >&2
exit "$2"
CHECK
chmod 700 checker cli
verify() {
    local rc=0
    "$PILOT_BIN" --worker verify 0 0 1 none low || rc=$?
    test "$rc" = "$1"
    test "$(wc -l < "$PILOT_ROOT/runs")" = 1
    if [[ $1 == 2 ]]; then
        grep -Fxq "Unknown process result for $PWD/checker" "$PILOT_ROOT/verify.log"
    else
        printf outerr | cmp - "$PILOT_ROOT/verify.log"
    fi
}
for code in 0 7 255 truncate; do
    export PILOT_ROOT=$PWD/root-$code
    mkdir -p "$PILOT_ROOT/plan"
    printf '%s\t%s\t%s\n' "$PWD/checker" "$PILOT_ROOT" "$code" > "$PILOT_ROOT/plan/accept"
    if [[ $code == truncate ]]; then verify 2; verify 2; continue; fi
    touch "$PILOT_ROOT/drop"
    verify 2
    verify "$code"
    verify "$code"
    dir=$PILOT_ROOT/verify.log.process-1
    mv "$dir/.alula" "$dir/held"
    verify 2
    test ! -e "$dir/.alula/$(head -1 "$dir/executor.pin")"
    mv "$dir/held" "$dir/.alula"
    mv "$dir/executor.pin" "$dir/preserved.pin"
    verify 2
    test ! -e "$dir/executor.pin"
    mv "$dir/preserved.pin" "$dir/executor.pin"
    for field in tree grant.json input.json executor.pin executor.toml machine.md registry.md output; do
        cp "$dir/$field" original
        printf x >> "$dir/$field"
        verify 2
        mv original "$dir/$field"
    done
    echo changed > repo/tracked
    verify 2
    echo base > repo/tracked
    verify "$code"
done
echo 'PASS Process replay, lost reply, changed bundle, exit codes and truncation'
