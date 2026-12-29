# SPDX-License-Identifier: MIT OR Apache-2.0
# Sourced in the isolated repository and bb double from cycle.sh.
export PILOT_WORKER_PROFILE=zcode-mikko-glm54-low
for case_id in same moved refused; do
export CASE=recovery previous=$sandbox/managed.$case_id here pilot project=local-test thread=thr_testparent
echo "$CASE" > "$sandbox/fixture-case"
export session=$sandbox/series.$case_id
mkdir "$session"
printf '%s-%s%s\n' "$(sha256sum < "$pilot" | cut -d' ' -f1)" "$(sha256sum < "$here/target/alula" | cut -d' ' -f1)" "${PILOT_WORKER_PROFILE:+-$PILOT_WORKER_PROFILE}" > "$session/executor.pin"
echo "$session" > "$sandbox/$thread.series"
echo "$previous" > "$session/current"
echo "$thread" > "$session/owner"
echo "$PWD" > "$session/repository"
plan=$previous/run/plan
prior=$previous/run/wave-1/task-1/try-1
mkdir -p "$plan" "$prior"
echo "$session" > "$previous/sent"
git rev-parse HEAD > "$previous/base"
cp "$previous/base" "$previous/run/base"
cp "$previous/base" "$plan/base"
echo L113 > "$plan/focus"
echo a > "$plan/1.paths"
echo 'Review changed strategy' > "$plan/1.task"
echo 'Regression and invariant' > "$plan/rationale"
echo 'Integration review' > "$plan/overview"
printf "grep\t-qx\tchanged\ta\n" > "$plan/1.check"
cp "$plan/1.check" "$plan/accept"
mkdir "$previous/architecture.ready"
touch "$previous/operator.log"
echo "$thread" >"$previous/focus.owner"
echo rejected >a
git diff HEAD -- a >"$plan/1.patch"
git show HEAD:a >a
manifest() { (cd "$1"; sha256sum 1.task 1.paths 1.check 1.patch accept overview focus rationale base >manifest); }
manifest "$plan"
cp "$plan/1.patch" "$prior/change.patch"
echo "$thread" >"$prior/author.id"
sha=$(sha256sum <"$plan/1.patch" | cut -d' ' -f1)
printf '%s\t%s\n' "$thread" "$sha" >"$prior/author.receipt"
cp "$prior/author.receipt" "$prior/passed"
printf 'review feedback\nREVISE %s\n' "$sha" >"$prior/reviewer.report"
echo thr_reviewer >"$prior/reviewer.id"
echo '{"ok":true,"threadId":"thr_reviewer","archivedThreadIds":["thr_reviewer"]}' >"$prior/reviewer.archive.json"
printf 'freeze\t1\t1\t1\ncheck\t1\t1\t1\nreview\t1\t1\t1\n' >"$previous/run/events"
printf 'next\tReviewBlocked\nstatus\t14\ntotal\t1\nwave\t1\n' >"$previous/run/decision"
if [[ $case_id == refused ]]; then
    printf "retire\t1\t1\t1\nhandoff\t1\t1\t1\n" >>"$previous/run/events"
    sed -i "s/ReviewBlocked/Refused/;s/status\t14/status\t0/" "$previous/run/decision"
fi
cp "$previous/run/decision" "$sandbox/original"
"$pilot" --delivery RepairReview
test ! -e "$previous/repair"
echo true >"$prior/reviewer.verified"
for mark in stop accepted build.action; do
    touch "$previous/$mark"
    "$pilot" --delivery RepairReview
    test ! -e "$previous/repair"
    unlink "$previous/$mark"
done
cp "$prior/reviewer.report" "$sandbox/report"
echo "REVISE stale" >"$prior/reviewer.report"
"$pilot" --delivery RepairReview
test ! -e "$previous/repair"
mv "$sandbox/report" "$prior/reviewer.report"
if [[ $case_id == moved ]]; then
    echo change >>b
    git commit -qs -F ../message --only -- b
    "$pilot" --delivery RepairReview
    test ! -e "$previous/repair"
    ready=$previous/repair.ready
    cp -r "$plan" "$ready"
    git rev-parse HEAD >"$ready/base"
    echo changed >a
    git diff HEAD -- a >"$ready/1.patch"
    git show HEAD:a >a
    manifest "$ready"
    echo stale >"$ready/rejection"
    "$pilot" --delivery RepairReview
    test ! -e "$previous/repair"
    sha256sum <"$prior/reviewer.report" | cut -d' ' -f1 >"$ready/rejection"
fi
timeout 120 flock -n -E 73 "$sandbox/managed.lock" "$pilot" --observe "$thread" "$sandbox" "$pilot" >"$sandbox/$case_id.log"
run=$previous/repair/run
grep -Fxq $'next\tReadyForIntegrator' "$run/decision"
cmp "$previous/run/decision" "$sandbox/original"
test ! -e "$previous/accepted"
test "$(grep -c '^review' "$run/events")" = 1
if [[ $case_id == moved ]]; then
    test "$(grep -c '^analyze' "$run/events")" = 0
else
    test "$(grep -c '^analyze' "$run/events")" = 1
fi
unlink "$previous/stop"
cp "$run/events" "$sandbox/events"
"$pilot" --delivery RepairReview
cmp "$run/events" "$sandbox/events"
echo "PASS automatic review recovery $case_id"
done
