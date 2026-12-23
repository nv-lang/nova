#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Exercise the launcher without contacting bb or launching workers.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${2:-$here/target/pilot}")
mkdir "${1:?new absolute test directory}"
cd "$1"
export PATH="$PWD:$PATH"
git init -q
cat > bb <<'DOUBLE'
#!/usr/bin/env bash
set -eu
case $2 in
show)
    state=idle
    if [[ $scenario == busy ]]; then state=active; fi
    printf '{"thread":{"status":"%s","projectId":"proj_test"}}\n' "$state" ;;
output) echo 'done' ;;
tell)
    cat > request
    root=$(sed -n 's/^Каталог запуска \([^ ]*\)\. Подготовь.*/\1/p' request)
    echo "$root" >> requests
    if [[ $scenario == transport ]]; then exit 1; fi
    mkdir "$root/run"
    echo progress > "$root/operator.log"
    if [[ $(wc -l < requests) == 2 ]]; then touch "$root/stop"; exit; fi
    mkdir "$root/run/wave-1"
    git rev-parse HEAD > "$root/run/base"
    echo "$scenario" >> fixture
    git add -- fixture
    git -C "$PWD" commit -qs -F message --only -- fixture
    git diff HEAD^ HEAD -- fixture > "$root/run/wave-1/candidate.patch"
    printf 'wave\t1\nnext\tReadyForIntegrator\n' > "$root/run/decision"
    case $scenario in
        failed) printf 'next\tBatchExhausted\n' > "$root/run/decision" ;;
        unrelated) sed -i 's|/fixture|/another|g' "$root/run/wave-1/candidate.patch" ;;
        missing) exit ;;
        stale) git rev-parse HEAD^ > "$root/accepted"; exit ;;
    esac
    git rev-parse HEAD > "$root/accepted" ;;
*) exit 2 ;;
esac
DOUBLE
cat > sleep <<'DOUBLE'
#!/usr/bin/env bash
# End a paused run after proving it did not resubmit.
echo waiting >> polls
if (( $(wc -l < polls) >= 2 )); then touch "$(tail -1 requests)/stop"; fi
DOUBLE
chmod +x bb sleep
echo 'Test launcher receipt' > message
echo seed > fixture
git add -- fixture
git -C "$PWD" commit -qs -F message --only -- fixture
for scenario in continue missing stale failed unrelated once; do
    export scenario PILOT_MODE=continuous
    if [[ $scenario == once ]]; then PILOT_MODE=once; fi
    : > requests
    : > polls
    timeout 10 bash "$here/managed.sh" thr_test "$PWD" "$pilot" > "$scenario.log"
    case $scenario in
        continue)
            test "$(sort -u requests | wc -l)" = 2
            test "$(wc -l < requests)" = 2
            grep -Fq "$(head -1 requests)" request
            grep -Fq "$(tail -1 requests)" continue.log ;;
        once) test "$(wc -l < requests)" = 1; test ! -s polls ;;
        *) test "$(wc -l < requests)" = 1; test "$(wc -l < polls)" = 2 ;;
    esac
    echo "PASS $scenario"
done

for scenario in busy transport; do
    export scenario PILOT_MODE=continuous
    : > requests
    rc=0
    timeout 10 bash "$here/managed.sh" thr_test "$PWD" "$pilot" > "$scenario.log" 2>&1 || rc=$?
    test "$rc" = 1
    if [[ $scenario == busy ]]; then test ! -s requests; else test "$(wc -l < requests)" = 1; fi
    echo "PASS $scenario"
done

# Replaying the same acting call must never send another request.
session=$(mktemp -d "$PWD/replay.XXXXXXXX")
export session
mkdir "$session/send-first"
: > requests
if bash "$here/series-action.sh" Start 2>replay.log; then exit 1; fi
test ! -s requests
grep -q send-first replay.log
echo "PASS replay"
