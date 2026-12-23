#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Exercise the launcher without contacting bb or launching workers.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir "${1:?new absolute test directory}"
cd "$1"
export PATH="$PWD:$PATH"
git init -q
cat > bb <<'DOUBLE'
#!/usr/bin/env bash
set -eu
case $2 in
show) echo '{"thread":{"status":"idle","projectId":"proj_test"}}' ;;
output) echo 'done' ;;
tell)
    cat > request
    root=$(sed -n 's/^Каталог запуска \([^ ]*\)\. Подготовь.*/\1/p' request)
    echo "$root" >> requests
    mkdir "$root/run"
    echo progress > "$root/operator.log"
    if [[ $(wc -l < requests) == 2 ]]; then touch "$root/stop"; exit; fi
    echo "$scenario" >> fixture
    git add -- fixture
    git -C "$PWD" commit -qs -F message --only -- fixture
    printf 'next\tReadyForIntegrator\n' > "$root/run/decision"
    case $scenario in
        failed) printf 'next\tBatchExhausted\n' > "$root/run/decision" ;;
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
for scenario in continue missing stale failed once; do
    export scenario PILOT_MODE=continuous
    if [[ $scenario == once ]]; then PILOT_MODE=once; fi
    : > requests
    : > polls
    timeout 10 bash "$here/managed.sh" thr_test "$PWD" /bin/true > "$scenario.log"
    case $scenario in
        continue) test "$(sort -u requests | wc -l)" = 2 ;;
        once) test "$(wc -l < requests)" = 1; test ! -s polls ;;
        *) test "$(wc -l < requests)" = 1; test "$(wc -l < polls)" = 2 ;;
    esac
    echo "PASS $scenario"
done
