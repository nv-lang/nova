# SPDX-License-Identifier: MIT OR Apache-2.0
# Sourced in the isolated repository and bb double from cycle.sh.
export CASE=architecture previous=$sandbox/managed.abcdefgh here pilot project=local-test thread=thr_testparent
echo "$CASE" > "$sandbox/fixture-case"
export session=$sandbox/series.abcdefgh
mkdir "$session"
printf '%s-%s%s\n' "$(sha256sum < "$pilot" | cut -d' ' -f1)" "$(sha256sum < "$here/target/alula" | cut -d' ' -f1)" "${PILOT_WORKER_PROFILE:+-$PILOT_WORKER_PROFILE}" > "$session/executor.pin"
echo "$session" > "$sandbox/$thread.series"
echo "$previous" > "$session/current"
echo "$thread" > "$session/owner"
echo "$PWD" > "$session/repository"
plan=$previous/plan
prior=$previous/run/wave-1/task-1/try-6
mkdir -p "$plan" "$prior"
echo "$session" > "$previous/sent"
git rev-parse HEAD > "$previous/base"
cp "$previous/base" "$previous/run/base"
cp "$previous/base" "$plan/base"
printf 'next\tReviewExhausted\n' > "$previous/run/decision"
echo L113 > "$plan/focus"
echo a > "$plan/1.paths"
echo 'Review changed strategy' > "$plan/1.task"
echo 'Regression and invariant' > "$plan/rationale"
echo 'Integration review' > "$plan/overview"
printf "grep\t-qx\tchanged\ta\n" > "$plan/1.check"
cp "$plan/1.check" "$plan/accept"
echo rejected > a
git diff HEAD -- a > "$prior/change.patch"
cp "$prior/change.patch" "$plan/1.patch"
if "$pilot" --architecture publish "$previous" "$plan"; then exit 1; fi
echo changed > a
git diff HEAD -- a > "$plan/1.patch"
git show HEAD:a > a
"$pilot" --architecture publish "$previous" "$plan"
echo corrupt >> "$previous/architecture.ready/1.patch"
if "$pilot" --architecture resume "$previous"; then exit 1; fi
cp "$plan/1.patch" "$previous/architecture.ready/1.patch"
mv "$previous/run" "$previous/run-before-review"
mkdir -p "$previous/run/wave-1/review-1-1.lock"
if "$pilot" --architecture resume "$previous"; then exit 1; fi
rmdir "$previous/run/wave-1/review-1-1.lock"
timeout 20 flock -n -E 73 "$sandbox/managed.lock" "$pilot" --observe "$thread" "$sandbox" "$pilot" > "$sandbox/architecture.log"
grep -Fxq $'next\tReadyForIntegrator' "$previous/run/decision"
cmp "$plan/1.patch" "$previous/run/wave-1/candidate.patch"
test "$(grep -c '^review' "$previous/run/events")" = 1
test ! -e "$previous/accepted"
test ! -e "$previous/run/wave-1/task-1/try-1/work"
test "$(wc -l < "$previous/run/archives")" = 1
if "$pilot" --architecture resume "$previous"; then exit 1; fi
echo 'PASS architecture recovery without author replay'
# A scope request is a verified rejection. Route it once, without reissuing the review.
for CASE in review-path blocked; do
echo "$CASE" > "$sandbox/fixture-case"
    previous=$sandbox/managed.$CASE
    mkdir -p "$previous/plan"
    cp "$plan/focus" "$previous/plan/"
    cp "$plan/base" "$previous/"
    cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
    "$pilot" --architecture publish "$previous" "$plan"
    "$pilot" --architecture resume "$previous"
    grep -Fxq $'next\tRefused' "$previous/run/decision"
    task=$previous/run/wave-1/task-1
    test -s "$task/deferred.tsv"
    if [[ $CASE == review-path ]]; then grep -Fxq novac/src/sem/value_recv.nv "$task/try-1/requested"; fi
    if "$pilot" --architecture resume "$previous"; then exit 1; fi
    test "$(grep -c "^review" "$previous/run/events")" = 1
    if [[ $CASE == blocked ]]; then
        test -s "$task/try-1/analysis.json"
        test ! -e "$task/try-2/work"
        test "$(wc -l < "$previous/run/archives")" = 2
    else
        test "$(wc -l < "$previous/run/archives")" = 1
    fi
    test ! -e "$previous/run/wave-1/candidate.patch"
    echo "PASS architecture $CASE handed off once"
    if [[ $CASE == review-path ]]; then
        echo thr_testparent > "$previous/focus.owner"
        echo novac/src/check/owner.nv > "$previous/allocation"
        if "$pilot" --delivery Resolve "$previous" "$previous/allocation"; then exit 1; fi
        test ! -e "$previous/resolution.claim"
        echo novac/src/sem/value_recv.nv > "$previous/allocation"
        CASE=solve
