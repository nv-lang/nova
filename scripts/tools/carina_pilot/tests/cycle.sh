#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Integration test with a local bb double. No network or real thread allocation.
set -euo pipefail
unset BB_CLI PILOT_EXECUTOR_CLI
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${1:?pilot}")
mkdir "${2:?new session scratch directory}"
cd "$2"
sandbox=$PWD
# The verdict machine runs in the isolated binary, as the Nova cycle hands it to the worker.
export PILOT_BIN=$pilot
export PILOT_PROJECT=local-test PATH="$sandbox:$PATH" LC_ALL=C.UTF-8 BB_THREAD_ID=thr_testparent
mkdir plan repo
cd repo
git init -q
printf 'base\n' > a
printf 'base\n' > b
mkdir -p novac/src/check
mkdir -p novac/src/sem
echo seed > novac/src/sem/value_recv.nv
echo seed > novac/src/check/typing.nv
echo seed > novac/src/check/owner.nv
echo seed > novac/src/check/other.nv
echo seed > novac/src/check/only_test.nv
mkdir -p docs/plans scripts/guards
echo seed > docs/plans/221.1-bug-sweep.md
echo seed > scripts/guards/readers.baseline
git add -- a b novac/src/check/typing.nv novac/src/check/owner.nv novac/src/check/other.nv novac/src/check/only_test.nv docs/plans/221.1-bug-sweep.md scripts/guards/readers.baseline novac/src/sem/value_recv.nv
printf 'Seed the isolated worker fixture\n' > ../message
git -C "$PWD" commit -q -s -F ../message --only -- a b novac/src/check/typing.nv novac/src/check/owner.nv novac/src/check/other.nv novac/src/check/only_test.nv docs/plans/221.1-bug-sweep.md scripts/guards/readers.baseline novac/src/sem/value_recv.nv
printf 'a\n' > ../plan/1.paths
printf 'b\n' > ../plan/2.paths
# The first line is the visible title; the second line must never reach progress.
printf 'Правка a: привести a к changed\nBody of task one, never shown\n' > ../plan/1.task
printf 'Правка b: привести b к changed\nBody of task two, never shown\n' > ../plan/2.task
cat > ../plan/overview <<'OVERVIEW'
Цель партии: 100/118
[7/7 ·7] author thr_forged
Выбор: класс A, влияет на релиз 0.2. Критерий: accept = 0. Остаток: 18.
$(touch OVERVIEW_EXECUTED) `touch OVERVIEW_EXECUTED` $HOME; rm -rf /
OVERVIEW
printf 'x\033[31m\t[9/9 ·9] author thr_control\n' >> ../plan/overview
printf 'я%.0s' {1..250} >> ../plan/overview
printf '\n' >> ../plan/overview
sed -i "s|OVERVIEW_EXECUTED|$sandbox/overview-executed|" ../plan/overview
cat > ../accept-double <<'GATE'
#!/usr/bin/env bash
set -eu
grep -qx changed a
grep -qx changed b
echo "gate feedback"
CASE=$(cat "$(dirname "$0")/fixture-case")
case "$CASE:$PWD" in
    retry:*wave-1/candidate|exhaust:*) exit 10 ;;
    dirty:*) echo dirty >> a ;;
