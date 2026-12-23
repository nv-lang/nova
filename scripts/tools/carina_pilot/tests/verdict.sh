#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "$1")
mkdir "$2"
cd "$2"
cp "$here/machines/verdict.alula.md" machine
digest=$(printf '%064d' 0)
other=$(printf '%064d' 1)
check() {
    local rc=0
    printf '%b' "$1" > report
    "$pilot" --review machine "$here/registry/verdict.md" report "$2" > actual || rc=$?
    [[ $rc == "$3" ]]
    if [[ -n $4 ]]; then grep -Fxq $'next\t'"$4" actual; else ! grep -q '^next' actual; fi
}
approve="Findings\nAPPROVE $digest"
check "$approve" "$digest" 0 Approve
check "$approve\n" "$digest" 0 Approve
check "REVISE $other\n$approve" "$digest" 0 Approve
check "REVISE $digest\n$approve" "$digest" 0 Revise
check "$approve\nREVISE $digest" "$digest" 0 Revise
for bad in "$approve\nfindings" "$approve " "$approve\r\n" "$approve\n\n" '' "APPROVE $other"; do
    check "$bad" "$digest" 2 Block
done
for bad in stale "${digest:0:63}" "${digest}x" "A${digest:1}"; do
    check "APPROVE $bad" "$bad" 2 ''
done
cp machine exact
sed -i "s/|prior, line\\\\| line/|prior, line\\\\| prior/" machine
check "$approve" "$digest" 2 Block
mv exact machine
sed -i '/^| length(lines.filter/{N;s/\(.*\)\n\(.*\)/\2\n\1/;}' machine
check "REVISE $digest\n$approve" "$digest" 0 Approve
echo 'PASS review precedence, exact receipt and reversed-priority mutation'

cp "$here/machines/receipt.alula.md" receipt
marker="DONE $digest/1/2/3"
author() {
    local rc=0
    printf '%b' "$1" > report
    "$pilot" --receipt receipt "$here/registry/receipt.md" report "$marker" "$2" "$3" > actual || rc=$?
    [[ $rc == "$4" ]]
    grep -Fxq $'next\t'"$5" actual
}
author "report\n$marker\n" collect 8 0 Match
author "report" collect 8 11 Confirm
author "report" confirm 8 0 Match
author "report" collect 0 12 NoDelta
author "report" confirm 0 2 Block
author "DONEextra" collect 8 11 Confirm
author "$marker\ntrailing" collect 8 11 Confirm
for line in "DONE" "DONE\twrong" "DONE\r\n" "DONE\xc2\xa0wrong" "  DONE wrong" "${marker}0"; do
    author "$line\n$marker" collect 8 2 Block
    author "$line" confirm 8 2 Block
done
author "\t " collect 8 2 Block
sed -i '/s != expected/d' receipt
author "DONE wrong\n$marker" collect 8 0 Match
echo 'PASS author markers, Unicode whitespace, phase, size and conflicting-marker mutation'