echo "$CASE" > "$sandbox/fixture-case"
        "$pilot" --delivery Resolve "$previous" "$previous/allocation"
        replay=$previous/resolution/run
        grep -Fxq novac/src/sem/value_recv.nv "$replay/plan/1.paths"
        grep -Fxq $'next\tReadyForIntegrator' "$replay/decision"
        cp "$replay/events" "$previous/events.before"
        "$pilot" --delivery Resolve "$previous" "$previous/allocation"
        cmp "$replay/events" "$previous/events.before"
        CASE=review-path
echo "$CASE" > "$sandbox/fixture-case"
        echo "PASS checked reviewer allocation and restart"
    fi
done
CASE=architecture
echo "$CASE" > "$sandbox/fixture-case"
# A failed targeted check must never allocate a reviewer.
CASE=arch-negative
echo "$CASE" > "$sandbox/fixture-case"
previous=$sandbox/managed.arch-negative
mkdir -p "$previous/plan"
cp "$plan/focus" "$previous/plan/"
cp "$plan/base" "$previous/"
cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
printf "false\n" > "$plan/1.check"
"$pilot" --architecture publish "$previous" "$plan"
"$pilot" --architecture resume "$previous"
grep -Fxq $'next\tReviewBlocked' "$previous/run/decision"
if grep -Eq '^(review|prepare)' "$previous/run/events"; then exit 1; fi
test "$(grep -c "^analyze" "$previous/run/events")" = 1
test "$(grep -c "^check" "$previous/run/events")" = 2
echo 'PASS architecture failed check blocks review and integration'

# A pure rename removes a path as well as adding a path. Git's legacy
# numstat projection showed only the destination for this same patch.
rename=$sandbox/freeze-rename
mkdir -p "$rename/allowed/plan" "$rename/denied/plan"
cat > "$rename/allowed/plan/1.patch" <<'PATCH'
diff --git a/a b/renamed
similarity index 100%
rename from a
rename to renamed
PATCH
cp "$rename/allowed/plan/1.patch" "$rename/denied/plan/1.patch"
printf 'a\nrenamed\n' > "$rename/allowed/plan/1.paths"
printf 'renamed\n' > "$rename/denied/plan/1.paths"
printf '0\t0\trenamed\n' > "$rename/legacy-numstat"
git apply --numstat -- "$rename/denied/plan/1.patch" | cmp "$rename/legacy-numstat" -
freeze_rename() {
    PILOT_ROOT="$rename/$1" PILOT_REPO="$PWD" PILOT_BASE="$(git rev-parse HEAD)" \
        "$pilot" --worker freeze 1 1 1 '' ''
}
rc=0
freeze_rename denied || rc=$?
test "$rc" = 13
test ! -e "$rename/denied/wave-1/task-1/try-1/author.receipt"
freeze_rename allowed
test -s "$rename/allowed/wave-1/task-1/try-1/author.receipt"
cmp "$rename/allowed/plan/1.paths" "$rename/allowed/wave-1/task-1/try-1/paths"
echo 'PASS frozen rename requires both source and destination paths'
cp "$plan/accept" "$plan/1.check"
for CASE in arch-fix arch-repeat arch-change arch-six; do
echo "$CASE" > "$sandbox/fixture-case"
    if [[ $CASE == arch-fix ]]; then echo control_test.nv >> "$plan/1.paths"; fi
    previous=$sandbox/managed.$CASE
    mkdir -p "$previous/plan"
    cp "$plan/focus" "$previous/plan/"
    cp "$plan/base" "$previous/"
    if [[ $CASE != arch-fix ]]; then echo thr_testparent > "$previous/focus.owner"; fi
    cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
    "$pilot" --architecture publish "$previous" "$plan"
    "$pilot" --architecture resume "$previous"
    run=$previous/run
    attempts=2
    if [[ $CASE == arch-six ]]; then attempts=6; fi
    retries=$((attempts-1))
    test "$(grep -c '^analyze' "$run/events")" = "$retries"
    test "$(grep -c '^revise' "$run/events")" = "$retries"
    test "$(grep -c '^review' "$run/events")" = "$attempts"
    test "$(grep -c '^check' "$run/events")" = "$attempts"
    test ! -e "$previous/accepted"
    if [[ $CASE == arch-fix ]]; then
        grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
        grep -Fxq repaired "$run/wave-1/candidate/a"
        proof=$run/wave-1/task-1/try-2
        grep -Fxq "exit 1" "$proof/control.result"
        grep -Fxq control_test.nv "$proof/control.result"
        ! grep -Fxq a "$proof/control.result"
        grep -Fq "$proof/control.log" "$proof/reviewer.prompt"
        echo a > "$plan/1.paths"
    else
        grep -Fxq $'next\tRefused' "$run/decision"
        test -s "$run/wave-1/task-1/deferred.tsv"
        child=$previous/resolution/run
        test "$(grep -c "^analyze" "$child/events")" = 1
        if [[ $CASE == arch-repeat ]]; then
            test ! -e "$child/wave-1/task-1/try-2/author.id"
            grep -Fxq $'next\tRefused' "$child/decision"
        else
            grep -Fxq $'next\tReadyForIntegrator' "$child/decision"
            grep -qx alternate "$child/wave-1/candidate/a"
        fi
        cp "$child/events" "$previous/proof"
        "$pilot" --delivery Resolve "$previous"
        cmp "$child/events" "$previous/proof"
        test ! -e "$run/wave-1/candidate.patch"
    fi
    if "$pilot" --architecture resume "$previous"; then exit 1; fi
    echo "PASS bounded $CASE"
