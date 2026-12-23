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
