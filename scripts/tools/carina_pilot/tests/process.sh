#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Real local history, no remotes. The runner records decisions only.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${1:?pilot}")
mkdir "${2:?new absolute test directory}"
cd "$2"
git init -q
for rev in first second; do
    echo "$rev" > fixture
    git add -- fixture
    echo "Record $rev history fixture" > message
    git -C "$PWD" commit -qs -F message --only -- fixture
done
base=$(git rev-parse HEAD^)
head=$(git rev-parse HEAD)
cp "$here/machines/series.alula.md" machine
registry=$here/registry/observer.md
printf '#!/bin/sh\necho "$1" >> delivered\n' > runner
printf '#!/bin/sh\ntouch wrong-program\nexit 0\n' > git
chmod +x runner git
facts() {
    printf 'initial\t0\nidle\t1\nfailed\t0\nstop\t0\nonce\t0\nobserved\t1\nready\t1\ncovered\t1\n'
    printf 'input/decision\tReadyForIntegrator\ninput/source\tgit\n'
    printf 'input/base\t%s\ninput/head\t%s\ninput/accepted\t%s\n' "$1" "$2" "$3"
}
check() {
    : > delivered
    PATH="$PWD:$PATH" GIT_DIR=/nonexistent timeout 20 "$pilot" --supervise machine "$registry" facts "$PWD/runner" > result
    grep -Fxq $'next\t'"$1" result
    printf '%s\n' "$1" | cmp - delivered
    if [[ $2 == absent ]]; then
        if grep -q '^status' result; then exit 1; fi
    else
        grep -Fxq $'status\t'"$2" result
    fi
    test ! -e wrong-program
}
facts "$base" "$head" "$head" > facts
check Next 0
"$pilot" --supervise machine "$registry" facts > replay
grep -Fxq $'next\tWait' replay
grep -Fxq $'status\t257' replay
facts "$head" "$base" "$base" > facts
check Wait 1
facts "$base" "$head" "$base" > facts
check Wait absent
facts "$head" "$head" "$head" > facts
check Wait absent
facts "$(printf '%040d' 0)" "$head" "$head" > facts
check Wait 128
facts '--help' "$head" "$head" > facts
check Wait 257
facts "$base" "$head" "$head" > facts
echo -e 'ancestor\t1' >> facts
check Fault absent
facts "$base" "$head" "$head" > facts
sed -i 's/"git.ancestor"/"unregistered"/' machine
check Wait 257
# Mutating the history predicate must release the reverse edge in the double.
cp "$here/machines/series.alula.md" machine
sed -i 's/status == 0/status == 1/' machine
facts "$head" "$base" "$base" > facts
check Next 1
echo 'PASS real Git, reverse edge, stale receipt, unchanged HEAD, missing object, bad argv, mixed proofs, replay and mutation'