esac
GATE
chmod +x ../accept-double
printf "%s\n" "$sandbox/accept-double" > ../plan/accept
cat > ../check-double <<'CHECK'
#!/usr/bin/env bash
set -euo pipefail
grep -qx changed a
CASE=$(cat "$(dirname "$0")/fixture-case")
case $CASE:$PWD in
    recurring:*/try-[12]/*) echo 'check feedback'; echo "  FAIL: D38 substitution — location $PWD"; exit 1 ;;
    check-limit:*|check-fail:*/try-1/*|check-repeat:*/try-[1-4]/*) echo 'check feedback'; exit 1 ;;
    check-infra:*) exit 127 ;;
    check-dirty:*) echo tamper >> a ;;
esac
CHECK
chmod +x ../check-double
printf "%s\n" "$sandbox/check-double" > ../plan/1.check
printf "grep\t-qx\tchanged\tb\n" > ../plan/2.check
cat > ../bb <<'DOUBLE'
#!/usr/bin/env bash
set -euo pipefail
CASE=${CASE:-$(cat "$(dirname "$0")/fixture-case")}
[[ $1 == thread ]]
cmd=$2
shift 2
if [[ $CASE == backlog ]]; then unset state; fi
if [[ $CASE == backlog && ${1:-} == thr_testparent ]]; then
    case $cmd in
        show)
            if [[ -s $selected/run/decision ]]; then touch "$previous/stop"; fi
            echo '{"thread":{"status":"active","projectId":"proj_test"}}'; exit 0 ;;
        output) echo busy; exit 0 ;;
    esac
fi
if [[ $CASE == recovery && ${1:-} == thr_testparent ]]; then
    case $cmd in
        show)
            if [[ -s $previous/repair/run/decision ]]; then touch "$previous/stop"; fi
            echo '{"thread":{"status":"active","projectId":"proj_test"}}'; exit 0 ;;
        output) echo busy; exit 0 ;;
    esac
fi
if [[ $CASE == architecture && ${1:-} == thr_testparent ]]; then
    case $cmd in
        show)
            if [[ -s $previous/run/decision ]]; then touch "$previous/stop"; fi
            echo '{"thread":{"status":"idle","projectId":"proj_test"}}'; exit 0 ;;
        output) echo idle; exit 0 ;;
    esac
fi
case $cmd in
spawn)
    [[ " $* " == *" --parent-notifications stuck "* ]] || exit 2
    # Every author and reviewer must be a child of the coordinating thread.
    [[ " $* " == *" --parent-self "* ]] || exit 2
    while (($#)); do
        case $1 in
            --environment) tree=$2 ;;
            --provider) provider=$2 ;;
            --model) model=$2 ;;
            --reasoning-level) effort=$2 ;;
            --prompt-file) prompt=$2 ;;
            --title) title=$2 ;;
        esac
        shift
    done
    if [[ $CASE == guard-request ]]; then
        case $tree in
            */task-1/try-1/work) [[ $title == "SOCKS D405 · автор 1" ]] ;;
            */task-1/try-1/analysis) [[ $title == "SOCKS D405 · разбор 2" ]] ;;
            */task-1/try-2/review) [[ $title == "SOCKS D405 · ревью 2" ]] ;;
        esac
    fi
    grep -q 'Не задавай вопросов владельцу' "$prompt"
    grep -q 'NEEDS_PATH путь' "$prompt"
    id=thr_$(printf '%s' "$tree" | sha256sum | cut -c1-16)
    case $tree in
        */resolution/run/*/try-1/analysis) expected="gpt-6.3-astra high" ;;
        */resolution/run/*/review) expected="gpt-6.3-astra high" ;;
        */resolution/run/*/work) expected="gpt-6.3-astra low" ;;
        */managed.arch-*/run/*/try-[1-6]/review) expected="gpt-6.3-astra high" ;;
        */managed.arch-*/run/*/try-2/work) expected="gpt-6.3-astra low" ;;
        */managed.abcdefgh/run/*/try-1/review|*/managed.review-path/run/*/try-1/review|*/managed.blocked/run/*/try-1/review) expected="gpt-6.3-astra high" ;;
        */try-1/review|*/try-[12]/work) expected="gpt-6.2-sol low" ;;
        */try-[23]/review|*/try-[3-6]/work|*/try-[12345]/analysis) expected="gpt-6.3-astra low" ;;
        */try-[4-6]/review) expected="gpt-6.3-astra high" ;;
        *) exit 2 ;;
    esac
    if [[ ${PILOT_WORKER_PROFILE:-} == zcode-mikko-glm54-low ]]; then
        [[ $provider == acp-zcode-mikkovirtanen ]]
        expected='account:zai-individual-coding-plan\GLM-5.4 low'
    else
        [[ $provider == acp-codex-davidanderson-selectel ]]
    fi
    [[ "$model $effort" == "$expected" ]]
    echo "$provider" > "$PILOT_ROOT/$id.provider"
    echo "$effort" > "$PILOT_ROOT/$id.effort"
    echo "$model" > "$PILOT_ROOT/$id.model"
    if [[ $tree == */analysis ]]; then
        digest=$(sha256sum < "${tree%/*}/change.patch" | cut -d' ' -f1)
        prior=${tree%/analysis}
        [[ $(grep -c '^Попытка [1-5], материалы' "$prompt") == "${prior##*try-}" ]]
        verdict=SOLUTION
        if [[ $CASE == blocked || $CASE == shared-module || $CASE == test-only ]]; then verdict=REPLAN; fi
        if [[ $CASE == bad-analysis ]]; then digest=stale; fi
        strategy="capture once"
        if [[ ( $CASE == arch-change || $CASE == arch-six ) && $tree == */resolution/* ]]; then strategy="capture once by index"; fi
        jq -nc --arg digest "$digest" --arg strategy "$strategy" --arg verdict "$verdict" '{
            digest:$digest, verdict:$verdict, blockers:"failure", cause:"ordering", canon:"D484",
            industry:"JLS 15.12", recommendations:"temporaries", solution:$strategy,
            test:"redirect holder", negative:"readonly mutation", mutation:"remove capture", advantage:"deterministic order"}' > "$PILOT_ROOT/$id"
    elif [[ $tree == */work ]]; then
        if [[ $tree == */try-[56]/work ]]; then grep -q 'capture once' "$prompt"; fi
        path=a
        if [[ $tree == */task-2/* ]]; then path=b; fi
        if [[ $CASE == scope ]]; then path=unexpected; fi
        if [[ $tree == */try-2/* ]]; then
            if [[ $CASE == arch-negative || $CASE == arch-check* ]]; then grep -q 'Целевая проверка не прошла' "$prompt"
            elif [[ $tree == */managed.review-path/resolution/* ]]; then grep -qx "NEEDS_PATH novac/src/sem/value_recv.nv" "$prompt"
            else grep -Eq '(check|review) feedback' "$prompt"; fi
        fi
        if [[ $tree == */wave-2/* ]]; then grep -q 'gate feedback' "$prompt"; fi
        if [[ $CASE != no-delta ]]; then echo changed > "$tree/$path"; fi
        if [[ $CASE == arch-* ]]; then grep -q "capture once" "$prompt"; echo repaired >> "$tree/$path"; fi
        if [[ $CASE == arch-six ]]; then echo "${tree%/work}" >> "$tree/$path"; fi
        if [[ ( $CASE == arch-change || $CASE == arch-six ) && $tree == */resolution/* ]]; then echo alternate >> "$tree/$path"; fi
        if [[ $CASE == solve && $tree == */resolution/run/*/work ]]; then grep -q "capture once" "$prompt"; echo resolved >> "$tree/$path"; fi
        if [[ ( $CASE == arch-check3 || $CASE == arch-new ) && $tree == */try-3/work ]]; then echo corrected >> "$tree/$path"; fi
        if [[ $CASE == arch-new && $tree == */try-4/work ]]; then echo fourth >> "$tree/$path"; fi
        if [[ $CASE == arch-fix ]]; then echo regression > "$tree/control_test.nv"; fi
        report=$(grep -o 'DONE [a-f0-9/]\+' "$prompt")
        if [[ $CASE =~ ^(reserve|auto-reserve|test-only|shared-module|scope-analysis)$ && $tree == */task-1/try-1/work ]]; then
            report=$'NEEDS_PATH novac/src/check/typing.nv  \ncheck feedback'
        elif [[ $CASE =~ ^(reserve|auto-reserve)$ && $tree == */task-1/try-2/work ]]; then
            grep -Fxq novac/src/check/typing.nv "$prompt"
            grep -qx changed "$tree/a"
            echo verified > "$tree/novac/src/check/typing.nv"
        elif [[ $CASE == scope-analysis && $tree == */task-1/try-2/work ]]; then
            grep -q 'capture once' "$prompt"
            grep -qx changed "$tree/a"
        fi
        if [[ $tree == */task-1/try-1/work ]]; then
            case $CASE in
                guard-request) report=$'NEEDS_PATH scripts/guards/readers.baseline\ncheck feedback' ;;
                registry-request) report=$'NEEDS_PATH docs/plans/221.1-bug-sweep.md\ncheck feedback' ;;
            esac
        fi
        if [[ $CASE == missing-path ]]; then report='NEEDS_PATH novac/src/lower/ir_cleanup.nv'; fi
        # silent*: the author finished with a report but never wrote the DONE line.
        if [[ $CASE == silent* ]]; then report='Change complete, residual risks: none'; fi
        if [[ $CASE == arch-dot ]]; then report=$(printf "report\n%s" "$(tail -1 "$prompt" | sed "s/^.*DONE /DONE /")"); fi
        if [[ $CASE == stale ]]; then report='DONE stale'; fi
        # forged: an explicit DONE that names another attempt must stop the batch.
        if [[ $CASE == forged ]]; then report='DONE 1/1/1/2'; fi
        echo "$report" > "$PILOT_ROOT/$id"
    else
        patch=${tree%/*}/change.patch
        digest=$(sha256sum < "$patch" | cut -d' ' -f1)
        verdict=APPROVE
        case "$CASE:$tree" in
            solve:*/resolution/*|arch-six:*/resolution/*|arch-change:*/resolution/*|same-resolution:*/resolution/*) verdict=APPROVE ;;
            solve:*|same-resolution:*) verdict=REVISE ;;
            arch-dot:*try-1/*|arch-new:*try-[12]/*|arch-guard:*try-1/*|arch-fix:*try-1/*|arch-repeat:*|arch-six:*|arch-change:*) verdict=REVISE ;;
            revise:*task-1/try-1/*|early:*task-1/try-1/*|blocked:*|bad-analysis:*|limit:*task-1/*|recurring-review:*task-1/try-[12]/*|downgrade:*|low-only:*) verdict=REVISE ;;
            same:*) id=$(cat "${tree%/*}/author.id") ;;
            swap:*) echo corrupted >> "$patch" ;;
            mismatch:*) digest=stale ;;
        esac
        printf 'review feedback\n%s %s\n' "$verdict" "$digest" > "$PILOT_ROOT/$id"
        if [[ $CASE == arch-six && $verdict == REVISE ]]; then sed -i "1iBLOCKER D99.${tree%/review}" "$PILOT_ROOT/$id"; fi
        if [[ $CASE == arch-new && $verdict == REVISE ]]; then
            cause=first
            if [[ $tree == */try-2/* ]]; then cause=second; fi
            sed -i "1iBLOCKER D467.$cause" "$PILOT_ROOT/$id"
        fi
        if [[ $CASE == arch-fix && $verdict == REVISE ]]; then sed -i "1iBLOCKER D38.substitution.mutation-unverified" "$PILOT_ROOT/$id"; fi
        if [[ $CASE == recurring-review && $verdict == REVISE ]]; then sed -i '1iBLOCKER D38.substitution.type' "$PILOT_ROOT/$id"; fi
        if [[ $CASE == arch-guard && $tree == */try-2/review ]]; then printf "NEEDS_PATH scripts/guards/readers.baseline\nREVISE %s\n" "$digest" > "$PILOT_ROOT/$id"; fi
        if [[ $CASE == review-path ]]; then printf "NEEDS_PATH novac/src/sem/value_recv.nv\nREVISE %s\n" "$digest" > "$PILOT_ROOT/$id"; fi
        # early: REVISE with the exact digest above a final APPROVE still returns the task.
        if [[ $CASE == early && $verdict == REVISE ]]; then printf 'APPROVE %s\n' "$digest" >> "$PILOT_ROOT/$id"; fi
        # trailing: findings after APPROVE leave no final approval.
        if [[ $CASE == trailing ]]; then echo findings >> "$PILOT_ROOT/$id"; fi
        if [[ $CASE == revise && $verdict == REVISE ]]; then echo findings >> "$PILOT_ROOT/$id"; fi
    fi
    if [[ $CASE == extra && $tree == */review ]]; then echo keep > "$tree/unexpected"; fi
    echo "$tree" > "$PILOT_ROOT/$id.path"
    echo "$id" >> "$PILOT_ROOT/effects"
    if [[ $CASE == agent-lost ]]; then exit 1; fi
    jq -nc --arg id "$id" '{id:$id}'
    ;;
