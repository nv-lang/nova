#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Integration test with a local bb double. No network or real thread allocation.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${1:?pilot}")
mkdir "${2:?new session scratch directory}"
cd "$2"
sandbox=$PWD
export PILOT_PROJECT=local-test PATH="$sandbox:$PATH"
mkdir plan repo
cd repo
git init -q
printf 'base\n' > a
printf 'base\n' > b
git add -- a b
printf 'Seed the isolated worker fixture\n' > ../message
git -C "$PWD" commit -q -s -F ../message --only -- a b
printf 'a\n' > ../plan/1.paths
printf 'b\n' > ../plan/2.paths
printf 'Change a\n' > ../plan/1.task
printf 'Change b\n' > ../plan/2.task
cat > ../plan/accept <<'GATE'
#!/usr/bin/env bash
set -eu
grep -qx changed a
grep -qx changed b
echo "gate feedback"
case "$CASE:$PWD" in
    retry:*wave-1/candidate|exhaust:*) exit 10 ;;
    dirty:*) echo dirty >> a ;;
esac
GATE
chmod +x ../plan/accept
cat > ../bb <<'DOUBLE'
#!/usr/bin/env bash
set -euo pipefail
[[ $1 == thread ]]
cmd=$2
shift 2
case $cmd in
spawn)
    while (($#)); do
        case $1 in
            --environment) tree=$2 ;;
            --prompt-file) prompt=$2 ;;
        esac
        shift
    done
    id=thr_$(printf '%s' "$tree" | sha256sum | cut -c1-16)
    if [[ $tree == */work ]]; then
        path=a
        if [[ $tree == */task-2/* ]]; then path=b; fi
        if [[ $CASE == scope ]]; then path=unexpected; fi
        if [[ $tree == */try-2/* ]]; then grep -q 'review feedback' "$prompt"; fi
        if [[ $tree == */wave-2/* ]]; then grep -q 'gate feedback' "$prompt"; fi
        echo changed > "$tree/$path"
        report=$(grep -o 'DONE [a-f0-9/]\+' "$prompt")
        # silent*: the author finished with a report but never wrote the DONE line.
        if [[ $CASE == silent* ]]; then report='Change complete, residual risks: none'; fi
        if [[ $CASE == stale ]]; then report='DONE stale'; fi
        # forged: an explicit DONE that names another attempt must stop the batch.
        if [[ $CASE == forged ]]; then report='DONE 1/1/1/2'; fi
        echo "$report" > "$PILOT_ROOT/$id"
    else
        patch=${tree%/*}/change.patch
        digest=$(sha256sum < "$patch" | cut -d' ' -f1)
        verdict=APPROVE
        case "$CASE:$tree" in
            revise:*task-1/try-1/*|limit:*) verdict=REVISE ;;
            same:*) id=$(cat "${tree%/*}/author.id") ;;
            swap:*) echo corrupted >> "$patch" ;;
            mismatch:*) digest=stale ;;
        esac
        printf 'review feedback\n%s %s\n' "$verdict" "$digest" > "$PILOT_ROOT/$id"
    fi
    echo "$tree" > "$PILOT_ROOT/$id.path"
    jq -nc --arg id "$id" '{id:$id}'
    ;;
wait)
    if [[ $CASE == timeout ]]; then exit 2; fi
    jq -nc --arg id "$1" '{threadId:$id,matched:true}'
    ;;
show)
    path=$(cat "$PILOT_ROOT/$1.path")
    # The second show of an author is the confirm call; the double breaks one receipt field there.
    shows=$PILOT_ROOT/$1.shows
    echo x >> "$shows"
    if [[ $CASE == silent-* && $path == */work && $(wc -l < "$shows") == 2 ]]; then
        dir=${path%/*}
        case $CASE in
            # A different non-empty delta stands in for the collected one between collect and confirm.
            silent-swap) printf 'tampered\n' > "$dir/change.patch" ;;
            silent-id) echo thr_other > "$dir/author.id" ;;
            silent-show) exit 2 ;;
            silent-busy) state=running ;;
            silent-queued) queue=1 ;;
            silent-crashed) failure='{"code":1}' ;;
            silent-dir) path=/elsewhere ;;
            silent-model) model=other ;;
            silent-provider) provider=other ;;
        esac
    fi
    state=${state:-idle} queue=${queue:-0}
    provider=${provider:-acp-zcode-mikkovirtanen} model=${model:-'account:zai-individual-coding-plan\GLM-5.4'}
    failure=${failure:-null}
    if [[ $CASE == wrongdir ]]; then path=/wrong; fi
    if [[ $CASE == quota ]]; then failure='{"code":1308}'; fi
    jq -nc --arg id "$1" --arg path "$path" --arg state "$state" --arg provider "$provider" \
        --arg model "$model" --argjson failure "$failure" --argjson queue "$queue" '
        {thread:{id:$id,status:$state,runtime:{failure:$failure},queuedMessageCount:$queue,
          providerId:$provider},environment:{path:$path},
          executionOptions:{model:$model,reasoningLevel:"low"}}'
    ;;
output) jq -n --rawfile output "$PILOT_ROOT/$1" '{output:$output}' ;;
*) exit 2 ;;
esac
DOUBLE
chmod +x ../bb
run_case() {
    export CASE=$1
    local expected=$2 rc=0 root=$sandbox/$1
    bash "$here/run-cycle.sh" "$pilot" "$sandbox/plan" "$root" > "$sandbox/$1.log" || rc=$?
    [[ $rc == "$3" ]] && grep -Fxq $'next\t'"$expected" "$root/decision" ||
        { cat "$sandbox/$1.log"; exit 1; }
    git diff --quiet HEAD
    echo "PASS $CASE"
}
run_case happy ReadyForIntegrator 0
events() { cut -f1 "../$1/events" | paste -sd,; }
test "$(events happy)" = assign,assign,collect,review,collect,review,merge,accept
run_case revise ReadyForIntegrator 0
test "$(grep -c '^revise' ../revise/events)" = 1
run_case retry ReadyForIntegrator 0
test "$(grep -c '^accept' ../retry/events)" = 2
run_case limit ReviewExhausted 1
test "$(grep -c '^review' ../limit/events)" = 3
run_case exhaust BatchExhausted 1
for fault in quota wrongdir timeout stale forged scope same swap mismatch dirty; do
    run_case "$fault" TransportFailure 2
done
# An explicit but wrong DONE and the transport faults never reach the confirm fork.
for fault in stale forged quota wrongdir; do
    test "$(events "$fault")" = assign,assign,collect
done

# Without a DONE line the author is confirmed once, no thread is spawned for it, and the
# same patch goes to the mandatory review: two tasks, so two confirms and four spawns.
silent=assign,assign,collect,confirm,review,collect,confirm,review,merge,accept
run_case silent ReadyForIntegrator 0
test "$(events silent)" = "$silent"
test "$(ls ../silent/*.path | wc -l)" = 4
test "$(ls -d ../silent/wave-1/confirm-*.lock | wc -l)" = 2
# The confirmation keeps the first receipt, and the reviewed delta is byte-identical to it.
for slot in 1 2; do
    cd ../silent/wave-1/task-$slot
    test -s try-1/change.patch
    test -s try-1/author.receipt
    test "$(sha256sum < try-1/change.patch)" = "$(sha256sum < approved.patch)"
    cmp try-1/confirm.patch try-1/change.patch
    cd - >/dev/null
done

# The receipt is re-checked at confirm: a mutated delta, another author, a broken bb call
# or a not-idle author stop the batch after that single confirm, with no review and no retry.
for fault in swap id show busy queued crashed dir model provider; do
    run_case "silent-$fault" TransportFailure 2
    test "$(events "silent-$fault")" = assign,assign,collect,confirm
    test "$(ls "../silent-$fault"/*.path | wc -l)" = 2
    test "$(ls -d "../silent-$fault"/wave-1/confirm-*.lock | wc -l)" = 1
    test ! -e "../silent-$fault/wave-1/task-1/approved.patch"
done
# Exercise the chain budget at the maximum load, independent of git and bb.
cat > ../load <<'LOAD'
#!/bin/sh
echo "$@" >> trace
if [ "$1" = review ] && [ "$3" -lt 3 ]; then exit 10; fi
if [ "$1:$4" = accept:1 ]; then exit 10; fi
exit 0
LOAD
chmod +x ../load
cycle() { "$pilot" --cycle "$here/machines/cycle.alula.md" "$here/registry/cycle.md" "$1" "$sandbox/load"; }
for count in 0 26; do
    rc=0
    cycle "$count" > result || rc=$?
    [[ $rc == 2 && ! -e trace ]]
    grep -Fxq $'next\tInvalidPlan' result
done
cycle 25 > result
grep -Fxq $'next\tReadyForIntegrator' result
test "$(wc -l < trace)" = 454
echo 'PASS capacity and invalid counts'
