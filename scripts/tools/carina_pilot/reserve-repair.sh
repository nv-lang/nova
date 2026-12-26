#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Called under managed.lock after review. Never write into a previous attempt.
set -euo pipefail
batch=$(realpath -e "${1:?batch}")
tree=${2:?reviewed Git tree}
[[ $(git cat-file -t "$tree") == tree ]]
source_id=$(git rev-parse --verify "$tree:novac/src")
last=$batch
n=0
while :; do
    [[ -d $last/build.claim && $(<"$last/build.action") == Build ]]
    [[ $(awk -F '\t' '$1=="next"{print $2}' "$last/build.log") == BuildFailed ]]
    [[ $(awk -F '\t' '$1=="result_code"{print $2}' "$last/build.log") == 2 ]]
    old=$(<"$last/reviewed")
    inputs=$(<"$last/build.inputs")
    [[ $(sha256sum <"$last/build.manifest" | cut -d' ' -f1) == "$inputs" ]]
    grep -Fxq $'input/candidate\t'"$old" "$last/build.facts"
    grep -Fxq $'input/inputs\t'"$inputs" "$last/build.facts"
    old_source=$(git rev-parse --verify "$old:novac/src")
    if [[ $source_id == "$old_source" ]]; then
        echo "Compiler sources already attempted in $last" >&2
        exit 2
    fi
    ((++n))
    next=$batch/build-repair
    if ((n > 1)); then next=$next-$n; fi
    [[ -e $next ]] || break
    [[ -d $next && ! -L $next ]]
    last=$next
done
mkdir -m 700 -- "$next"
printf 'input/outcome\tBuildFailed\ninput/failed_tree\t%s\ninput/failed_inputs\t%s\nfailures\t%s\nfresh_source\t1\n' "$old" "$inputs" "$n" >"$next/history.facts"
printf '%s\n' "$next"
