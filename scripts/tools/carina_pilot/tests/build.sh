#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# No compiler, remote or workers. The runner records only the requested action.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${1:?pilot}")
[[ $2 == /* && ! -e $2 ]]
mkdir "$2"
cd "$2"
export PILOT_QUEUE=
cat >runner <<'RUN'
#!/bin/sh
echo "$1" >> actions
test ! -e fail
RUN
chmod +x runner
cp "$here/machines/build.alula.md" machine
check() {
    local expected=$1 code=$2 rc=0
    printf 'input/decision\t%s\ninput/candidate\tcandidate\ninput/reviewed\t%s\ninput/inputs\t%s\ninput/prior\t%s\nverified\t%s\nrelease\t%s\nattempted\t%s\n' \
        "$3" "$4" "$5" "$6" "$7" "$8" "$9" >facts
    if (( $# > 9 )); then printf "input/outcome\t%s\ninput/failed_tree\t%s\ninput/failed_inputs\t%s\n" "${10}" "${11}" "${12}" >>facts; [[ -n ${12} ]] || sed -i '$d' facts; fi
    if [[ ${complete-1} != missing ]]; then printf "complete\t%s\n" "${complete-1}" >>facts; fi
    if [[ ${snapshot-present} == present ]]; then
        printf 'input/workload\tPrepare\ntotal_classes\t%s\nreviewed_classes\t%s\nremaining_classes\t%s\navailable_classes\t%s\n' \
            "${total-6}" "${included-4}" "${remaining-2}" "${available-2}" >>facts
    fi
    if [[ ${snapshot-present} == bare ]]; then printf 'input/workload\tPrepare\n' >>facts; fi
    if [[ ${10-} == BuildFailed && ${history-present} == present ]]; then
        printf 'failures\t%s\nfresh_source\t%s\n' "${failures-1}" "${fresh-1}" >>facts
    fi
    : >actions
    "$pilot" --supervise machine "$here/registry/series.md" facts "$PWD/runner" >result || rc=$?
    [[ $rc == "$code" ]]
    if [[ $code == 2 ]]; then
        [[ ! -s actions ]]
    else
        [[ $(cat actions) == "$expected" ]]
    fi
    if [[ $code != 1 ]]; then grep -Fxq $'next\t'"$expected" result; fi
}
ready=ReadyForIntegrator
complete=missing check Hold 2 "$ready" candidate b a 0 0 0
complete=0 check Hold 2 "$ready" candidate b a 0 0 1 BuildFailed old a
complete=2 check Hold 2 "$ready" candidate a a 1 0 0
check Hold 2 TransportFailure candidate a a 1 0 0
check Hold 2 "$ready" draft a a 1 0 0
check Hold 2 "$ready" candidate a a 1 1 1
check Hold 2 "$ready" candidate a a 1 0 1
check Hold 2 "$ready" candidate a a 1 2 0
check Hold 2 "$ready" candidate a '' 1 0 0
check Hold 2 "$ready" candidate '' a 1 0 0
snapshot=bare check Hold 2 "$ready" candidate b a 0 0 0
snapshot=missing check Hold 2 "$ready" candidate b a 0 0 0
total=5 included=3 check Hold 2 "$ready" candidate b a 0 0 0
total=7 check Hold 2 "$ready" candidate b a 0 0 0
available=3 check Hold 2 "$ready" candidate b a 0 0 0
total=3 included=1 available=0 check Build 0 "$ready" candidate b a 0 0 0
check Build 0 "$ready" candidate a '' 0 0 0
check Build 0 "$ready" candidate a a 0 0 0
check Build 0 "$ready" candidate b a 1 0 0
check Build 0 "$ready" candidate a a 1 1 0
check Reuse 0 "$ready" candidate a a 1 0 0
check Hold 2 "$ready" candidate b a 0 0 1 Running old a
check Hold 2 "$ready" candidate b a 0 0 1 BuildFailed candidate a
check Hold 2 "$ready" candidate a a 0 0 1 BuildFailed old a
check Hold 2 "$ready" draft b a 0 0 1 BuildFailed old a
check Hold 2 "$ready" candidate b a 0 0 0 BuildFailed old a
check Hold 2 "$ready" candidate b a 0 0 1 BuildFailed old ""
history=missing check Hold 2 "$ready" candidate b a 0 0 1 BuildFailed old a
failures=0 check Hold 2 "$ready" candidate b a 0 0 1 BuildFailed old a
fresh=0 check Hold 2 "$ready" candidate b a 0 0 1 BuildFailed old a
snapshot=missing check Hold 2 "$ready" candidate b a 0 0 1 BuildFailed old a
failures=2 check Build 0 "$ready" candidate b a 0 0 1 BuildFailed old a
check Build 0 "$ready" candidate b a 0 0 1 BuildFailed old a
touch fail
check Build 1 "$ready" candidate b a 1 0 0
rm fail
sed -i 's/reviewed_classes < 4/reviewed_classes < 3/' machine
total=5 included=3 check Build 0 "$ready" candidate b a 0 0 0
cp "$here/machines/build.alula.md" machine
total=5 included=3 check Hold 2 "$ready" candidate b a 0 0 0
echo 'PASS batch threshold mutation and restored refusal'
sed -i 's/verified == 1 \&\& inputs == prior/verified == 1/' machine
check Reuse 0 "$ready" candidate b a 1 0 0
echo 'PASS build admission, reuse, release, failed dispatch and changed-input mutation'
# The supervisor has one writer. A later invocation cannot replace a decision.
publish() {
    "$pilot" --publish "$here/machines/build.alula.md" "$here/registry/series.md" facts \
        inputs "$PWD/inputs" action "$PWD/action"
}
grep -Fq "Восстановление сборки" "$here/src/delivery_prompt.nv"
publish >first
[[ $(cat action) == Build && $(cat inputs) == b ]]
if publish >second; then exit 1; fi
grep -Fq 'output path' second
[[ $(cat action) == Build && $(cat inputs) == b ]]
echo 'PASS second publication refused'

# Exercise the real history reader with distinct source trees and no commits.
cd "$(git -C "$here" rev-parse --show-toplevel)"
batch=$2/history
mkdir "$batch"
reserve() { "$pilot" --reserve-repair "$batch" "$1"; }
record_failure() {
    mkdir "$1/build.claim"
    echo Build >"$1/build.action"
    echo "$2" >"$1/reviewed"
    echo "$2" >"$1/build.manifest"
    sha256sum <"$1/build.manifest" | cut -d' ' -f1 >"$1/build.inputs"
    printf 'input/candidate\t%s\ninput/inputs\t%s\n' "$2" "$(<"$1/build.inputs")" >"$1/build.facts"
    printf 'result_code\t2\nnext\tBuildFailed\n' >"$1/build.log"
}
fixture_tree() {
    local module
    module=$(printf '040000 tree %s\tsrc\n' "$(git rev-parse "HEAD:$1")" | git mktree)
    printf '040000 tree %s\tnovac\n' "$module" | git mktree
}
one=$(fixture_tree novac/src)
two=$(fixture_tree novac/src/check)
three=$(fixture_tree novac/src/parse)
record_failure "$batch" "$one"
if reserve "$(git rev-parse HEAD^{tree})" 2>/dev/null; then exit 1; fi
first=$(reserve "$two")
[[ $first == "$batch/build-repair" ]]
if reserve "$three" 2>/dev/null; then exit 1; fi
record_failure "$first" "$two"
if reserve "$one" 2>/dev/null; then exit 1; fi
echo corrupt >>"$first/build.manifest"
if reserve "$three" 2>/dev/null; then exit 1; fi
echo "$two" >"$first/build.manifest"
second=$(reserve "$three")
[[ $second == "$batch/build-repair-2" ]]
grep -Fxq $'failures\t2' "$second/history.facts"
grep -Fxq $'input/failed_tree\t'"$two" "$second/history.facts"
echo 'PASS recovery chain, pending attempt, changed manifest and source replay'
