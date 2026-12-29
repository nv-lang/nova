#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# No live go. Exercise the storage boundary and refuse a different runner
# before reserving a worker or dispatching a BB action.
set -euo pipefail
pilot=$(realpath "${1:?target/pilot}")
cli=$(realpath "${2:?target/alula}")
here=${pilot%/target/pilot}
mkdir -m 700 "${3:?empty scratch root}"
cd "$3"
git init -q repo
mkdir series.seed series.other
export PILOT_SERIES_EXECUTOR="$(sha256sum < "$pilot" | cut -d' ' -f1)-$(sha256sum < "$cli" | cut -d' ' -f1)"
boot() {
    "$pilot" --storage "$here/machines/boot.alula.md" "$here/registry/series.md" "$PWD" thr_fake "$PWD/$1" "$PWD/repo"
}
boot series.seed > result
test "$(cat series.seed/executor.pin)" = "$PILOT_SERIES_EXECUTOR"
cp thr_fake.series original
PILOT_SERIES_EXECUTOR=changed
if boot series.other > result; then exit 1; fi
grep -Fq 'original executor' result
cmp original thr_fake.series
mv series.seed/executor.pin saved
if boot series.other > result; then exit 1; fi
grep -Fq 'original executor' result
cmp original thr_fake.series
test ! -e series.other/executor.pin
export PILOT_EXECUTOR_CLI="$PWD/no-cli"
for failure in missing wrong; do
    if "$pilot" --cycle "$PWD/plan" "$PWD/run" > result; then exit 1; fi
    grep -Fq 'executor' result
    test ! -e run
    printf '#!/bin/sh\necho "alula 0.37.0 (old)"\n' > no-cli
    chmod 700 no-cli
done
echo 'PASS new series pin, incompatible executor and old series isolation'
