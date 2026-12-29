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
    if [[ $scenario == continue && -s requests && ! -e interrupted ]]; then
        touch interrupted
        printf partial
        echo "Error: HTTP 502: bb connect: tunnel reconnected mid-request" >&2
        exit 1
    fi
    if [[ $scenario == continue && -e interrupted && ! -e recovered ]]; then touch recovered; fi
    case $scenario in
        lost|missing|partial|stale|failed|empty|collection|unrelated|rename)
            if [[ -s requests ]]; then
                if (( $(wc -l < polls) >= 2 )); then touch "$(tail -1 requests)/stop"
                else echo waiting >> polls; fi
            fi ;;
    esac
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
    printf '[06:39:03] attempt\t1\n[06:39:03] result_code\t1\n[06:39:03] next\tReplan\n' >> "$root/operator.log"
    printf "[06:01:02] Проверка оператора\n" >> "$root/operator.log"
    printf "[07:08:09] [1/2 · 3] Проверяю пример\n[1/0 · 0] Проверяю партию\n" > "$root/run/progress"
    printf '[08:15:05] [1/1 · 2] Возвращаю правку с замечаниями: P18 PostgreSQL\n[08:15:07] [1/1 · 2] author thr_a: P18 PostgreSQL\n[08:15:07] [1/1 · 2] Жду результат автора: P18 PostgreSQL\n[08:16:00] [1/1 · 2] Начинаю независимое ревью: P18 PostgreSQL\n[08:16:01] [1/1 · 2] reviewer thr_b: P18 PostgreSQL\n' >> "$root/run/progress"
    if [[ $(wc -l < requests) == 2 ]]; then touch "$root/stop"; exit; fi
    mkdir "$root/run/wave-1"
    git rev-parse HEAD > "$root/run/base"
    if [[ $scenario == rename ]]; then
        cp rename-source.nv rename-target.nv
        git add -- rename-target.nv
        git rm -q --cached -- rename-source.nv
        git diff --cached --find-renames --binary > "$root/run/wave-1/candidate.patch"
        grep -Fxq 'rename from rename-source.nv' "$root/run/wave-1/candidate.patch"
        # Accept the destination while retaining the source in the committed tree.
        git add -- rename-source.nv
        git -C "$PWD" commit -qs -F message --only -- rename-target.nv
    elif [[ $scenario == moved || $scenario == lost ]]; then
        mkdir -p suite
        echo "test \"$scenario\" {" > suite/new_test.nv
        git diff --no-index /dev/null suite/new_test.nv > "$root/run/wave-1/candidate.patch" || test $? = 1
        if [[ $scenario == moved ]]; then cat suite/new_test.nv >> suite/all_test.nv
        else echo 'test "other" {' >> suite/all_test.nv; fi
        git add -- suite/all_test.nv
        git -C "$PWD" commit -qs -F message --only -- suite/all_test.nv
        printf 'suite/new_test.nv\tsuite/all_test.nv\t%s\t%s\n' \
            "$(git hash-object "$root/run/wave-1/candidate.patch")" "$(git rev-parse HEAD:suite/all_test.nv)" > "$root/test-moves.tsv"
    else
    echo "$scenario" >> fixture
    git add -- fixture
    git -C "$PWD" commit -qs -F message --only -- fixture
    git diff HEAD^ HEAD -- fixture > "$root/run/wave-1/candidate.patch"
    fi
    printf 'wave\t1\nnext\tReadyForIntegrator\n' > "$root/run/decision"
    case $scenario in
        collection)
            mkdir "$root/run/plan"
            echo "D27. Сохранить размер массива" > "$root/run/plan/1.title"
            printf 'attempt\t1\ncleanup\t0\nСбор результатов приостановлен.\nresult_code\t2\nslot\t1\nstatus\t4\ntotal\t4\nwave\t1\nnext\tTransportFailure\n' > "$root/run/decision"
            exit ;;
        empty) printf "next\tNoDelta\n" > "$root/run/decision"; exit ;;
        failed) printf 'next\tBatchExhausted\n' > "$root/run/decision" ;;
        unrelated) sed -i 's|/fixture|/another|g' "$root/run/wave-1/candidate.patch" ;;
        missing) exit ;;
        partial) printf "abc\nancestor\t1" > "$root/accepted"; exit ;;
        stale) git rev-parse HEAD^ > "$root/accepted"; exit ;;
    esac
    git rev-parse HEAD > "$root/accepted" ;;
*) exit 2 ;;
esac
DOUBLE
chmod +x bb
echo 'Test launcher receipt' > message
echo seed > fixture
echo rename-fixture > rename-source.nv
git add -- fixture rename-source.nv
git -C "$PWD" commit -qs -F message --only -- fixture rename-source.nv
for scenario in continue moved lost missing partial stale failed empty collection unrelated rename once; do
    export scenario PILOT_MODE=continuous
    if [[ $scenario == once ]]; then PILOT_MODE=once; fi
    : > requests
    : > polls
    timeout 25 bash -c 'observe "$@"' _ thr_test "$PWD" > "$scenario.log"
    case $scenario in
        continue|moved)
            test -e recovered
            test "$(sort -u requests | wc -l)" = 2
            test "$(wc -l < requests)" = 2
            grep -Fq "$(head -1 requests)" request
            grep -Fq "$(tail -1 requests)" "$scenario.log" ;;
        rename)
            test "$(wc -l < requests)" = 1
            test "$(wc -l < polls)" = 2
            grep -Fq 'В коммитах нет файла кандидата rename-source.nv' "$scenario.log" ;;
        once) test "$(wc -l < requests)" = 1; test ! -s polls ;;
        *) test "$(wc -l < requests)" = 1; test "$(wc -l < polls)" = 2 ;;
    esac
    echo "PASS $scenario"
