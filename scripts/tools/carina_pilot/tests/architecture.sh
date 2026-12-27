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
echo 'grep -qx changed a' > "$plan/1.check"
printf '#!/bin/bash\ngrep -qx changed a\n' > "$plan/accept"
chmod +x "$plan/accept"
echo rejected > a
git diff HEAD -- a > "$prior/change.patch"
cp "$prior/change.patch" "$plan/1.patch"
if bash "$here/architecture.sh" publish "$previous" "$plan"; then exit 1; fi
echo changed > a
git diff HEAD -- a > "$plan/1.patch"
git show HEAD:a > a
bash "$here/architecture.sh" publish "$previous" "$plan"
echo corrupt >> "$previous/architecture.ready/1.patch"
if bash "$here/architecture.sh" resume "$previous"; then exit 1; fi
cp "$plan/1.patch" "$previous/architecture.ready/1.patch"
mv "$previous/run" "$previous/run-before-review"
mkdir -p "$previous/run/wave-1/review-1-1.lock"
if bash "$here/architecture.sh" resume "$previous"; then exit 1; fi
rmdir "$previous/run/wave-1/review-1-1.lock"
timeout 20 bash "$here/managed.sh" "$thread" "$sandbox" "$pilot" > "$sandbox/architecture.log"
grep -Fxq $'next\tReadyForIntegrator' "$previous/run/decision"
cmp "$plan/1.patch" "$previous/run/wave-1/candidate.patch"
test "$(grep -c '^review' "$previous/run/events")" = 1
test ! -e "$previous/accepted"
rm -- "$previous/stop"
test ! -e "$previous/run/wave-1/task-1/try-1/work"
test "$(wc -l < "$previous/run/archives")" = 1
if bash "$here/architecture.sh" resume "$previous"; then exit 1; fi
echo 'PASS architecture recovery without author replay'
# A failed targeted check must never allocate a reviewer.
previous=$sandbox/managed.negative
mkdir -p "$previous/plan"
cp "$plan/focus" "$previous/plan/"
cp "$plan/base" "$previous/"
cp -a "$sandbox/managed.abcdefgh/run-before-review" "$previous/run"
echo 'exit 1' > "$plan/1.check"
bash "$here/architecture.sh" publish "$previous" "$plan"
bash "$here/architecture.sh" resume "$previous"
grep -Fxq $'next\tReviewBlocked' "$previous/run/decision"
if grep -Eq '^(review|prepare)' "$previous/run/events"; then exit 1; fi
echo 'PASS architecture failed check blocks review and integration'
