# SPDX-License-Identifier: MIT OR Apache-2.0
# Sourced in the isolated repository and bb double from cycle.sh.
export CASE=architecture previous=$sandbox/managed.abcdefgh here pilot project=local-test thread=thr_testparent
export session=$sandbox/series.abcdefgh
mkdir "$session"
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
done
CASE=architecture
# A failed targeted check must never allocate a reviewer.
previous=$sandbox/managed.negative
mkdir -p "$previous/plan"
cp "$plan/focus" "$previous/plan/"
cp "$plan/base" "$previous/"
cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
printf "false\n" > "$plan/1.check"
"$pilot" --architecture publish "$previous" "$plan"
"$pilot" --architecture resume "$previous"
grep -Fxq $'next\tReviewBlocked' "$previous/run/decision"
if grep -Eq '^(review|prepare)' "$previous/run/events"; then exit 1; fi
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
for CASE in arch-fix arch-repeat; do
    previous=$sandbox/managed.$CASE
    mkdir -p "$previous/plan"
    cp "$plan/focus" "$previous/plan/"
    cp "$plan/base" "$previous/"
    cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
    "$pilot" --architecture publish "$previous" "$plan"
    "$pilot" --architecture resume "$previous"
    run=$previous/run
    test "$(grep -c '^analyze' "$run/events")" = 1
    test "$(grep -c '^revise' "$run/events")" = 1
    test "$(grep -c '^review' "$run/events")" = 2
    test "$(grep -c '^check' "$run/events")" = 2
    test ! -e "$previous/accepted"
    if [[ $CASE == arch-fix ]]; then
        grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
        grep -Fxq repaired "$run/wave-1/candidate/a"
    else
        grep -Fxq $'next\tRefused' "$run/decision"
        test -s "$run/wave-1/task-1/deferred.tsv"
        test ! -e "$run/wave-1/candidate.patch"
    fi
    if "$pilot" --architecture resume "$previous"; then exit 1; fi
    echo "PASS bounded $CASE"
done
