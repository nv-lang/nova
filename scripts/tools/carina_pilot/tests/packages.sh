#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Synthetic reports only. No databases, workers or external services.
set -eu
pilot=$(realpath "$1")
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir "$2"
cd "$2"
mkdir old now
manifest=$here/packages-18.tsv
sample() {
    local k=$1 type=$2 ext rc bytes hash
    if [[ $type = c ]]; then
        ext=c; rc=0
        printf '/* nova-effect-count: 1 */\n' >"now/$k.c"
    else
        ext=emit; rc=1
        printf '{"code":"%s","severity":"error"}\n' "$type" >"now/$k.emit"
        type=reject
    fi
    hash=$(sha256sum <"now/$k.$ext" | cut -d' ' -f1)
    bytes=$(wc -c <"now/$k.$ext")
    printf '{"key":"%s","path":"%s","input":{"sha":"%s","tree":"%s"},"outcome":"%s","rc":%s,"out_sha":"%s","out_bytes":%s,"ice":false,"nonjson":0,"json_in_c":0,"stderr_bytes":0}\n' \
        "$k" "$path" "$entry" "$tree" "$type" "$rc" "$hash" "$bytes" >"now/$k.json"
    if [[ $type = c ]]; then printf '%s\t%s\tok\tok\t0\tpass\n' "$k" "$hash" >"now/$k.native"; fi
}
while IFS=$'\t' read -r key path entry tree expect; do
    if [[ $expect == run ]]; then sample "$key" c; else sample "$key" "$expect"; fi
done < <(tail -n +2 "$manifest")
cp now/* old/
check() {
    local rc=0
    "$pilot" --packages "$here/machines/packages.alula.md" "$here/registry/packages.md" "$manifest" "${2:-old}" now >result || rc=$?
    grep -Fxq $'next\t'"$1" result
    if [[ $1 = PackageGatePassed ]]; then test "$rc" = 0; else test "$rc" = 2; fi
}
check PackageGatePassed
grep -Fxq $'refusals\t3' result
grep -Fxq $'correct\t15' result
rm now/P18.native
check Regression
grep -Fxq P18 result
check Repair now
sed 's/pass$/fail/' old/P18.native >now/P18.native
check Regression
sed 's/ok\tok\t0\tpass/-\tok\t0\tpass/' old/P18.native >now/P18.native
check Invalid
cp old/P18.native now/
IFS=$'\t' read -r key path entry tree expect < <(sed -n '2p' "$manifest")
sample P01 c
check FalseAccept now
rm now/P01.native
sample P01 E_NOVAC_SUBSET
check Regression
sample P01 E_NOVAC_ICE
check Invalid
cp old/P01.* now/
echo corrupt >>now/P01.emit
if "$pilot" --packages "$here/machines/packages.alula.md" "$here/registry/packages.md" "$manifest" old now >result; then exit 1; fi
grep -Fq 'output P01' result
echo 'PASS 18 outcomes, regressions, missing driver, wrong behavior, stage order, false accept, diagnostic, ICE and digest mutations'
