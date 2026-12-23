#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Exercise the series supervisor against its host contract. No bb, no workers.
# Usage: series.sh <pilot> <new absolute test directory>
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
exe=$(realpath "${1:?pilot}")
out=${2:?new absolute test directory}
[[ $2 == /* && ! -e $2 ]] || { echo "second argument must be a new absolute path" >&2; exit 2; }
mkdir "$out"
cd "$out"
out=$PWD
cp "$here/machines/series.alula.md" machine
cp "$here/registry/series.md" registry

# Bit i of a snapshot is the value of keys[i].
keys=(initial idle failed stop once observed ready receipt advanced ancestor covered)

# write_facts SNAPSHOT OMITTED_KEY: the facts of a snapshot, one key left out.
write_facts() {
    local i
    for i in "${!keys[@]}"; do
        if [[ ${keys[i]} == "$2" ]]; then continue; fi
        local value=1
        if ((i < 8)); then value=$(( $1 >> i & 1 )); fi
        printf '%s\t%d\n' "${keys[i]}" "$value"
    done
}

# The contract, restated: the decision for a complete snapshot.
oracle() {
    if (( $1 & 8 )); then echo Stop
    elif (( $1 & 4 )); then echo Fault
    elif (( $1 & 1 )); then (( $1 & 2 )) && echo Start || echo Busy
    elif (( $1 & 2 && $1 & 32 )); then
        if (( $1 & 16 )); then echo Finish
        elif (( $1 & 64 && $1 & 128 )); then echo Next
        else echo Wait; fi
    else echo Wait; fi
}

cat > runner <<'RUN'
#!/bin/sh
echo noise
printf '%s\n' "$1" >> journal
[ ! -e fail ]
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

for bits in {0..255}; do
    facts=$(write_facts "$bits" '')
    expected=$(oracle "$bits")
    check "$facts" '' "$expected" 0
    check "$facts" "$out/runner" "$expected" 0
done
echo "PASS 256 snapshots with and without runner"

for missing in "${keys[@]}"; do
    for bits in 3 226; do
        check "$(write_facts "$bits" "$missing")" "$out/runner" Fault 0
    done
done
check "$(write_facts 3 '' | sed 's/1$/2/')" "$out/runner" Fault 0
echo "PASS incomplete snapshots and invalid bit"

for proof in receipt advanced ancestor covered ready; do
    check "$(write_facts 226 '' | sed "/^$proof[[:space:]]/s/1$/0/")" "$out/runner" Wait 0
done
echo 'PASS each independent acceptance fact is required'
touch fail
for bits in 3 226; do
    write_facts "$bits" '' > facts
    before=$(wc -l < journal)
    run "$out/runner"
    [[ $rc == 1 && -z $decision && $(wc -l < journal) == $((before + 1)) ]] || fail "failed runner"
done
run "$out/absent"
[[ $rc == 1 ]] || fail "missing runner"
echo "PASS runner errors"

for text in 'initial\t-1' 'initial\tx' 'initial' 'initial\t1\ninitial\t0' 'initial\t1\ninitial\t1'; do
    check "$text" "$out/runner" '' 2
done
sed -i '/^measure(key/i extra() volatile -> int' registry
echo "| extra | objects: test snapshot | — |" >> registry
check "$(write_facts 3 '')" "$out/runner" '' 2
grep -q 'extra: the external function is not bound' stdout || fail "missing registry mismatch"
echo "PASS input errors and unbound host function"
