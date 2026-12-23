#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Real adapter, isolated evidence. No bb submission.
set -euo pipefail
export here=$(cd "$(dirname "$0")/.." && pwd)
export pilot=$(realpath "${1:?pilot}")
export home=${2:?new absolute test directory} thread=thr_test
[[ $home == /* ]]
mkdir "$home"
cd "$home"
export previous=$home/previous root
mkdir -p previous/verified examples scripts/tools/carina_pilot
git init -q
file=examples/basics/arithmetic.nv
mkdir -p "$(dirname "$file")"
echo test > "$file"
sha=$(sha256sum "$file" | cut -d' ' -f1)
check() {
    root=$home/$1
    mkdir "$root"
    "$here/focus.sh" snapshot
    grep -Fxq $'next\t'"$2" "$root/focus.decision"
    test -s "$root/focus.message"
}
check unassigned Choose
echo L001 > "$thread.focus"
check restart Keep
echo L001 > previous/focus.key
out=previous/verified
tsv=$out/results.tsv
printf 'L001\t%s\t%s\t%s\treject\treject\t0\n' "$file" "$sha" "$sha" > "$tsv"
echo '{"message":"outside the subset"}' > "$out/L001-current.log"
(cd scripts/tools/carina_pilot && check waiting Keep)
grep -Fq 'outside the subset' waiting/focus.message
grep -Fxq L001 waiting/focus.required
mkdir plan
printf 'L002\n' > plan/focus
echo 'test' > plan/1.task
echo a > plan/1.paths
touch plan/accept
chmod +x plan/accept
git init -q
git add -- "$file"
echo "Seed focus fixture" > message
git -C "$PWD" commit -qs -F message --only -- "$file"
if PILOT_PROJECT=test bash "$here/run-cycle.sh" "$pilot" plan "$root/run" > refused 2>&1; then exit 1; fi
grep -Fq 'закреплён другой пример' refused
test ! -e "$root/run"
evidence() {
    jq -n --arg hash "$(sha256sum "$out/L001-current.log" | cut -d' ' -f1)" \
        '{key:"L001",log_sha256:$hash,reason:"missing package"}' > previous/external.json
}
evidence
root=$home/fabricated
mkdir "$root"
if "$here/focus.sh" snapshot; then exit 1; fi
echo '{"message":"unknown import path `tls` (D29)"}' > "$out/L001-current.log"
root=$home/stale
mkdir "$root"
if "$here/focus.sh" snapshot; then exit 1; fi
evidence
check missing Deferred
mv previous/external.json old.json
sed -i 's/reject\t0$/C\t0/' "$tsv"
root=$home/empty
mkdir "$root"
if "$here/focus.sh" snapshot; then exit 1; fi
echo junk > "$out/L001-current.c"
root=$home/junk
mkdir "$root"
if "$here/focus.sh" snapshot; then exit 1; fi
echo '/* nova-effect-count: 0 */' > "$out/L001-current.c"
check success Completed
echo 'PASS focus evidence, persistence and plan enforcement'
awk -F '\t' -v OFS='\t' '$1=="L001" {$7=1;print}' "$tsv" > duplicate
cat duplicate >> "$tsv"
root=$home/duplicated
mkdir "$root"
if "$here/focus.sh" snapshot; then exit 1; fi
echo 'PASS duplicate with regression remains blocked'