done

# A v3 pre-review check has no analyst, author retry or review to duplicate.
if [[ -n ${PILOT_TEST_PREVIOUS:-} ]]; then
    CASE=arch-check
echo "$CASE" > "$sandbox/fixture-case"
    previous=$sandbox/managed.arch-check
    mkdir -p "$previous/plan"
    cp "$plan/focus" "$previous/plan/"
    cp "$plan/base" "$previous/"
    cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
    printf 'grep\t-qx\trepaired\ta\n' > "$plan/1.check"
    "$PILOT_TEST_PREVIOUS" --architecture publish "$previous" "$plan"
    "$PILOT_TEST_PREVIOUS" --architecture resume "$previous"
    run=$previous/run
    grep -Fxq $'next\tReviewBlocked' "$run/decision"
    test "$(wc -l < "$run/events")" = 2
    cp "$run/events" "$previous/events.before"
    echo extra >> "$run/events"
    if "$pilot" --architecture resume "$previous"; then exit 1; fi
    test ! -e "$previous/check-before-analysis"
    cp "$previous/events.before" "$run/events"
    env -u project -u thread "$pilot" --architecture resume "$previous"
    cmp "$previous/events.before" "$previous/check-before-analysis/events"
    grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
    for phase in analyze revise review; do test "$(grep -c "^$phase" "$run/events")" = 1; done
    test "$(grep -c '^check' "$run/events")" = 2
    if "$pilot" --architecture resume "$previous"; then exit 1; fi
    test ! -e "$previous/accepted"
    echo 'PASS migrate confirmed failed check exactly once'
fi
if [[ -n ${PILOT_TEST_CHECK2:-} ]]; then
    CASE=arch-check3
echo "$CASE" > "$sandbox/fixture-case"
    for verdict in pass blocked; do
        previous=$sandbox/managed.arch-check3-$verdict
        mkdir -p "$previous/plan"
        cp "$plan/focus" "$previous/plan/"
        cp "$plan/base" "$previous/"
        cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
        cat > "$sandbox/check3" <<'CHECK'
