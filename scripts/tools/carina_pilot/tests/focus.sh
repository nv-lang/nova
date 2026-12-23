#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Exercise the focus supervisor against its host contract. No bb, no workers.
# Usage: focus.sh <pilot> <new absolute test directory>
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
exe=$(realpath "${1:?pilot}")
out=${2:?new absolute test directory}
[[ $2 == /* && ! -e $2 ]] || { echo "second argument must be a new absolute path" >&2; exit 2; }
mkdir "$out"
cd "$out"
out=$PWD
cp "$here/machines/focus.alula.md" machine
cp "$here/registry/series.md" registry

# Bit i of a snapshot is the value of keys[i].
keys=(pinned emitted external valid)

# write_facts SNAPSHOT OMITTED_KEY: the facts of a snapshot, one key left out.
write_facts() {
    local i
    for i in "${!keys[@]}"; do
        if [[ ${keys[i]} == "$2" ]]; then continue; fi
        printf '%s\t%d\n' "${keys[i]}" "$(( $1 >> i & 1 ))"
    done
}

# The contract, restated: the decision for a complete snapshot.
oracle() {
    local pinned=$(( $1 & 1 )) emitted=$(( $1 >> 1 & 1 )) external=$(( $1 >> 2 & 1 ))
    if (( ! ( $1 & 8) )); then echo Fault
    elif (( ! pinned )); then
        if (( emitted || external )); then echo Fault; else echo Choose; fi
    elif (( emitted )); then
        if (( external )); then echo Fault; else echo Completed; fi
    elif (( external )); then echo Deferred
    else echo Keep; fi
}

cat > runner <<'RUN'
#!/bin/sh
printf '%s\n' "$1" >> journal
RUN
chmod +x runner
: > journal

fail() {
    echo "FAIL $* (rc=$rc decision=[$decision])" >&2
    cat stdout stderr >&2
    exit 1
}

run() {
    local issued
    rc=0
    timeout 20 "$exe" --supervise "$out/machine" "$out/registry" "$out/facts" "${@}" > stdout 2> stderr || rc=$?
    issued=$(grep -a '^next' stdout || true)
    decision=${issued#next$'\t'}
}

# Check the decision and the exact number of external actions.
check() {
    local before
    printf '%b' "$1" > facts
    before=$(wc -l < journal)
    run ${2:+"$2"}
    [[ $rc == "$4" && $decision == "$3" ]] || fail "expected $3 / $4 for [$1]"
    if [[ -n $2 && $rc == 0 ]]; then
        [[ $(wc -l < journal) == $((before + 1)) && $(tail -n 1 journal) == "$decision" ]] ||
            fail "wrong delivery for [$1]"
    else
        [[ $(wc -l < journal) == "$before" ]] || fail "unexpected delivery"
    fi
}

# Every state must be reachable, or the loop below proves nothing.
for bits in {0..15}; do echo "$(oracle "$bits")"; done | sort -u > states
printf '%s\n' Choose Completed Deferred Fault Keep | sort > wanted
cmp states wanted || { echo "oracle does not cover every state" >&2; exit 1; }

for bits in {0..15}; do
    facts=$(write_facts "$bits" '')
    expected=$(oracle "$bits")
    check "$facts" "$out/runner" "$expected" 0
    check "$(write_facts "$bits" '' | tac)" "$out/runner" "$expected" 0
done
echo "PASS 16 snapshots with any line order"

for missing in "${keys[@]}"; do
    for bits in 1 2 4 5 6 9 14; do
        check "$(write_facts "$bits" "$missing")" "$out/runner" Fault 0
    done
done
echo "PASS incomplete snapshots"

# Mutated facts: the bit domain is closed.
for key in "${keys[@]}"; do
    check "$(write_facts 9 '' | sed "s/^$key\t[01]$/$key\t2/")" "$out/runner" Fault 0
done
echo "PASS each non-bit invalidates a valid Keep snapshot"

# A failed or missing runner is a host failure, never a decision.
touch fail
for bits in 2 4 8; do
    write_facts "$bits" '' > facts
    before=$(wc -l < journal)
    run "$out/fail"
    [[ $rc == 1 && $(wc -l < journal) == "$before" ]] || fail "failed runner"
done
echo "PASS runner errors"

# Malformed facts and an unbound host function are input errors.
for text in 'pinned' 'pinned 1' 'pinned\t1\npinned\t1'; do
    check "$text" "$out/runner" "" 2
done
sed -i '/^measure(key/i extra() volatile -> int' registry
echo "| extra | objects: test snapshot | — |" >> registry
check "$(write_facts 2 '')" "$out/runner" '' 2
echo "PASS input errors and unbound host function"