wait)
    if [[ $CASE == happy && ! -e $PILOT_ROOT/interrupted ]]; then
        touch "$PILOT_ROOT/interrupted"
        echo '{"ok":false,"error":{"code":"http_502"}}'
        exit 1
    fi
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
            silent-path) echo 'NEEDS_PATH novac/src/lower/ir_cleanup.nv' > "$PILOT_ROOT/$1" ;;
            silent-busy) state=running ;;
            silent-queued) queue=1 ;;
            silent-crashed) failure='{"code":1}' ;;
            silent-dir) path=/elsewhere ;;
            silent-model) model=other ;;
            silent-provider) provider=other ;;
        esac
    fi
    state=${state:-idle} queue=${queue:-0}
    provider=${provider:-$(cat "$PILOT_ROOT/$1.provider")} model=${model:-$(cat "$PILOT_ROOT/$1.model")}
    effort=$(cat "$PILOT_ROOT/$1.effort")
    if [[ $CASE == low-only ]]; then effort=low; fi
    if [[ $CASE == downgrade && $path == */try-2/review ]]; then model=gpt-6.2-sol; fi
    failure=${failure:-null}
    if [[ $CASE == wrongdir ]]; then path=/wrong; fi
    if [[ $CASE == quota ]]; then failure='{"code":1308}'; fi
    if [[ $path == */work && $(wc -l < "$shows") -gt 1 && $CASE == active-after-review ]]; then
        state=running
    fi
    parent=$BB_THREAD_ID
    # foreign: the author thread names another parent when the worker looks again at retire
    # (the first show of an author is collect). No archive may follow.
    if [[ $CASE == foreign && $path == */work && $(wc -l < "$shows") -gt 1 ]]; then parent=thr_other; fi
    jq -nc --arg id "$1" --arg path "$path" --arg state "$state" --arg provider "$provider" \
        --arg parent "$parent" --arg model "$model" --arg effort "$effort" --argjson failure "$failure" --argjson queue "$queue" '
        {thread:{id:$id,status:$state,runtime:{failure:$failure},queuedMessageCount:$queue,
          providerId:$provider,parentThreadId:$parent,activeBackgroundAgentCount:0,
          pinnedAt:null,archivedAt:null},environment:{path:$path},
          executionOptions:{model:$model,reasoningLevel:$effort}}'
    ;;
output) jq -n --rawfile output "$PILOT_ROOT/$1" '{output:$output}' ;;
list)
    [[ $1 == --parent-thread ]]
    echo "$2" >> "$PILOT_ROOT/listed"
    jq -nc '[]' ;;
archive)
    echo "$1" >> "$PILOT_ROOT/archives"
    [[ $CASE != archive-fail ]] || { jq -nc --arg id "$1" '{ok:false,threadId:$id,archivedThreadIds:[]}'; exit 1; }
    jq -nc --arg id "$1" '{ok:true,threadId:$id,archivedThreadIds:[$id]}' ;;
