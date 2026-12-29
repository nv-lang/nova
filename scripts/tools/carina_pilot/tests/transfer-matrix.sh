#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Full bit matrix of the six transfer facts, no runner and no live service.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${1:?pilot}")
mkdir "${2:?new absolute test directory}"
cd "$2"
machine="$here/machines/transfer.alula.md"
registry="$here/registry/series.md"
test -f "$machine"
bits=(bound frozen pending reserved idle compatible)
# No runner path is passed: a Transfer decision must not reach any external action.
verify() {
    local want=$1 code=$2 rc=0
    timeout 20 "$pilot" --supervise "$machine" "$registry" "$PWD/facts" >result 2>&1 || rc=$?
    decision=$(grep -a '^next' result || true)
    decision=${decision#next$'\t'}
    if [[ $rc != "$code" || $decision != "$want" ]]; then
        echo "FAIL want $want / $code, got $decision / $rc for:" >&2
        cat facts result >&2
        exit 1
    fi
}
facts() {
    local i
    : > facts
    for i in {0..5}; do printf '%s\t%s\n' "${bits[i]}" "${values[i]}"; done > facts
}

# All 64 combinations: only bound frozen pending reserved idle compatible = 1 1 1 0 1 1 transfers.
for mask in {0..63}; do
    values=()
    for i in {0..5}; do values+=($((mask >> i & 1))); done
    facts
    # bit i of the mask is bits[i]: 1 1 1 0 1 1 is 55.
    if [[ $mask -eq 55 ]]; then verify Transfer 0; else verify Hold 1; fi
done
echo 'PASS all 64 transfer combinations'

# A missing line, or a value outside {0, 1}, is a fault whichever fact it is.
for i in {0..5}; do
    for value in -1 2; do
        values=(1 1 1 0 1 1)
        values[i]=$value
        facts
        if [[ $value == -1 ]]; then
            rc=0
            timeout 20 "$pilot" --supervise "$machine" "$registry" "$PWD/facts" >result 2>&1 || rc=$?
            test "$rc" = 2
            grep -Fxq "Invalid evidence: value for ${bits[i]}" result
        else
            verify Fault 2
        fi
    done
done
echo 'PASS negative inputs rejected by Pilot and non-bits rejected by Alula'

values=(1 1 1 0 1 1)
facts
for i in {0..5}; do
    sed -i "/^${bits[i]}\t/d" facts
    verify Fault 2
    printf '%s\t%s\n' "${bits[i]}" "${values[i]}" >> facts
done
echo 'PASS each missing line is a fault'
echo 'PASS transfer matrix: 82 runs'