#!/bin/bash
if grep -qx corrected a; then exit 0; fi
if grep -qx repaired a; then echo 'error: [E_SECOND]'; else echo 'error: [E_FIRST]'; fi
exit 1
CHECK
        if [[ $verdict == blocked ]]; then sed -i "/corrected/d" "$sandbox/check3"; fi
        chmod +x "$sandbox/check3"
        echo "$sandbox/check3" > "$plan/1.check"
        "$PILOT_TEST_CHECK2" --architecture publish "$previous" "$plan"
        "$PILOT_TEST_CHECK2" --architecture resume "$previous"
        run=$previous/run
        grep -Fxq $'next\tReviewBlocked' "$run/decision"
        grep -Fxq $'attempt\t2' "$run/decision"
        "$pilot" --architecture resume "$previous"
        if [[ $verdict == blocked ]]; then
            grep -Fxq $'next\tReviewBlocked' "$run/decision"
            grep -Fxq $'attempt\t3' "$run/decision"
            test ! -e "$previous/accepted"
            echo "PASS recovered refusal closes build without a runner failure"
            continue
        fi
        grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
        test "$(grep -c '^analyze' "$run/events")" = 2
        test "$(grep -c '^check' "$run/events")" = 3
        test "$(grep -c '^review' "$run/events")" = 1
        if "$pilot" --architecture resume "$previous"; then exit 1; fi
        echo 'PASS distinct compiler error resumes at check 2 without a duplicate assignment'
    done
fi
if [[ -n ${PILOT_TEST_CHECK2:-} ]]; then
    CASE=arch-guard
echo "$CASE" > "$sandbox/fixture-case"
    for mode in migration fresh; do
        previous=$sandbox/managed.arch-guard-$mode
        mkdir -p "$previous/plan"
        cp "$plan/focus" "$previous/plan/"
        cp "$plan/base" "$previous/"
        cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
        cp "$plan/accept" "$plan/1.check"
        "$pilot" --architecture publish "$previous" "$plan"
        run=$previous/run
        if [[ $mode == migration ]]; then
            "$PILOT_TEST_CHECK2" --architecture resume "$previous"
            grep -Fxq $'next\tRefused' "$run/decision"
        fi
        "$pilot" --architecture resume "$previous"
        grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
        test "$(grep -c '^analyze' "$run/events")" = 2
        test "$(grep -c '^review' "$run/events")" = 3
        test ! -e "$run/wave-1/task-1/granted"
        cmp "$plan/1.paths" "$run/plan/1.paths"
        grep -qx seed "$run/wave-1/candidate/scripts/guards/readers.baseline"
        if "$pilot" --architecture resume "$previous"; then exit 1; fi
        echo "PASS guard remains read-only during $mode"
    done
fi

if [[ -n ${PILOT_TEST_DOT:-} ]]; then
    CASE=arch-dot
echo "$CASE" > "$sandbox/fixture-case"
    previous=$sandbox/managed.arch-dot
    mkdir -p "$previous/plan"
    cp "$plan/focus" "$previous/plan/"
    cp "$plan/base" "$previous/"
    cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
    cp "$plan/accept" "$plan/1.check"
    "$PILOT_TEST_DOT" --architecture publish "$previous" "$plan"
    "$PILOT_TEST_DOT" --architecture resume "$previous"
    run=$previous/run
    grep -Fxq $'next\tReviewBlocked' "$run/decision"
    "$pilot" --architecture resume "$previous"
    grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
    test "$(grep -c '^confirm' "$run/events")" = 1
    test "$(grep -c '^revise' "$run/events")" = 1
    test "$(grep -c '^review' "$run/events")" = 2
    if "$pilot" --architecture resume "$previous"; then exit 1; fi
    echo "PASS legacy dotted receipt verified once"
fi
# A different blocker may continue from the archived second review.
CASE=arch-new
echo "$CASE" > "$sandbox/fixture-case"
for mode in migration fresh; do
    if [[ $mode == migration && -z ${PILOT_TEST_PRIOR:-} ]]; then continue; fi
    previous=$sandbox/managed.arch-new-$mode
    mkdir -p "$previous/plan"
    cp "$plan/focus" "$previous/plan/"
    cp "$plan/base" "$previous/"
    cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
    cp "$plan/accept" "$plan/1.check"
    "$pilot" --architecture publish "$previous" "$plan"
    run=$previous/run
    if [[ $mode == migration ]]; then
        "$PILOT_TEST_PRIOR" --architecture resume "$previous"
        grep -Fxq $'next\tRefused' "$run/decision"
    fi
    "$pilot" --architecture resume "$previous"
    grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
    test "$(grep -c '^analyze' "$run/events")" = 2
    test "$(grep -c '^review' "$run/events")" = 3
    test ! -e "$run/wave-1/task-1/granted"
    cmp "$plan/1.paths" "$run/plan/1.paths"
    grep -qx seed "$run/wave-1/candidate/scripts/guards/readers.baseline"
    if "$pilot" --architecture resume "$previous"; then exit 1; fi
    echo "PASS new blocker resumes exactly once during $mode"
