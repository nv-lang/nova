#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Exercise the launcher without contacting bb or launching workers.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${2:-$here/target/pilot}")
mkdir "${1:?new absolute test directory}"
cd "$1"
export PATH="$PWD:$PATH"
observe() { flock -n -E 73 "$2/managed.lock" "$pilot" --observe "$1" "$2" "$pilot"; }
export -f observe
export pilot
git init -q
cat > bb <<'DOUBLE'
#!/usr/bin/env bash
set -eu
case $2 in
show)
    echo '{"thread":{"status":"idle","projectId":"proj_test"}}' ;;
output) echo 'done' ;;
tell)
    cat > request
    root=$(sed -n 's/^Каталог запуска \([^ ]*\)\. Подготовь.*/\1/p' request)
    echo "$root" >> requests
    cmp request "$(cat thr_test.series)/send-$(if [[ $(wc -l < requests) == 1 ]]; then echo first; else basename "$(head -1 requests)"; fi)/intent/body"
    if [[ $(wc -l < requests) == 2 ]]; then cp request delivered; exit 1; fi
    mkdir -p "$root/run/wave-1"
    git rev-parse HEAD > "$root/run/base"
    echo change >> fixture
    git -C "$PWD" commit -qs -F message --only -- fixture
    git diff HEAD^ HEAD -- fixture > "$root/run/wave-1/candidate.patch"
    printf 'wave\t1\nnext\tReadyForIntegrator\n' > "$root/run/decision"
    git rev-parse HEAD > "$root/accepted" ;;
*) exit 2 ;;
esac
DOUBLE
chmod +x bb
echo 'Test launcher receipt' > message
echo seed > fixture
git add -- fixture
git -C "$PWD" commit -qs -F message --only -- fixture
export scenario=handoff PILOT_MODE=continuous
: >requests
: >polls
if PILOT_ALULA_HANDOFF="$PWD/missing" timeout 25 bash -c 'observe "$@"' _ thr_test "$PWD" >preflight.log 2>&1; then exit 1; fi
test ! -s requests
test ! -e "$(cat thr_test.series)/send-first"
grep -q 'transport unavailable before reservation' "$(cat thr_test.series)/delivery.err" preflight.log
rc=0
timeout 30 bash -c 'observe "$@"' _ thr_test "$PWD" >delivery.log 2>&1 || rc=$?
test "$rc" = 1
test "$(wc -l < requests)" = 2
export session=$(cat thr_test.series) previous=$(head -1 requests) thread=thr_test
target=$(tail -1 requests)
id="$session/send-${previous##*/}"
test "$(cat "$id/target")" = "$target"
test "$(cat "$target/sending")" = "$session"
test "$(cat "$session/current")" = "$previous"
grep -Fq "Предыдущий запуск — $previous." delivered
grep -Fq "Каталог запуска $target." delivered
cmp delivered "$id/intent/body"
rm "$target/focus.message"
sha256sum delivered >body.sha
export here home="$PWD"
seq 12 | xargs -P 12 -n1 bash -c '"$pilot" --delivery Next >"repeat$1" 2>&1; test $? = 1' _
rc=0
timeout 25 bash -c 'observe "$@"' _ thr_test "$PWD" >retry.log 2>&1 || rc=$?
cat retry.log
test "$rc" = 1
test "$(wc -l < requests)" = 2
sha256sum -c body.sha
cmp delivered "$(sed -n 's/^Recovered //p' retry.log)"
for f in body sha256 session predecessor target thread;do
 cp "$id/intent/$f" original
 printf 'x' >>"$id/intent/$f"
 rc=0
 timeout 25 bash -c 'observe "$@"' _ thr_test "$PWD" >"bad-$f.log" 2>&1 || rc=$?
 test "$rc" = 1
 grep -Fxq INVALID "bad-$f.log"
 mv original "$id/intent/$f"
 test "$(wc -l < requests)" = 2
done
echo PASS
if [[ -n ${PILOT_ALULA_HANDOFF:-} ]]; then
    grep -q 'done .* lost no-reply' "$session"/alula-delivery/*.journal
    grep -q 'done .* applied sent' "$session"/alula-delivery/*.journal
    rc=0
    "$PILOT_ALULA_HANDOFF" deliver "$session" "${previous##*/}" "$thread" "$PWD/bb" || rc=$?
    test "$rc" = 3
    test "$(wc -l < requests)" = 2
    echo 'PASS direct Alula replay denied'
fi
