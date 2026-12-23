#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Real machines, isolated evidence, recording runner. No network or workers.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${1:?pilot}")
mkdir "${2:?new absolute test directory}"
cd "$2"
export PILOT_QUEUE=$PWD/series.test
mkdir -p series.test managed.first/{run/wave-2,verified}
echo "$PWD/managed.first" > series.test/current
printf '#!/bin/sh\necho "$1" >> delivered\n' > runner
chmod +x runner
cd managed.first
echo base > base
echo L010 > focus.key
printf 'next\tTransportFailure\n' > run/decision
echo 'compatibility failure' > blocker.log
echo refusal > verified/L010-current.log
printf 'L010\ta\tb\tc\treject\treject\t0\nL011\td\te\tf\treject\treject\t0\n' > verified/results.tsv
proof=$(sha256sum base focus.key run/decision blocker.log verified/results.tsv verified/L010-current.log |
    cut -c1-64 | tr -d '\n' | sha256sum | cut -c1-64)
cd ..
printf 'initial\t0\nidle\t1\nfailed\t0\nstop\t0\nonce\t0\nobserved\t1\nready\t1\ncovered\t0\ninput/source\tgit\ninput/decision\tTransportFailure\n' > facts
series=$here/machines/series.alula.md
check() {
    : > delivered
    "$pilot" --supervise "$series" "$here/registry/observer.md" facts "$PWD/runner" > result
    printf '%s\n' "$1" | cmp - delivered
    grep -Fxq $'next\t'"$1" result
    if [[ $1 == Stop ]]; then ! grep -Fxq $'receipt\t1' result; return; fi
    grep -Fxq $'receipt\t0' result
}
focus() {
    printf 'valid\t1\npinned\t1\nexternal\t0\nemitted\t%s\ninput/key\t%s\ninput/file\tfile\ninput/owner\tthr_test\n' "$1" "$2" > snapshot
    "$pilot" --publish "$here/machines/focus.alula.md" "$here/registry/focus.md" snapshot \
        required "$PWD/$3.required" owner "$PWD/$3.owner" > result
    grep -Fxq "$4" "$3.required"
}
check Wait
ticket=series.test/queue.tsv
printf 'managed.first\tL010\tL011\t%s\tdependency\t-\n' "$proof" > "$ticket"
check Park
focus 0 L010 parked L011
sed -i 's/L011/L010/' "$ticket"
check Wait
sed -i 's/L010\tL010/L010\tL011/' "$ticket"
for f in accepted run/wave-2/candidate.patch; do
    touch "managed.first/$f"
    check Wait
    rm "managed.first/$f"
done
cp managed.first/blocker.log saved
echo stale >> managed.first/blocker.log
check Wait
mv saved managed.first/blocker.log
sed -i 's/idle\t1/idle\t0/' facts
check Wait
sed -i 's/idle\t0/idle\t1/;s/stop\t0/stop\t1/' facts
check Stop
sed -i 's/stop\t1/stop\t0/' facts
check Park
test ! -e managed.first/accepted
sed '/^| blocked == alternate/d; /^| !listed(held, blocked)/d' "$series" > mutant
series=$PWD/mutant
sed -i 's/L011/L010/' "$ticket"
check Park
sed -i 's/L010\tL010/L010\tL011/' "$ticket"
mkdir -p managed.second/verified
cp managed.first/verified/results.tsv managed.second/verified/
echo "$PWD/managed.second" > series.test/current
sed -i "s/-$/$proof/" "$ticket"
focus 0 L011 unfinished L011
sed -i '/^L011/s/reject\t0/C\t0/' managed.second/verified/results.tsv
focus 1 L011 resumed L010
sed -i "s/$proof$/-/" "$ticket"
printf "L012\tx\ty\tz\treject\treject\t0\n" >> managed.second/verified/results.tsv
focus 1 L011 independent L012
echo 'PASS park, stale proof, conflicting receipt, candidate, busy, stop, mutation, resume after completion'
