#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Exhaust the three storage facts without calling bb.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${1:?pilot}")
mkdir "${2:?new absolute test directory}"
cd "$2"
printf '#!/bin/sh\necho "$1" >> calls\n' > record
chmod +x record
expected=(Fresh Fresh Fault Attach Fault Blocked Fault Blocked)
for i in {0..7}; do
    printf 'known\t%d\nattached\t%d\nreserved\t%d\n' "$((i&1))" "$((i>>1&1))" "$((i>>2&1))" >facts
    : > calls
    "$pilot" --supervise "$here/machines/boot.alula.md" "$here/registry/series.md" "$PWD/facts" "$PWD/record" >result
    grep -Fxq $'next\t'"${expected[i]}" result
    [[ $(<calls) == "${expected[i]}" ]]
done
echo 'PASS all eight boot decisions'
