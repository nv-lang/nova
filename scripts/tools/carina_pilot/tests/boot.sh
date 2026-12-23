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
    rc=0
    "$pilot" --supervise "$here/machines/boot.alula.md" "$here/registry/series.md" "$PWD/facts" "$PWD/record" >result || rc=$?
    case ${expected[i]} in
        Blocked) test "$rc" = 1 ;;
        Fault) test "$rc" = 2 ;;
        *) test "$rc" = 0 ;;
    esac
    grep -Fxq $'next\t'"${expected[i]}" result
    [[ $(<calls) == "${expected[i]}" ]]
done
echo 'PASS all eight boot decisions'

# Exercise the real storage binding in isolation, with no bb process.
home=$PWD
mkdir series.a series.b managed.one
boot() {
    "$pilot" --storage "$here/machines/boot.alula.md" "$here/registry/series.md" \
        "$home" thr_test "$home/$1" "$home" >result
}
blocked() {
    if boot series.b; then echo "unexpected successful recovery: $1"; exit 1; fi
    grep -Fxq "$home/series.a" thr_test.series
}
boot series.a
grep -Fxq "$home/series.a" thr_test.series
grep -Fxq thr_test series.a/owner
grep -Fxq "$home" series.a/repository
mkdir series.a/send-first
blocked reservation
rmdir series.a/send-first
printf '%s\n' "$home/managed.one" > series.a/current
echo commit > managed.one/base
blocked missing-receipt
echo "$home/series.a" > managed.one/sent
boot series.b
grep -Fxq $'next\tAttach' result
grep -Fxq "$home/series.a" thr_test.series
mkdir series.a/send-managed.one
blocked ambiguous
rmdir series.a/send-managed.one
ln -s managed.one managed.alias
echo "$home/managed.alias" > series.a/current
blocked symlink
echo "$home/managed.one/../managed.one" > series.a/current
blocked traversal
echo 'PASS publication, recovery, missing receipt, ambiguous send and path isolation'

# A failure before the last write must not disclose a half-initialized session.
mkdir series.partial series.partial/owner
if "$pilot" --storage "$here/machines/boot.alula.md" "$here/registry/series.md" \
    "$home" thr_partial "$home/series.partial" "$home" >result; then exit 1; fi
test ! -e thr_partial.series
test -f series.partial/repository
# Mutation control. An attached session with a reservation must stay blocked.
sed 's/^| reserved == 1 |/| reserved == 1 \&\& attached == 0 |/' "$here/machines/boot.alula.md" >mutated
printf 'known\t1\nattached\t1\nreserved\t1\n' >facts
"$pilot" --supervise mutated "$here/registry/series.md" "$PWD/facts" >result
grep -Fxq $'next\tAttach' result
echo 'PASS interrupted publication and weakened reservation mutation'