done
for mode in fresh repeat migration; do
    if [[ $mode == migration && -z ${PILOT_TEST_ASSERTION:-} ]]; then continue; fi
    previous=$sandbox/managed.arch-runtime-$mode
    mkdir -p "$previous/plan"
    cp "$plan/focus" "$previous/plan/"
    cp "$plan/base" "$previous/"
    if [[ $mode == repeat ]]; then echo thr_testparent > "$previous/focus.owner"; fi
    cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
    cat > "$sandbox/assertion" <<'CHECK'
#!/bin/bash
if grep -qx fourth a; then exit 0; fi
if grep -qx corrected a || grep -qx fourth a; then
    echo "RUN-FAIL       parse_test  #   FAIL: recovery — test.nv:$(wc -l < a): assert failed"
    exit 1
fi
CHECK
    if [[ $mode == repeat ]]; then sed -i '/then exit 0/d' "$sandbox/assertion"; fi
    chmod +x "$sandbox/assertion"
    echo "$sandbox/assertion" > "$plan/1.check"
    "$pilot" --architecture publish "$previous" "$plan"
    run=$previous/run
    if [[ $mode == migration ]]; then
        "$PILOT_TEST_ASSERTION" --architecture resume "$previous"
        grep -Fxq $'next\tReviewBlocked' "$run/decision"
    fi
    "$pilot" --architecture resume "$previous"
    grep -Fxq $'attempt\t4' "$run/decision"
    if [[ $mode == repeat ]]; then
        grep -Fxq $'next\tRefused' "$previous/resolution/run/decision"
        test ! -e "$previous/resolution/run/wave-1/task-1/try-2/author.id"
        grep -Fxq $'next\tReviewBlocked' "$run/decision"
    else
        grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
    fi
    test "$(grep -c '^analyze' "$run/events")" = 3
    if "$pilot" --architecture resume "$previous"; then exit 1; fi
    echo "PASS runtime failure $mode"
done
# A sealed rejection must cause a genuinely new plan, never another regular
# author retry or an approval of the rejected patch.
for CASE in solve same-resolution; do
echo "$CASE" > "$sandbox/fixture-case"
    outer=$sandbox/managed.$CASE
    job=$outer/detached
    mkdir -p "$job/plan"
    echo thr_testparent > "$job/focus.owner"
    cp "$job/focus.owner" "$outer/focus.owner"
    echo local > "$outer/sent"
    echo initial > "$outer/operator.log"
    git rev-parse HEAD > "$job/base"
    cp "$job/base" "$outer/base"
    cp "$plan"/{1.paths,1.task,focus,accept} "$job/plan/"
    cp "$plan/accept" "$job/plan/1.check"
    if [[ $CASE == solve ]]; then
        mv "$job/focus.owner" "$job/expected-owner"
        mv "$job/base" "$job/expected-base"
        echo L001 > "$job/focus.required"
        if "$pilot" --cycle "$job/plan" "$job/run"; then exit 1; fi
        test ! -e "$job/run"
        test ! -e "$job/focus.owner"
        test ! -e "$job/base"
        cp "$job/plan/focus" "$job/focus.required"
    fi
    rc=0
    "$pilot" --cycle "$job/plan" "$job/run" || rc=$?
    test "$rc" = 1
    if [[ $CASE == solve ]]; then
        cmp "$job/expected-owner" "$job/focus.owner"
        cmp "$job/expected-base" "$job/base"
        cmp "$job/plan/focus" "$job/run/plan/focus"
    fi
    grep -Fxq $'next\tReplan' "$job/run/decision"
    grep -Fxq $'attempt\t6' "$job/run/decision"
    auto=$job/resolution/run
    if [[ $CASE == solve ]]; then
        grep -Fxq $'next\tReadyForIntegrator' "$auto/decision"
        grep -qx resolved "$auto/wave-1/candidate/a"
    else
        grep -Fxq $'next\tReviewBlocked' "$auto/decision"
        test ! -e "$auto/wave-1/candidate.patch"
        test -s "$auto/wave-1/task-1/try-2/author.archive.json"
        test ! -e "$auto/wave-1/task-1/try-2/work"
    fi
    grep -q "Отдельный цикл" "$outer/operator.log"
    cp "$auto/events" "$job/original"
    "$pilot" --delivery Resolve "$job"
    cmp "$auto/events" "$job/original"
    test ! -e "$job/accepted"
    echo "PASS auto-resolution $CASE"
done