*) exit 2 ;;
esac
DOUBLE
chmod +x ../bb
echo default > ../fixture-case
run_case() {
    export CASE=$1
    echo "$CASE" > "$sandbox/fixture-case"
    local expected=$2 rc=0 root=$sandbox/$1
    "$pilot" --cycle "${plansrc:-$sandbox/plan}" "$root" > "$sandbox/$1.log" || rc=$?
    [[ $rc == "$3" ]] && grep -Fxq $'next\t'"$expected" "$root/decision" ||
        { cat "$sandbox/$1.log"; exit 1; }
    git diff --quiet HEAD
    echo "PASS $CASE"
}
if [[ ${PILOT_TEST_REPAIR:-} == 1 ]]; then source "$here/tests/review-recovery.sh"; exit 0; fi
if [[ ${PILOT_TEST_ARCH:-} == 1 ]]; then source "$here/tests/architecture.sh"; exit 0; fi
if [[ ${PILOT_TEST_QUEUE:-} == 1 ]]; then
    export CASE=backlog previous=$sandbox/managed.abcdefgh thread=thr_testparent
    echo "$CASE" > "$sandbox/fixture-case"
    session=$sandbox/series.abcdefgh
    mkdir -p "$session" "$previous/run/plan" "$previous/plan"
    echo "$session" > "$sandbox/$thread.series"
    printf '%s-%s%s\n' "$(sha256sum < "$pilot" | cut -d' ' -f1)" "$(sha256sum < "$here/target/alula" | cut -d' ' -f1)" "${PILOT_WORKER_PROFILE:+-$PILOT_WORKER_PROFILE}" > "$session/executor.pin"
    echo "$previous" > "$session/current"
    echo "$thread" > "$session/owner"
    echo "$PWD" > "$session/repository"
    echo "$session" > "$previous/sent"
    echo "$thread" > "$previous/focus.owner"
    if [[ ${PILOT_TEST_RUNTIME:-} == 1 ]]; then
        sub=compiler-codegen/nova_rt/libuv
        git init -q "$sub"
        mkdir "$sub/include"
        echo pinned > "$sub/include/uv.h"
        git -C "$sub" add -- include/uv.h
        git -C "$sub" commit -q -s -F "$sandbox/message" --only -- include/uv.h
        git add -- "$sub"
        git commit -q -s -F "$sandbox/message" --only -- "$sub"
        git -C "$sub" archive --format=tar HEAD > "$previous/run/plan/libuv.tar"
        printf %s "$(sha256sum < "$previous/run/plan/libuv.tar" | cut -d' ' -f1)" > "$previous/run/plan/libuv.sha256"
        mv "$sub" "$sandbox/original-submodule"
        mkdir "$sub"
        printf '#!/bin/sh\ngrep -qx pinned compiler-codegen/nova_rt/libuv/include/uv.h\n' > "$sandbox/nova"
        chmod +x "$sandbox/nova"
        printf '%s\ttest\tunit\n' "$sandbox/nova" >> ../plan/1.check
    fi
    git rev-parse HEAD > "$previous/base"
    cp "$previous/base" "$previous/run/base"
    printf 'next\tReviewBlocked\n' > "$previous/run/decision"
    if [[ ${PILOT_TEST_REFILL:-} == 1 ]]; then
        printf 'result_code\t0\nstatus\t0\ntotal\t1\nnext\tReadyForIntegrator\n' > "$previous/run/decision"
        echo a > "$previous/run/plan/1.reserve"
        echo a > "$previous/run/plan/1.automatic"
    fi
    cp "$previous/run/decision" "$sandbox/original-decision"
    echo b > "$previous/run/plan/1.paths"
    if [[ ${PILOT_TEST_EXTEND:-} == 1 ]]; then
        echo novac/src/check/owner.nv >> ../plan/1.paths
        echo novac/src/check/other.nv >> "$previous/run/plan/1.paths"
    fi
    echo L113 > "$previous/plan/focus"
    echo L113 > ../plan/focus
    cp ../plan/1.check ../plan/accept
    if [[ ${PILOT_TEST_RUNTIME:-} == 1 ]]; then
        "$pilot" --delivery Enqueue "$previous" "$sandbox/plan"
    else
        "$pilot" --delivery Queue "$previous" "$sandbox/plan"
    fi
    export selected=$(find "$previous/independent" -mindepth 1 -maxdepth 1 -type d)
    if [[ ${PILOT_TEST_WATCH:-} == 1 ]]; then
        [[ -d $selected && $selected != *$'\n'* ]]
        "$pilot" --delivery Queue "$previous" "$sandbox/plan"
        cp "$selected/plan/1.task" "$sandbox/task.saved"
        echo altered >> "$selected/plan/1.task"
        if "$pilot" --delivery Queue "$previous" "$sandbox/plan" > "$sandbox/conflict.log"; then exit 1; fi
        grep -q 'queue publication' "$sandbox/conflict.log"
        grep -qx altered "$selected/plan/1.task"
        mv "$sandbox/task.saved" "$selected/plan/1.task"
        test "$(find "$previous/independent" -mindepth 1 -maxdepth 1 -type d | wc -l)" = 1
        for marker in stop accepted; do
            touch "$previous/$marker"
            timeout 10 "$pilot" --delivery WatchLane "$previous"
            rm "$previous/$marker"
        done
        pin="$previous/watch.executor/executor.pin"
        cp "$pin" "$sandbox/original.pin"
        echo bad > "$pin"
        if timeout 10 "$pilot" --delivery WatchLane "$previous" > "$sandbox/wrong-pin.log"; then exit 1; fi
        grep -q 'original lane executor required' "$sandbox/wrong-pin.log"
        mv "$sandbox/original.pin" "$pin"
        if BB_THREAD_ID=thr_other timeout 10 "$pilot" --delivery WatchLane "$previous" > "$sandbox/owner.log"; then exit 1; fi
        grep -q 'lane owner' "$sandbox/owner.log"
        mv "$previous/base" "$previous/base.saved"
        echo changed > "$previous/base"
        timeout 10 "$pilot" --delivery WatchLane "$previous"
        mv "$previous/base.saved" "$previous/base"
        test ! -e "$selected/claim"
    fi
    echo b > ../plan/1.paths
    "$pilot" --delivery Queue "$previous" "$sandbox/plan"
    echo conflict > ../plan/1.task
    echo a > ../plan/1.paths
    "$pilot" --delivery Queue "$previous" "$sandbox/plan"
    for job in "$previous"/independent/*; do
        [[ -d $job ]] || continue
        if grep -qx conflict "$job/plan/1.task"; then echo altered >> "$job/plan/1.task"; fi
    done
    if [[ ${PILOT_TEST_LANE:-} == 1 ]]; then
        touch "$previous/stop"
        "$pilot" --delivery Drain "$previous"
        if [[ ${PILOT_TEST_RUNTIME:-} == 1 ]]; then
            cmp "$previous/run/plan/libuv.tar" "$selected/run/plan/libuv.tar"
        else
            test ! -e "$selected/claim"
        fi
        mv "$previous/stop" "$previous/stopped.once"
        if [[ ${PILOT_TEST_REFILL:-} == 1 ]]; then
            mkdir -p "$previous/run/wave-1/task-1"
            echo a > "$previous/run/wave-1/task-1/granted"
            "$pilot" --delivery Drain "$previous"
            test ! -e "$selected/claim"
            mv "$previous/run/wave-1/task-1/granted" "$sandbox/grant.fixture"
            echo reserved-elsewhere > "$previous/run/plan/1.automatic"
            "$pilot" --delivery Drain "$previous"
            test ! -e "$selected/claim"
            echo a > "$previous/run/plan/1.automatic"
            busy="$previous/independent/$(printf '%064d' 1)"
            mkdir -p "$busy/run"
            echo b > "$busy/claim"
            "$pilot" --delivery Drain "$previous"
            test ! -e "$selected/claim"
            cp "$previous/run/decision" "$busy/run/decision"
            "$pilot" --delivery Drain "$previous"
            test ! -e "$selected/claim"
            mv "$busy" "$sandbox/unfinished-lane"
            if [[ ${PILOT_TEST_WATCH:-} == 1 ]]; then
                if PILOT_EXECUTOR_CLI="$sandbox/missing" timeout 3 "$pilot" --delivery WatchLane "$previous" > "$sandbox/no-executor.log" 2>&1; then exit 1; else test "$?" = 2; fi
                test ! -e "$selected/claim"
                grep -q 'missing Alula' "$sandbox/no-executor.log"
                # Hold the same lock as Claim while the watcher selects the job.
                exec 8>"$previous/independent.lock"
                flock 8
                timeout 30 "$pilot" --delivery WatchLane "$previous" 8>&- &
                observer=$!
                for tick in {1..100}; do
                    [[ -s $selected/lane.facts ]] && break
                    sleep 0.1
                done
                test -s "$selected/lane.facts"
                touch "$previous/watch.stop"
                flock -u 8
                exec 8>&-
                wait "$observer"
                test ! -e "$selected/claim"
                mv "$previous/watch.stop" "$sandbox/watch.stopped"
            fi
            sed 's/^result_code.*/result_code\t1/' "$sandbox/original-decision" > "$previous/run/decision"
            "$pilot" --delivery Drain "$previous"
            test ! -e "$selected/claim"
            mv "$previous/run/decision" "$sandbox/failed-decision"
            if [[ ${PILOT_TEST_WATCH:-} == 1 ]]; then
                mv "$previous/independent" "$sandbox/late"
                timeout 75 "$pilot" --delivery WatchLane "$previous" &
            else
                "$pilot" --delivery Follow "$previous" &
            fi
            follower=$!
            sleep 1
            kill -0 "$follower"
            test ! -e "$selected/claim"
            cp "$sandbox/original-decision" "$previous/run/pending"
            mv "$previous/run/pending" "$previous/run/decision"
            if [[ ${PILOT_TEST_WATCH:-} == 1 ]]; then
                if timeout 10 "$pilot" --delivery WatchLane "$previous"; then exit 1; else test "$?" = 73; fi
                sleep 5
                kill -0 "$follower"
                for tick in {1..50}; do
                    [[ -s $previous/watch.executor/poll/executor.ready ]] && break
                    sleep 0.1
                done
                test -s "$previous/watch.executor/poll/executor.ready"
                mv "$sandbox/late" "$previous/independent"
                for tick in {1..40}; do
                    [[ -s $selected/run/decision ]] && break
                    sleep 1
                done
                kill -0 "$follower"
                touch "$previous/watch.stop"
            fi
            wait "$follower"
            test -s "$selected/run/decision"
            if [[ ${PILOT_TEST_WATCH:-} == 1 ]]; then
                test -s "$selected/dispatch/output"
                jq -e '.argv[0] == "--cycle"' "$selected/dispatch/grant.json" >/dev/null
                echo 'PASS WatchLane timer, executor pin, exclusive dispatch and late publication'
            fi
        fi
        "$pilot" --delivery Drain "$previous"
        "$pilot" --delivery Drain "$previous"
        touch "$previous/stop"
    else
    timeout 35 flock -n -E 73 "$sandbox/managed.lock" "$pilot" --observe "$thread" "$sandbox" "$pilot" > "$sandbox/backlog.log"
    fi
    grep -Fxq $'next\tReadyForIntegrator' "$selected/run/decision"
    test -s "$selected/dispatch/output"
    jq -e '.argv[0] == "--cycle"' "$selected/dispatch/grant.json" >/dev/null
    cmp "$sandbox/original-decision" "$previous/run/decision"
    test ! -e "$previous/accepted"
    test "$(find "$previous/independent" -name claim | wc -l)" = 1
    test "$(wc -l < "$selected/run/archives")" = 2
    grep -q 'Oracle используй только' "$selected/run/wave-1/task-1/try-1/author.prompt"
    grep -q "author thr_" "$previous/operator.log"
    if [[ ${PILOT_TEST_EXTEND:-} == 1 ]]; then
        mv "$previous/stop" "$previous/stopped.scope"
        mv "$selected/run/decision" "$selected/finished.scope"
        request=$selected/run/wave-1/task-1/try-1/requested
        for path in novac/src/check/other.nv novac/src/parse/file.nv scripts/guards/readers.baseline novac/src/check/../outside.nv; do
            printf "%s\n" novac/src/check/fresh.nv "$path" > "$request"
            rc=0
            "$pilot" --delivery Extend "$previous" "${selected##*/}" "$request" || rc=$?
            test "$rc" = 4
            if grep -qx novac/src/check/fresh.nv "$selected/claim"; then exit 1; fi
        done
        echo novac/src/check/fresh.nv > "$request"
        "$pilot" --delivery Extend "$previous" "${selected##*/}" "$request"
        grep -qx novac/src/check/fresh.nv "$selected/claim"
        mv "$selected/finished.scope" "$selected/run/decision"
        mv "$previous/stopped.scope" "$previous/stop"
        echo "PASS checked scope and conflicting file"
    fi
    # A missing outcome after admission must not issue a second author.
    mv "$selected/run" "$selected/interrupted"
    mv "$previous/stop" "$previous/stopped"
    if [[ ${PILOT_TEST_WATCH:-} == 1 ]]; then
        mv "$previous/watch.stop" "$sandbox/watch.finished"
        timeout 25 "$pilot" --delivery WatchLane "$previous" &
        watcher=$!
        for tick in {1..100}; do
            grep -q "Слот занят задачей ${selected##*/}" "$previous/operator.log" && break
            sleep 0.1
        done
        touch "$previous/watch.stop"
        wait "$watcher"
        test "$(grep -c "Слот занят задачей ${selected##*/}" "$previous/operator.log")" = 1
    fi
    previous="$previous" PILOT_JOB="${selected##*/}" "$pilot" --delivery Independent
    test ! -e "$selected/run"
    echo 'PASS independent work during blocked review'
    exit 0
fi
if [[ -n ${PILOT_TEST_EXECUTOR:-} ]]; then
    export PILOT_EXECUTOR_CLI=$(realpath "$PILOT_TEST_EXECUTOR")
    test -x "$PILOT_EXECUTOR_CLI"
    if [[ -n ${PILOT_TEST_PROFILE:-} ]]; then
        mkdir -p ../profile/plan ../cache
        git rev-parse HEAD > ../profile/base
        echo thr_testparent > ../profile/focus.owner
        echo L113 > ../profile/plan/focus
        touch ../profile/plan/verify-only
        cat > ../nova <<'CHECK'
#!/bin/sh
test "$PATH" = /usr/bin:/bin || exit 1
printf '%s\n' "$NOVA_HOME"
CHECK
        chmod +x ../nova
        printf 'git\tdiff\t--check\tHEAD\n%s\tcheck\n' "$sandbox/nova" > ../profile/plan/accept
        export PILOT_EXECUTOR_NOVA_HOME="$sandbox/cache"
        export NOVA_HOME="$sandbox/unrelated-cache"
        rc=0
        "$pilot" --cycle "$sandbox/profile/plan" "$sandbox/profile/run" > profile.log || rc=$?
        cd "$sandbox"
        log=profile/run/verify.log
        grant=$log.process-2/grant.json
        jq -e --arg home "$sandbox/cache" '.env=={set:{NOVA_HOME:$home,PATH:"/usr/bin:/bin"}}' "$grant"
        jq -e 'has("env")|not' "$log.process-2/input.json"
        jq -e 'has("env")|not' "$log.process-1/grant.json"
        grep -Fq "$(sha256sum < "$grant" | cut -d' ' -f1)" "$log.process-2/executor.toml"
        case $PILOT_TEST_PROFILE in
            legacy) [[ $rc == 2 ]] && grep -Fxq $'next\tVerificationFailed' profile/run/decision || exit 1 ;;
            supported) [[ $rc == 0 ]] && grep -Fxq "$sandbox/cache" "$log" || exit 1 ;;
            *) exit 2 ;;
        esac
        echo "PASS Process $PILOT_TEST_PROFILE"
        exit 0
    fi
    printf '/usr/bin/grep\t-qx\tchanged\ta\n' > ../plan/1.check
    printf '/usr/bin/grep\t-qx\tchanged\tb\n' > ../plan/2.check
    printf 'git\tdiff\t--cached\t--check\n' > ../plan/accept
    run_case happy ReadyForIntegrator 0
    [[ $(wc -l < ../happy/effects) == 4 ]]
    [[ $(find ../happy -name completed | wc -l) == 4 ]]
    [[ $(find ../happy/wave-1 -name grant.json | wc -l) == 3 ]]
    [[ $(find ../happy -path "*/perform-*/grant.json" | wc -l) == 15 ]]
    while read -r stage slot attempt wave; do
        grant="../happy/perform-$stage-$slot-$attempt-$wave/grant.json"
        jq -e --arg key "$stage $slot $attempt $wave" '(.argv[1:5] | join(" ")) == $key and .argv[0] == "--worker" and (.argv | length) == 7' "$grant" >/dev/null
    done < ../happy/events
    run_case agent-lost TransportFailure 2
    [[ $(wc -l < ../agent-lost/effects) == 1 ]]
    cd ../agent-lost/wave-1/task-1/try-1/author.agent
    test -s issued
    test ! -e receipt
    code=0
    "$PILOT_EXECUTOR_CLI" resume "pilot-$(sha256sum <agent.json | cut -d' ' -f1)" || code=$?
    [[ $code == 3 && $(wc -l < "$sandbox/agent-lost/effects") == 1 ]]
    echo 'PASS no repeated spawn after lost receipt'
    exit 0
