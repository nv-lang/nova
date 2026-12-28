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
    "$pilot" --focus snapshot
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
if PILOT_PROJECT=test "$pilot" --cycle plan "$root/run" > refused 2>&1; then exit 1; fi
grep -Fq 'закреплён другой пример' refused
test ! -e "$root/run"
evidence() {
    jq -n --arg hash "$(sha256sum "$out/L001-current.log" | cut -d' ' -f1)" \
        '{key:"L001",log_sha256:$hash,reason:"missing package"}' > previous/external.json
}
evidence
root=$home/fabricated
mkdir "$root"
if "$pilot" --focus snapshot; then exit 1; fi
echo '{"message":"unknown import path `tls` (D29)"}' > "$out/L001-current.log"
root=$home/stale
mkdir "$root"
if "$pilot" --focus snapshot; then exit 1; fi
evidence
check missing Deferred
mv previous/external.json old.json
sed -i 's/reject\t0$/C\t0/' "$tsv"
root=$home/empty
mkdir "$root"
if "$pilot" --focus snapshot; then exit 1; fi
echo junk > "$out/L001-current.c"
root=$home/junk
mkdir "$root"
if "$pilot" --focus snapshot; then exit 1; fi
echo '/* nova-effect-count: 0 */' > "$out/L001-current.c"
check success Completed
echo L002 > "$thread.native"
check native Keep
grep -Fxq L002 native/focus.required
grep -Fq "Нативная приёмка L002" native/focus.message
previous=initial check fresh_native Keep
grep -Fxq L002 fresh_native/focus.required
echo L999 > "$thread.native"
root=$home/bad_native
mkdir "$root"
if "$pilot" --focus snapshot; then exit 1; fi
mv "$thread.native" invalid.native
echo revision > previous/accepted
printf 'next\tNativeGatePassed\n' > previous/native.decision
printf 'qualified\t0\nP18\nnext\tRepair\n' > previous/packages.decision
check package Completed
grep -Fq 'P18 (nova-postgres/examples/smoke/src/main.nv)' package/focus.message
grep -Fq 'L001' package/focus.message
printf 'qualified\t4\nP06\nnext\tRegression\n' > previous/packages.decision
check lost_package Completed
grep -Fq 'Regression' lost_package/focus.message
grep -Fq 'P06' lost_package/focus.message
printf 'qualified\t17\nnext\tPackageGatePassed\n' > previous/packages.decision
root=$home/incomplete
mkdir "$root"
if "$pilot" --focus snapshot; then exit 1; fi
printf 'qualified\t18\nnext\tPackageGatePassed\n' > previous/packages.decision
check release Completed
grep -Fq 'Linux и Windows' release/focus.message
# A long list must be serialized exactly before the host rejects duplicate inputs.
awk 'BEGIN { for (i=1; i<=4096; ++i) printf "next\tGate%04d\n", i }' > previous/native.decision
awk -F '\t' '$1=="input/native_gate" {
    for (i=1; i<=4096; ++i) printf "input/native_gate\tGate%04d\n", i
    next
} {print}' release/focus.facts > long.expected
root=$home/long_next
mkdir "$root"
if "$pilot" --focus snapshot; then exit 1; fi
cmp long.expected "$root/focus.facts"
test ! -e "$root/focus.required"
# Reject a duplicate count in the middle of package evidence, after collecting gates.
printf 'qualified\t4\nqualified\t5\nP06\nnext\tRegression\n' > previous/packages.decision
root=$home/mid_refusal
mkdir "$root"
rc=0
"$pilot" --focus snapshot || rc=$?
test "$rc" = 2
test -s "$root/focus.verified"
test ! -e "$root/focus.facts"
test ! -e "$root/focus.decision"
echo 'PASS ordered long next list and rejection before facts publication'
rm previous/accepted previous/native.decision previous/packages.decision
echo 'PASS package repair, regression, incomplete receipt and release gates'
echo "PASS native priority on restart and after emit, unknown key refused"
echo 'PASS focus evidence, persistence and plan enforcement'
awk -F '\t' -v OFS='\t' '$1=="L001" {$7=1;print}' "$tsv" > duplicate
cat duplicate >> "$tsv"
root=$home/duplicated
mkdir "$root"
if "$pilot" --focus snapshot; then exit 1; fi
echo 'PASS duplicate with regression remains blocked'

# No runner is used for publication. The last target is the completion marker.
publish() {
    "$pilot" --publish "$here/machines/focus.alula.md" "$here/registry/focus.md" "$1" \
        required "$home/required" message "$2" owner "$home/marker" > decision
}
refuse() {
    if publish "$1" "$2"; then exit 1; fi
    test ! -e marker && test ! -e required
}
for stage in unassigned restart waiting missing success; do
    grep -Fxq "$thread" "$stage/focus.owner"
done
test ! -e success/focus.required
test ! -e missing/focus.required
grep -Fq 'Выбери один' success/focus.message
grep -Fq 'внешняя зависимость' missing/focus.message
grep -Fq 'Продолжай L001' waiting/focus.message
sed '/^input\/owner/d' waiting/focus.facts > no-owner
sed '/^input\/key/d' waiting/focus.facts > no-key
refuse no-owner "$home/message-out"
refuse no-key "$home/message-out"
refuse waiting/focus.facts "$home/required"
refuse waiting/focus.facts relative
echo intact > existing
refuse waiting/focus.facts "$home/existing"
grep -Fxq intact existing
ln -s existing link
refuse waiting/focus.facts "$home/link"
grep -Fxq intact existing
if publish waiting/focus.facts "$home/absent/message"; then exit 1; fi
test ! -e marker
grep -Fxq L001 required
echo 'PASS publication, destination isolation and interrupted output before marker'
# A broken Keep transition must be observable in the published files.
sed 's/required = key/required = ""/' "$here/machines/focus.alula.md" > mutant
"$pilot" --publish mutant "$here/registry/focus.md" waiting/focus.facts \
    required "$home/lost" message "$home/text" owner "$home/written" > mutated
grep -Fxq $'next\tKeep' mutated
test ! -e lost
grep -Fxq "$thread" written
echo 'PASS mutation dropping the required key'
