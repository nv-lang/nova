#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Generate a disposable full corpus. No production evidence is edited.
set -euo pipefail
ulimit -c 0
here=$(cd "$(dirname "$0")/.." && pwd)
exe=$(realpath "${1:?pilot}")
manifest_path=$(realpath "${3:-$here/../carina-examples-118.tsv}")
out=${2:?new directory under scratch}
mkdir "$out"
cd "$out"
out=$PWD
cp "$manifest_path" manifest
printf 'key\tpath\toriginal_sha\tcurrent_sha\toriginal\tcurrent\tregression\n' > results.tsv
while IFS=$'\t' read -r key path sha before _; do
    [[ $key != key ]] || continue
    if [[ $before == "other refusal" ]]; then before=reject; fi
    printf '%s\t%s\t%s\t%s\t%s\tC\t0\n' "$key" "$path" "$sha" "$sha" "$before" >> results.tsv
    printf '/* nova-effect-count: 0 */\n' > "$key-current.c"
    if [[ $before == C ]]; then
        cp "$key-current.c" "$key-original.c"
    else
        code=E_NOVAC_SUBSET
        if [[ $before == D78 ]]; then code=E_D78_MODULE_PATH_MISMATCH; fi
        printf '{"code":"%s","severity":"error"}\n' "$code" > "$key-original.log"
    fi
done < manifest
cp results.tsv prior
cp "$here/machines/batch.alula.md" machine
cp "$here/registry/batch.md" registry
: > facts
run() { "$exe" machine registry manifest prior . facts; }
expect() {
    run > actual
    grep -Fxq $'next\t'"$1" actual || { cat actual; echo "expected $1"; exit 1; }
    echo "PASS $1"
}
reject() {
    local rc=0
    run > error.log 2>&1 || rc=$?
    [[ $rc == 2 ]] || { cat error.log; echo "expected input error on $1"; exit 1; }
    echo "PASS rejected $1"
}
expect VerifyPositive
for pair in positive:VerifyNegative negative:KillMutation mutation:ReviewClass review:CheckGuards guards:BootstrapLinux linux:RunFirstPackage native:BootstrapWindows windows:VerifyPackages; do
    printf '%s\t1\n' "${pair%:*}" >> facts
    expect "${pair#*:}"
done
printf 'packages\t18\n' >> facts
expect AuditCanon
printf 'canon\t100\n' >> facts
expect OwnerReview
sed -i '2s/0$/1/' results.tsv
expect BisectBatch
sed -i '2s/1$/0/' results.tsv
sed -i '2s/\tC\t0$/\treject\t0/' results.tsv
printf '{"severity":"error","code":"E_NOVAC_ICE"}\n' > L001-current.log
expect ReproduceIce
sed -i s/E_NOVAC_ICE/E_NOVAC_SUBSET/ L001-current.log
expect BisectBatch
cp prior results.tsv
sed -i '2s/L001/L002/' results.tsv
reject key
cp prior results.tsv
sed -i 's/measure/absent/g' registry
reject registry
cp "$here/registry/batch.md" registry
cat > runner <<'RUN'
#!/bin/sh
echo "$1" >> delivered
RUN
chmod +x runner
execute() { "$exe" machine registry manifest prior . facts "$1"; }
execute "$out/runner" > actual
test ! -e delivered
echo 'PASS owner review cannot dispatch'
: > facts
execute "$out/runner" > actual
test "$(cat delivered)" = VerifyPositive
echo 'PASS single delivery'
if execute /bin/false > actual; then exit 1; fi
grep -Fxq 'Runner failed' actual
echo 'PASS runner failure'
printf 'positive\t1\npositive\t1\n' > facts
reject duplicate
printf 'ice\t0\n' > facts
reject override
# The same trusted manifest, with exactly N current successes. Keep prior identical.
coverage() {
    awk -F '\t' -v OFS='\t' -v n="$1" 'NR==1 {print "key","path","original_sha","current_sha","original","current","regression";next}
        $4=="D78" {left="D78"} $4!="D78" {left="reject"}
        {print $1,$2,$3,$3,left,(NR<=n+1?"C":"reject"),0}' manifest > results.tsv
    cp results.tsv prior
    for side in original current; do
        awk -F '\t' -v col="$([[ $side == original ]] && echo 5 || echo 6)" '$col=="reject" {print $1}' prior |
        while read -r k; do
            printf '{"severity":"error","code":"E_NOVAC_SUBSET"}\n' > "$k-$side.log"
        done
    done
}
awk -F '\t' -v OFS='\t' 'NR>1 {if($4=="C") $4="other refusal"; $7="reject"} {print}' manifest > snapshot
mv snapshot manifest
printf '%s\t1\n' positive negative mutation review guards linux native windows > facts
coverage 99
expect ExpandCoverage
coverage 100
expect RemainingExamples
sed -i 's/current < 100/current < 101/' machine
expect ExpandCoverage
cp "$here/machines/batch.alula.md" machine
expect RemainingExamples
sed -i '2s/0$/1/' results.tsv
expect BisectBatch
cp L001-original.log saved.log
printf '{invalid json}\n' > L001-original.log
reject malformed
mv saved.log L001-original.log
printf 'positive\tbad\n' > facts
reject numeric
: > facts
mv L001-current.c missing
reject missing
mv missing L001-current.c
printf 'broken\n' > L001-current.c
reject header
printf '/* nova-effect-count: 0 */\n' > L001-current.c
cp prior results.tsv
# Trade two outcomes. Neither the aggregate C count nor the upstream flag changes.
sed -i '2s/\tC\t0$/\treject\t0/;102s/\treject\t0$/\tC\t0/' results.tsv
printf '{"severity":"error","code":"E_NOVAC_SUBSET"}\n' > L001-current.log
expect BisectBatch
grep -Fxq $'current\t100' actual
grep -Fxq $'losses\t1' actual
cp prior results.tsv
k=$(awk -F '\t' '$5=="D78"{print $1;exit}' prior)
awk -F '\t' -v OFS='\t' -v k="$k" '$1==k {$5="reject"} {print}' prior > results.tsv
printf '{"severity":"error","code":"E_NOVAC_SUBSET"}\n' > "$k-original.log"
expect BisectBatch
grep -Fxq $'d78\t15' actual
cp prior results.tsv
reject mismatched-d78-log
cp prior results.tsv
sed -i '2s/0$/9/' prior
reject malformed-previous-flag
sed -i '2s/9$/0/' prior
awk -F '\t' -v OFS='\t' -v k="$k" '$1==k {$6="reject"} {print}' prior > results.tsv
printf '{"severity":"error","code":"E_D78_MODULE_PATH_MISMATCH"}\n' > "$k-original.log"
cp "$k-original.log" "$k-current.log"
reject unexpected-current-d78