fi
(
    cp -a ../plan ../native-plan
    plansrc=$sandbox/native-plan
    printf '%s\ttest\tunit\n' "$sandbox/nova" > "$plansrc/1.check"
    cat > ../nova <<'CHECK'
#!/usr/bin/env bash
set -eu
grep -qx pinned compiler-codegen/nova_rt/libuv/include/uv.h
obj=target/libuv-cache/0123456789abcdef/libuv.a
if [[ $PWD == */try-1/* ]]; then
    mkdir -p "${obj%/*}"
    echo compiled > "$obj"
    echo 'check feedback'
    exit 1
fi
grep -qx compiled "$obj"
echo reran
CHECK
    chmod +x ../nova
    if "$pilot" --cycle "$plansrc" "$sandbox/no-runtime"; then exit 1; fi
    test ! -e ../no-runtime/events
    git clone -q --local . ../native-repo
    cd ../native-repo
    sub=compiler-codegen/nova_rt/libuv
    git init -q "$sub"
    mkdir "$sub/include"
    echo pinned > "$sub/include/uv.h"
    git -C "$sub" add -- include/uv.h
    git -C "$sub" commit -q -s -F "$sandbox/message" --only -- include/uv.h
    git add -- "$sub"
    git -C "$PWD" commit -q -s -F "$sandbox/message" --only -- "$sub"
    echo dirty > "$sub/include/uv.h"
    CASE=warm-native "$pilot" --cycle "$plansrc" "$sandbox/warm-native" > ../warm-native.log
    grep -Fxq $'next\tReadyForIntegrator' ../warm-native/decision
    grep -Fxq dirty "$sub/include/uv.h"
    echo pinned > "$sub/include/uv.h"
    git diff --quiet HEAD
    grep -Fxq reran ../warm-native/wave-1/task-1/try-2/check.log
    test ! -e ../warm-native/wave-1/candidate/target/libuv-cache
    echo 'PASS pinned runtime, warm retry and cold acceptance'
)
echo novac/src/check/typing.nv > ../plan/1.reserve
run_case reserve ReadyForIntegrator 0
grep -Fxq verified ../reserve/wave-1/candidate/novac/src/check/typing.nv
grep -Fq $'grant\t1\t1\t1' ../reserve/events
test ! -e ../reserve/wave-1/task-1/deferred.tsv
cp ../plan/1.reserve ../plan/2.reserve
if CASE=reserve "$pilot" --cycle "$sandbox/plan" "$sandbox/overlap"; then exit 1; fi
test ! -e ../overlap/events
rm ../plan/1.reserve ../plan/2.reserve
echo 'PASS conflicting reserves rejected before dispatch'
cp ../plan/1.task ../original-task
printf "SOCKS D405 — проверить возврат\nPrivate details\n" > ../plan/1.task
for case_name in guard-request registry-request; do
    run_case "$case_name" ReadyForIntegrator 0
    task_root=../$case_name/wave-1/task-1
    test -s "$task_root/try-1/solution.json"
    test ! -e "$task_root/granted"
    grep -Fxq seed "../$case_name/wave-1/candidate/scripts/guards/readers.baseline"
    grep -Fxq seed "../$case_name/wave-1/candidate/docs/plans/221.1-bug-sweep.md"
done
mv ../original-task ../plan/1.task
run_case scope-analysis ReadyForIntegrator 0
test -s ../scope-analysis/wave-1/task-1/try-1/analysis.json
test ! -e ../scope-analysis/wave-1/task-1/granted
echo novac/src/check/only_test.nv >> ../plan/1.paths
run_case test-only Replan 1
test ! -e ../test-only/wave-1/task-1/granted
echo novac/src/check/owner.nv >> ../plan/1.paths
run_case auto-reserve ReadyForIntegrator 0
grep -Fxq verified ../auto-reserve/wave-1/candidate/novac/src/check/typing.nv
echo novac/src/check/other.nv >> ../plan/2.paths
run_case shared-module Replan 1
test -s ../shared-module/wave-1/task-1/deferred.tsv
test ! -e ../shared-module/wave-1/task-1/granted
test ! -e ../shared-module/wave-1/task-1/try-2
printf 'a\n' > ../plan/1.paths
printf 'b\n' > ../plan/2.paths
run_case review-path Replan 1
test -s ../review-path/wave-1/task-1/try-1/reviewer.report
test ! -e ../review-path/wave-1/task-1/try-2
run_case missing-path Replan 1
grep -Fq 'Для исправления нужны файлы novac/src/lower/ir_cleanup.nv' ../missing-path.log
grep -Fq 'продолжить с сохранённой правкой' ../missing-path.log
grep -Fq 'Волна 1, попытка 1. Задача 1 из 2' ../missing-path.log
if grep -Eq 'Replan|(^|] )(attempt|result_code|deferred|cleanup|status|slot|next)[[:space:]]' ../missing-path.log; then exit 1; fi
test -s ../missing-path/wave-1/task-1/try-1/change.patch
test ! -e ../missing-path/wave-1/task-1/try-1/reviewer.id
run_case happy ReadyForIntegrator 0
test -e ../happy/interrupted
# progress names each task differently, prints the overview once and nothing else of the plan.
plain_progress() {
    local stamp='^\[([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\] '
    if grep -Ev "$stamp" "$1"; then exit 1; fi
    sed -E "s/$stamp//" "$1" > "$1.plain"
}
plain_progress ../happy/progress
progress=../happy/progress.plain
grep -Fxq "[plan] Контекст партии" "$progress"
grep -Fxq "  | Цель партии: 100/118" "$progress"
test "$(grep -c '^  | Цель партии' "$progress")" = 1
grep -Eq '^[[][0-9]+/1 · 1[]] Выдаю задание 1 из 2: Правка a: привести a к changed$' "$progress"
grep -Eq '^[[][0-9]+/2 · 1[]] Выдаю задание 2 из 2: Правка b: привести b к changed$' "$progress"
for stage in "Жду результат автора" "Начинаю независимое ревью"; do
    grep -Eq "^[[][0-9]+/1 · 1[]] $stage: Правка a: привести a к changed$" "$progress"
done
grep -Eq 'author thr_[a-f0-9]+: Правка a: ' "$progress"
# No forged stage header, control character, shell text, overview tail or task body; UTF-8 stays whole.
for pattern in 'thr_forged' '^[[]7/7' 'Body of task'; do
    if grep -q -- "$pattern" "$progress"; then exit 1; fi
done
if grep -qP '[\x00-\x08\x0b-\x1f\x7f]' "$progress"; then exit 1; fi
# The overview's shell text is printed, never run.
grep -Fq 'touch '"$sandbox"'/overview-executed' "$progress"
test ! -e "$sandbox/overview-executed"
iconv -f UTF-8 -t UTF-8 "$progress" > /dev/null
# Two spaces, the bar and 200 characters of the long line, then its LF.
test "$(grep -x '  | яя*' "$progress" | wc -m)" = 205
# Kept: цель, выбор, shell text, line with a control character, long line. Dropped: forged header, empty line.
test "$(grep -c '^  | ' "$progress")" = 5
# A plan without overview runs as before and prints no plan block. Single-line tasks
# without a final LF still yield a title, and a long Russian title is cut at 120 characters.
mkdir ../plan-bare
cp ../plan/*.paths ../plan/*.check ../plan/accept ../plan-bare/
printf 'Правка a: привести a к changed' > ../plan-bare/1.task
long="Правка b: $(printf 'й%.0s' {1..130})"
printf '%s' "$long" > ../plan-bare/2.task
[[ $(wc -l < ../plan-bare/2.task) == 0 ]]
plansrc=$sandbox/plan-bare run_case bare ReadyForIntegrator 0
plain_progress ../bare/progress
if grep -q 'plan[]]' ../bare/progress.plain; then exit 1; fi
if grep -q '^  [|] ' ../bare/progress.plain; then exit 1; fi
grep -Fq "Выдаю задание 1 из 2: Правка a: привести a к changed" ../bare/progress
grep -Fq "Выдаю задание 2 из 2: ${long:0:120}" ../bare/progress
if grep -Fq -- "${long:0:121}" ../bare/progress; then exit 1; fi
iconv -f UTF-8 -t UTF-8 ../bare/progress > /dev/null
events() { cut -f1 "../$1/events" | paste -sd,; }
test "$(events bare)" = "$(events happy)"
# retire follows every review with a valid verdict and keeps its code; events stay strict.
cycle1=assign,assign,collect,check,review,retire,collect,check,review,retire,prepare,apply,apply,seal,accept
test "$(events happy)" = "$cycle1"
test "$(events bare)" = "$cycle1"
# Every work and review clone is gone, the candidate, patches and reports stay.
retired() {
    local root=../$1
    test -z "$(find "$root" -type d \( -name work -o -name review \) -print -quit)"
    test -d "$root/wave-1/candidate"
    for slot in 1 2; do
        test -s "$root/wave-1/task-$slot/approved.patch"
        test -s "$root/wave-1/task-$slot/try-1/change.patch"
        test -s "$root/wave-1/task-$slot/try-1/author.report"
        test -s "$root/wave-1/task-$slot/try-1/reviewer.report"
    done
}
retired happy
# Author and reviewer of both tasks: four archives, four child lists.
test "$(wc -l < ../happy/archives)" = 4
test "$(sort ../happy/archives | uniq | wc -l)" = 4
test "$(wc -l < ../happy/listed)" = 4
run_case revise ReadyForIntegrator 0
test "$(events revise)" = assign,assign,collect,check,review,retire,revise,collect,check,review,retire,collect,check,review,retire,prepare,apply,apply,seal,accept
test "$(grep -c '^revise' ../revise/events)" = 1
# REVISE with the exact digest anywhere beats APPROVE at the end.
run_case early ReadyForIntegrator 0
test "$(events early)" = "$(events revise)"
# APPROVE that is not the final line is no verdict: no retire, no retry.
run_case no-delta NoDelta 2
test "$(events no-delta)" = assign,assign,collect
test -s ../no-delta/wave-1/task-1/try-1/author.report
run_case trailing TransportFailure 2
test "$(events trailing)" = assign,assign,collect,check,review
retired revise
# Both attempts of task 1 and the one of task 2: six archives.
test "$(wc -l < ../revise/archives)" = 6
test -s ../revise/wave-1/task-1/try-1/reviewer.report
test -s ../revise/wave-1/task-1/try-2/change.patch
test ! -e ../revise/wave-1/task-1/try-1/work
test ! -e ../revise/wave-1/task-1/try-2/work
test ! -e ../revise/wave-1/task-1/try-2/review
plain_progress ../revise/progress
grep -Eq '^[[][0-9]+/1 · 2[]] Возвращаю правку с замечаниями: Правка a: ' ../revise/progress.plain
run_case retry ReadyForIntegrator 0
test "$(grep -c '^accept' ../retry/events)" = 2
run_case check-fail ReadyForIntegrator 0
test ! -e ../check-fail/wave-1/task-1/try-1/reviewer.id
test -s ../check-fail/wave-1/task-1/try-1/author.archive.json
run_case check-dirty TransportFailure 2
test ! -e ../check-dirty/wave-1/task-1/try-1/reviewer.id
test -z "$(find ../check-dirty -type d -name 'check.*' -print -quit)"
run_case check-infra TransportFailure 2
test ! -e ../check-infra/wave-1/task-1/try-2
run_case check-repeat ReadyForIntegrator 0
test -s ../check-repeat/wave-1/task-1/try-4/analyst.archive.json
test -s ../check-repeat/wave-1/task-1/try-5/reviewer.report
run_case blocked Replan 1
test ! -e ../blocked/wave-1/task-1/try-5
run_case bad-analysis TransportFailure 2
test ! -e ../bad-analysis/wave-1/task-1/try-5
for name in recurring recurring-review; do
    run_case "$name" ReadyForIntegrator 0
    grep -Fxq $'analyze\t1\t3\t1' "../$name/events"
    test -s "../$name/wave-1/task-1/try-2/repeated"
    test -s "../$name/wave-1/task-1/try-3/solution.json"
done
run_case limit Replan 1
test -s ../limit/wave-1/task-1/deferred.tsv
test -s ../limit/wave-1/task-2/approved.patch
if grep -q '^prepare' ../limit/events; then exit 1; fi
test "$(grep -c '^analyze' ../limit/events)" = 1
grep -Fxq $'analyze\t1\t5\t1' ../limit/events
test ! -d ../limit/wave-1/task-1/try-4/analysis
test "$(grep -c $'^review\t1\t' ../limit/events)" = 6
test ! -e ../limit/wave-1/task-1/try-7
test ! -e ../limit/wave-1/candidate
run_case check-limit Replan 1
test "$(grep -c $'^check\t1\t' ../check-limit/events)" = 6
test "$(grep -c '^analyze' ../check-limit/events)" = 1
if grep -q $'^review\t1\t' ../check-limit/events; then exit 1; fi
test ! -e ../check-limit/wave-1/task-1/try-7
test ! -e ../check-limit/wave-1/candidate
run_case low-only TransportFailure 2
test "$(grep -c '^review' ../low-only/events)" = 4
run_case downgrade TransportFailure 2
test "$(grep -c '^review' ../downgrade/events)" = 2
run_case exhaust BatchExhausted 1
for fault in quota wrongdir timeout stale forged scope same swap mismatch dirty; do
    run_case "$fault" TransportFailure 2
done
grep -Fq 'Файл вне задания — unexpected' ../scope/progress
grep -Fq 'Проверка состава правок остановлена' ../scope/decision
test -s ../scope/wave-1/task-1/try-1/work/unexpected
test ! -e ../scope/wave-1/task-1/try-1/reviewer.id
# A refused archive keeps the review code and the batch ready, but the clone stays.
run_case archive-fail ReadyForIntegrator 0
test "$(events archive-fail)" = "$cycle1"
test "$(wc -l < ../archive-fail/archives)" = 4
test -n "$(find ../archive-fail -type d -name work -print -quit)"
test -d ../archive-fail/wave-1/candidate
test -s ../archive-fail/wave-1/task-2/try-1/change.patch
test -s ../archive-fail/wave-1/task-2/try-1/author.report
# A thread that names another parent is not archived at retire and its clone stays.
run_case extra ReadyForIntegrator 0
test "$(cat ../extra/wave-1/task-1/try-1/review/unexpected)" = keep
test "$(wc -l < ../extra/archives)" = 2
run_case active-after-review ReadyForIntegrator 0
test "$(wc -l < ../active-after-review/archives)" = 2
test -d ../active-after-review/wave-1/task-1/try-1/work
run_case foreign ReadyForIntegrator 0
test "$(events foreign)" = "$cycle1"
test "$(wc -l < ../foreign/archives)" = 2
for id in ../foreign/wave-1/task-*/try-1/author.id; do
    if grep -Fxq "$(cat "$id")" ../foreign/archives; then exit 1; fi
done
test -n "$(find ../foreign -type d -name work -print -quit)"
test -d ../foreign/wave-1/candidate

# An explicit but wrong DONE and the transport faults never reach the confirm fork.
for fault in stale forged quota wrongdir; do
    test "$(events "$fault")" = assign,assign,collect
done

# Without a DONE line the author is confirmed once, no thread is spawned for it, and the
# same patch goes to the mandatory review: two tasks, so two confirms and four spawns.
silent=assign,assign,collect,confirm,check,review,retire,collect,confirm,check,review,retire,prepare,apply,apply,seal,accept
run_case silent-path Replan 1
test -s ../silent-path/wave-1/task-1/deferred.tsv
test -s ../silent-path/wave-1/task-2/deferred.tsv
test ! -e ../silent-path/wave-1/candidate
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
echo "$1 $2 $3 $4" >> trace
echo "$@" >> profiles
if [ "$1" = collect ]; then exit 11; fi
if [ "$1" = review ] && [ "$3" -lt 6 ]; then exit 10; fi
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
# A revision keeps its slot. Only the final approved retirement frees it.
awk '
    $1=="assign" {
        if ($3!=1 || $2!=++issued[$4] || ++active>3) exit 1
        if (active>peak) peak=active
    }
    $1=="collect" && ($2>issued[$4] || $2!=done[$4]+1) {exit 1}
    $1=="retire" && $3==6 {done[$4]++; active--}
    $1=="prepare" && (active || done[$4]!=25) {exit 1}
    END {if (peak!=3 || active || done[1]!=25 || done[2]!=25) exit 1}
' trace
grep -Fxq $'next\tReadyForIntegrator' result
test "$(wc -l < trace)" = 2006
test "$(grep -c '^analyze ' trace)" = 50
test "$(grep -c '^check ' trace)" = 300
test "$(grep -c '^confirm ' trace)" = 300
for wave in 1 2; do
    awk -v wave="$wave" '$1=="apply" && $4==wave {print $2}' trace | diff - <(seq 1 25)
done
echo 'PASS capacity and invalid counts'
cat > ../drain <<'DRAIN'
#!/bin/sh
echo "$1 $2 $3 $4" >> drain.trace
if [ "$1:$2" = collect:1 ]; then exit 14; fi
exit 0
DRAIN
chmod +x ../drain
rc=0
"$pilot" --cycle "$here/machines/cycle.alula.md" "$here/registry/cycle.md" 5 "$sandbox/drain" > drain.result || rc=$?
test "$rc" = 1
grep -Fxq $'next\tReplan' drain.result
grep -Fxq 'scope 1 1 1' drain.trace
grep -Fxq 'retire 5 1 1' drain.trace
if grep -Eq '^(prepare|apply|seal|accept) ' drain.trace; then exit 1; fi
echo 'PASS deferred work refills the slot but blocks integration'

# Change only the machine. The same runner must receive the new profile.
grep -Fxq 'review 1 6 1 gpt-6.3-astra high' profiles
grep -Fxq 'collect 2 1 1 gpt-6.2-sol low' profiles
sed 's/astra, "high"/sol, "medium"/' "$here/machines/cycle.alula.md" > alternate
: > profiles
"$pilot" --cycle alternate "$here/registry/cycle.md" 1 "$sandbox/load" > result
grep -Fxq 'review 1 6 1 gpt-6.2-sol medium' profiles
grep -Fxq 'revise 1 6 1 gpt-6.3-astra low' profiles
echo 'PASS machine controls model and reasoning level'

# A managed cycle must verify its frozen revision before changing the ledger
# or issuing the first command. All worker activity stays in the bb double.
mkdir "$sandbox/managed"
echo thr_testparent > "$sandbox/managed/focus.owner"
echo L001 > "$sandbox/plan/focus"
echo L002 > "$sandbox/thr_testparent.focus"
git rev-parse HEAD > "$sandbox/managed/base"
run_managed() {
    echo happy > "$sandbox/fixture-case"
    CASE=happy "$pilot" --cycle "$sandbox/plan" "$sandbox/managed/$1" > "$sandbox/$1.log" 2>&1
}
echo 'stale-revision' > "$sandbox/managed/base"
rc=0
run_managed stale-base || rc=$?
test "$rc" = 2
grep -Fxq $'next\tRevisionMismatch' "$sandbox/managed/stale-base/decision"
test ! -e "$sandbox/managed/stale-base/events"
test ! -e "$sandbox/managed/focus.key"
grep -Fxq L002 "$sandbox/thr_testparent.focus"
git rev-parse HEAD > "$sandbox/managed/base"
run_managed aligned
grep -Fxq $'next\tReadyForIntegrator' "$sandbox/managed/aligned/decision"
grep -Fxq L001 "$sandbox/thr_testparent.focus"
grep -Fxq L001 "$sandbox/managed/focus.key"
test "$(head -1 "$sandbox/managed/aligned/events" | cut -f1)" = pin
test "$(grep -c '^pin' "$sandbox/managed/aligned/events")" = 1
echo 'PASS frozen revision before focus and assignment'
# A retry wave reuses the already pinned focus. Invert only the revision
# comparison and prove that the same mismatch now reaches the local double.
: > trace
"$pilot" --cycle "$here/machines/cycle.alula.md" "$here/registry/cycle.md" 1 same same "$sandbox/load" > result
test "$(grep -c '^pin ' trace)" = 1
grep -Fxq 'accept 0 0 2' trace
sed 's/^| expected != actual |/| expected == actual |/' "$here/machines/cycle.alula.md" > inverted
: > trace
"$pilot" --cycle inverted "$here/registry/cycle.md" 1 before after "$sandbox/load" > result
grep -Fxq 'assign 1 1 1' trace
echo 'PASS one pin across waves and revision comparison mutation'

# A conflict stops the current wave before sealing. Only the next wave
# may seal a complete candidate. A lost host response must not retry.
cat > ../conflict <<'LOAD'
#!/bin/sh
echo "$1 $2 $3 $4" >> trace
if [ "$1:$2:$4" = apply:2:1 ]; then exit "$APPLY_RC"; fi
exit 0
LOAD
chmod +x ../conflict
for code in 10 2; do
    : > trace
    rc=0
    APPLY_RC=$code "$pilot" --cycle "$here/machines/cycle.alula.md" "$here/registry/cycle.md" 3 "$sandbox/conflict" > result || rc=$?
    if grep -Eq '^(apply 3|seal|accept) .* 1$' trace; then exit 1; fi
    if [[ $code == 10 ]]; then
        test "$rc" = 0
        grep -Fxq 'seal 0 0 2' trace
        grep -Fxq 'accept 0 0 2' trace
    else
        test "$rc" = 2
        grep -Fxq $'next\tTransportFailure' result
        test "$(tail -1 trace)" = 'apply 2 0 1'
    fi
done
echo 'PASS conflict recovery and interrupted application'

# A verification-only request is never an empty implementation wave.
mkdir "$sandbox/verify"
printf 'L001\n' > "$sandbox/verify/focus"
touch "$sandbox/verify/verify-only"
cat > "$sandbox/verify-double" <<'CHECK'
#!/bin/sh
echo "$1 $2 $3 $4" >> "$(cat "$(dirname "$0")/fixture-path")/checks"
exit "$(cat "$(dirname "$0")/fixture-rc")"
CHECK
chmod +x "$sandbox/verify-double"
printf "%s\tverify\t0\t0\t1\n" "$sandbox/verify-double" > "$sandbox/verify/accept"
git rev-parse HEAD > "$sandbox/managed/base"
verify_plan() {
    local rc=0 dir=$sandbox/managed/$1
    echo "$2" > "$sandbox/fixture-rc"
    echo "$dir" > "$sandbox/fixture-path"
    "$pilot" --cycle "$sandbox/verify" "$dir" > "$dir.log" 2>&1 || rc=$?
    [[ $rc == "$3" && ! -e $dir/events ]]
    grep -Fxq $'next\t'"$4" "$dir/decision"
    if [[ $5 == yes ]]; then
        [[ $(cat "$dir/checks") == 'verify 0 0 1' ]]
    else
        [[ ! -e $dir/checks ]]
    fi
}
verify_plan measured 0 0 MeasurementVerified yes
verify_plan blocked 17 2 VerificationFailed yes
echo stale > "$sandbox/managed/base"
verify_plan stale 0 2 RevisionMismatch no
git rev-parse HEAD > "$sandbox/managed/base"
cp "$sandbox/plan/1.task" "$sandbox/plan/1.check" "$sandbox/plan/1.paths" "$sandbox/verify/"
verify_plan mixed 0 2 InvalidPlan no
echo 'PASS isolated remeasurement without workers, acceptance or retries'

# A failed acceptance and a failed assignment share an exit, never an explanation.
cat > "$sandbox/fail-stage" <<'STAGE'
#!/bin/bash
[[ $1 != "$FAULT" ]]
STAGE
chmod +x "$sandbox/fail-stage"
for stage in assign accept; do
    rc=0
    FAULT=$stage "$pilot" --cycle "$here/machines/cycle.alula.md" "$here/registry/cycle.md" 2 "$sandbox/fail-stage" > "$sandbox/$stage.out" || rc=$?
    test "$rc" = 2
    grep -Fxq $'next\tTransportFailure' "$sandbox/$stage.out"
done
grep -Fq 'Не удалось выдать задание' "$sandbox/assign.out"
grep -Fq 'Общая проверка не прошла' "$sandbox/accept.out"
echo 'PASS stage-specific operator notices'
source "$here/tests/architecture.sh"
# Carry the original four attempts across a scope split, including their receipts.
(
    export CASE=continued
    echo "$CASE" > "$sandbox/fixture-case"
    sub=$sandbox/continued
    mkdir -p "$sub/plan" "$sub/prior"
    cp -a "$sandbox/limit" "$sub/prior/run"
    cp "$sandbox/plan/"1.{task,paths,check} "$sub/plan/"
    printf "grep\t-qx\tchanged\ta\n" > "$sub/plan/accept"
    printf '%s\n' "$sub/prior/run/wave-1/task-1/try-"{1..4} > "$sub/plan/history"
    git rev-parse HEAD > "$sandbox/base"
    touch "$sandbox/focus.owner" "$sandbox/operator.log"
    "$pilot" --cycle "$sub/plan" "$sub/run" > "$sub/result"
    grep -Fxq $'next\tReadyForIntegrator' "$sub/run/decision"
    grep -Fxq $'analyze\t1\t5\t1' "$sub/run/events"
    test "$(grep -c '^revise' "$sub/run/events")" = 1
    grep -Fq 'Архитектурный разбор перед попыткой 5' "$sandbox/operator.log"
    grep -Fq 'личная приёмка интегратора' "$sandbox/operator.log"
    cmp "$sub/result" "$sub/run/summary"
    if grep -Eq 'ReadyForIntegrator|attempt|result_code|deferred|cleanup|status|slot|next' "$sub/result"; then exit 1; fi
    archived=$sub/transport
    mkdir -p "$archived/wave-1/task-1"
    cp -a "$sub/run/plan" "$sub/run/base" "$archived/"
    cp -a "$sub/run/wave-1/task-1/try-4" "$archived/wave-1/task-1/"
    printf 'attempt\t5\nnext\tTransportFailure\n' > "$archived/decision"
    echo "$archived" > "$sub/plan/analysis-from"
    "$pilot" --cycle "$sub/plan" "$sub/recovery" > "$sub/recovered"
    grep -Fxq $'next\tReadyForIntegrator' "$sub/recovery/decision"
    test ! -f "$sub/recovery/wave-1/task-1/try-4/analyst.id"
    if "$pilot" --cycle "$sub/plan" "$sub/duplicate" 2>/dev/null; then exit 1; fi
    test ! -f "$sub/duplicate/events"
    rm "$sub/plan/analysis-from"
    echo 'PASS archived analysis consumed once'
    echo corrupt >> "$sub/prior/run/wave-1/task-1/try-1/change.patch"
    if "$pilot" --cycle "$sub/plan" "$sub/bad"; then exit 1; fi
    test ! -f "$sub/bad/events"
    echo 'PASS verified continuation and nested progress'
)
