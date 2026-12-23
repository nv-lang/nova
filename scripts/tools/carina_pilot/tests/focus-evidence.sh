#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Exercise the evidence supervisor against its host contract. No bb, no workers.
# Usage: focus-evidence.sh <pilot> <new absolute test directory>
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
exe=$(realpath "${1:?pilot}")
out=${2:?new absolute test directory}
[[ $2 == /* && ! -e $2 ]] || { echo "second argument must be a new absolute path" >&2; exit 2; }
mkdir "$out"
cd "$out"
out=$PWD
cp "$here/machines/evidence.alula.md" machine
cp "$here/registry/series.md" registry

# Bit i of a snapshot is the value of keys[i].
keys=(measured row sha current_c current_reject c_file c_header claim claim_key claim_digest claim_reason log_present log_import)
full=$(( (1 << ${#keys[@]}) - 1 ))

# write_facts SNAPSHOT OMITTED_KEY: the facts of a snapshot, one key left out.
write_facts() {
    local i
    for i in "${!keys[@]}"; do
        if [[ ${keys[i]} == "$2" ]]; then continue; fi
        printf '%s\t%d\n' "${keys[i]}" "$(( $1 >> i & 1 ))"
    done
}

# The contract, restated: "end emitted external valid" for a complete snapshot.
# A change needs one measured C without a claim, or one reject whose every
# diagnostic is an unknown import and whose claim names the key and the log.
oracle() {
    local n=$1
    local m=$(( n & 1 )) one=$(( n & 2 )) s=$(( n & 4 )) c=$(( n & 8 )) r=$(( n & 16 ))
    local cf=$(( n & 32 )) ch=$(( n & 64 )) k=$(( n & 128 )) kk=$(( n & 256 )) kd=$(( n & 512 ))
    local kr=$(( n & 1024 )) lp=$(( n & 2048 )) li=$(( n & 4096 ))
    if (( !m )); then echo 'Hold 0 0 1'
    elif (( !one || !s || (c && r) )); then echo 'Fault 0 0 0'
    elif (( c )); then
        if (( cf && ch && !k )); then echo 'Emitted 1 0 1'; else echo 'Fault 0 0 0'; fi
    elif (( !r )); then echo 'Fault 0 0 0'
    elif (( k && kk && kd && kr && li )); then echo 'External 0 1 1'
    elif (( !k && lp )); then echo 'Hold 0 0 1'
    else echo 'Fault 0 0 0'; fi
}

fail() {
    echo "FAIL $* (rc=$rc stdout=[$(tr '\n' ' ' < stdout)])" >&2
    cat stderr >&2
    exit 1
}

run() {
    rc=0
    timeout 20 "$exe" --supervise "$out/machine" "$out/registry" "$out/facts" > stdout 2> stderr || rc=$?
}

# Check the end and the three facts it carries for SNAPSHOT written as FACTS. Nothing is dispatched.
check() {
    local answer
    if [[ $1 != invalid ]]; then answer=$(oracle "$1"); fi
    if [[ $1 == invalid ]]; then answer="Fault 0 0 0"; fi
    printf '%b' "$2" > facts
    printf 'emitted\t%s\nexternal\t%s\nvalid\t%s\n' ${answer#* } > wanted
    printf 'next\t%s\n' "${answer%% *}" >> wanted
    run
    [[ $rc == 0 ]] || fail "expected $answer for [$2]"
    { grep -aE '^(emitted|external|valid)[[:space:]]' stdout | sort; grep -a '^next' stdout; } > got
    { grep -v '^next' wanted | sort; grep '^next' wanted; } > sorted
    cmp -s got sorted || fail "expected $answer for [$2]"
}

# One complete snapshot per end, plus the contradictory one where C and a claim are both present.
points=(111 8087 2071 0 8191)
for n in "${points[@]}"; do oracle "$n"; done | cut -d' ' -f1 | sort -u > ends
printf '%s\n' Emitted External Hold Fault | sort > wanted
cmp ends wanted || { echo "oracle does not reach every end" >&2; exit 1; }

for n in "${points[@]}"; do
    check "$n" "$(write_facts "$n" '')"
    # Inverting any single fact must give the oracle's answer, never an accidental change.
    for i in "${!keys[@]}"; do check "$(( n ^ 1 << i ))" "$(write_facts "$(( n ^ 1 << i ))" '')"; done
    # A fact that is absent or outside the bit domain refuses the snapshot.
    for key in "${keys[@]}"; do
        check invalid "$(write_facts "$n" "$key")"
        check invalid "$(write_facts "$n" '' | sed "s/^$key\t[01]$/$key\t2/")"
    done
done
echo "PASS every end, each inverted, missing and non-bit fact"

# Malformed facts are input errors, never a decision.
for text in 'measured' 'measured 1' 'measured\t1\nmeasured\t1' 'measured\t-1' 'measured\tx'; do
    printf '%b' "$text" > facts
    run
    [[ $rc == 2 && -z $(grep -a '^next' stdout || true) ]] || fail "expected input error for [$text]"
done
echo "PASS input errors"