done

grep -Fq 'Задача 1 из 4 — D27. Сохранить размер массива' collection.log
test "$(grep -c 'Сбор результатов приостановлен' collection.log)" = 1
if grep -Eq 'TransportFailure|^(attempt|cleanup|slot|result_code|status|total|wave|next)[[:space:]]' collection.log; then exit 1; fi
if grep -q $'\t' missing.log; then exit 1; fi
test "$(grep -c 'P18 PostgreSQL' missing.log)" = 2
grep -Fq 'Возвращаю правку с замечаниями: P18 PostgreSQL' missing.log
grep -Fq 'Начинаю независимое ревью: P18 PostgreSQL' missing.log
grep -Fxq "[06:01:02] Проверка оператора" missing.log
grep -Fxq "[07:08:09] [Волна 1, задача 2, попытка 3] Проверяю пример" missing.log
grep -Fq "[Волна 1, вся партия] Проверяю партию" missing.log
if grep -Eq "^(wave|slot|next|attempt|result_code|status)[[:space:]]" missing.log; then exit 1; fi
grep -q "отчёт без изменений" empty.log
grep -q "Итог партии — BatchExhausted" failed.log
if grep -q "Жду подтверждения" empty.log failed.log; then exit 1; fi
grep -q "Жду подтверждения" missing.log
grep -q "Жду подтверждения" partial.log

for scenario in busy transport; do
    export scenario PILOT_MODE=continuous
    : > requests
    rc=0
    timeout 25 bash -c 'observe "$@"' _ thr_test "$PWD" > "$scenario.log" 2>&1 || rc=$?
    test "$rc" = 1
    if [[ $scenario == busy ]]; then test ! -s requests; else test "$(wc -l < requests)" = 1; fi
    echo "PASS $scenario"
done

# Replaying the same acting call must never send another request.
session=$(mktemp -d "$PWD/series.XXXXXXXX")
export session
mkdir "$session/send-first"
: > requests
if thread= home=$PWD "$pilot" --delivery Start 2>replay.log; then exit 1; fi
test ! -s requests
grep -q send-first replay.log
echo "PASS replay"

# The transport double consumed its request and returned failure. A new process
# must remember this even though the old process wrote no current receipt.
if timeout 25 bash -c 'observe "$@"' _ thr_test "$PWD" >retry.log 2>&1; then exit 1; fi
grep -Fq 'Повтора не будет' retry.log
test ! -s requests
echo "PASS ambiguous transport across sessions"

# Interrupt after a completed submission. A different checkout cannot adopt it.
export scenario=continue
export PILOT_MODE=continuous
mkdir -p nested/tools
home=$PWD
mkdir other
git -C other init -q
sed -i '/echo progress/a\    if [[ $scenario == pause ]]; then touch "$root/stop"; exit; fi' bb
session=$(mktemp -d "$home/series.XXXXXXXX")
root=$(mktemp -d "$home/managed.XXXXXXXX")
echo "$session" > thr_resume.series
printf '%s-%s%s\n' "$(sha256sum < "$pilot" | cut -d' ' -f1)" "$(sha256sum < "${PILOT_EXECUTOR_CLI:-$here/target/alula}" | cut -d' ' -f1)" "${PILOT_WORKER_PROFILE:+-$PILOT_WORKER_PROFILE}" > "$session/executor.pin"
echo "$session" > "$root/sent"
echo "$root" > "$session/current"
echo "$home" > "$session/repository"
echo thr_resume > "$session/owner"
git rev-parse HEAD > "$root/base"
mkdir -p "$root/run/wave-1"
cp "$root/base" "$root/run/base"
echo resume >> fixture
git -C "$PWD" commit -qs -F message --only -- fixture
git diff HEAD^ HEAD -- fixture > "$root/run/wave-1/candidate.patch"
printf 'wave\t1\nnext\tReadyForIntegrator\n' > "$root/run/decision"
git rev-parse HEAD > "$root/accepted"
echo L001 > "$root/focus.key"
echo L001 > thr_resume.focus
mkdir -p "$root/verified" examples/basics
file=examples/basics/arithmetic.nv
echo fixture > "$file"
sha=$(sha256sum "$file" | cut -d' ' -f1)
printf 'L001\t%s\t%s\t%s\treject\treject\t0\n' "$file" "$sha" "$sha" > "$root/verified/results.tsv"
echo '{"message":"subset"}' > "$root/verified/L001-current.log"
if (cd other && bash -c 'observe "$@"' _ thr_resume "$home") >other.log 2>&1; then exit 1; fi
grep -Fq 'другого дерева' other.log
test ! -s requests
# Missing proof before dispatch may be repaired and retried.
mv "$file" source
if timeout 10 bash -c 'observe "$@"' _ thr_resume "$home" >broken.log 2>&1; then exit 1; fi
test ! -e "$session/send-${root##*/}"
test ! -s requests
mv source "$file"
export scenario=pause
(cd nested/tools && timeout 10 bash -c 'observe "$@"' _ thr_resume "$home") >resume.log 2>&1
test "$(wc -l < nested/tools/requests)" = 1
grep -Fq "$root" nested/tools/request
grep -Fq 'Продолжай L001' nested/tools/request
test ! -e thr_resume.series
echo "PASS pinned checkout, preflight repair and resume from nested directory"
