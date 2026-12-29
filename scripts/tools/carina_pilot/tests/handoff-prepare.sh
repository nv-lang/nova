#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Test doubles only. The stub delegates ProcessCall to a real local executor.
set -euo pipefail
export home=${1:?new absolute test directory}
pilot=${2:?absolute pilot}
export TEST_CLI=${3:?absolute alula}
mkdir -m 700 "$home"
cd "$home"
export TEST_MODE=${4:-stub}
[[ "$TEST_MODE" == stub || "$TEST_MODE" == cli ]]
export PILOT_ALULA_CLI="$home/prepare-double"
cat > prepare-double <<'STUB'
#!/bin/bash
set -eu
case "$1" in
--version) exec "$TEST_CLI" --version ;;
prepare)
    test "$#" = 10
    test "$2 $3 $5 $6 $7 $8 $9 ${10}" = 'machine.md --id --registry registry.md --config executor.toml --input input.json'
    test "$4" = "$(cut -d' ' -f1 identity)"
    sha256sum machine.md registry.md executor.toml input.json grant.json > bundle.check
    if test -f bundle; then cmp bundle bundle.check; else cp bundle.check bundle; fi
    if test "$TEST_MODE" = cli; then
        "$TEST_CLI" "$@" > prepared
        test ! -s prepared
        test ! -s ../requests
    fi
    if test -f ../lose-prepare; then rm ../lose-prepare; exit 1; fi ;;
resume)
    sha256sum --quiet -c bundle
    test "$2" = "$(cut -d' ' -f1 identity)"
    if test "$TEST_MODE" = cli; then
        "$TEST_CLI" "$@" > response
    else
        "$TEST_CLI" start machine.md --registry registry.md --config executor.toml --input input.json > response
    fi
    if test -f ../lose-response; then exit 1; fi
    if test "$TEST_MODE" = cli; then cat response; else sed "1s/.*/instance $2/" response; fi ;;
*) exit 9 ;;
esac
STUB
cat > bb <<'DOUBLE'
#!/bin/bash
set -eu
test "$#" = 7
expected=(thread tell thr_test --mode auto --message-file -)
for arg in "${expected[@]}"; do test "$1" = "$arg"; shift; done
cat > received
cmp received ../intent/body
test "$(sha256sum grant.json | cut -d' ' -f1)" = "$(cut -d' ' -f2 identity)"
case "$(cat ../case)" in
reject) test ! -s ../requests; printf 'Rejected %s\n' "$(cat identity)"; exit 1 ;;
wrong) echo 'Rejected wrong'; exit 1 ;;
esac
echo accepted >> ../requests
if test "$(cat ../case)" = stale; then
    printf 'Rejected %s\n' "$(cat ../../send-managed.reject/executor/identity)"
    exit 1
fi
if test "$(cat ../case)" = lost; then exit 1; fi
printf 'Applied %s\n' "$(cat identity)"
DOUBLE
chmod 700 bb prepare-double
session=$home/series.test
mkdir "$session"
invoke() {
    local rc=0
    "$pilot" "${3:-deliver}" "$session" "$key" thr_test "$home/bb" > "$send/result" || rc=$?
    test "$rc" = "$1"
    test "$(cat "$send/result")" = "$2"
}
for scenario in applied reject lost wrong stale destroy; do
    key=managed.$scenario
    if test "$scenario" = applied; then key=first; fi
    send=$session/send-$key
    mkdir -p "$send/intent"
    printf %s "$session" > "$send/intent/session"
    printf %s "$key" > "$send/intent/predecessor"
    printf thr_test > "$send/intent/thread"
    echo "$home/managed.$scenario" > "$send/target"
    cp "$send/target" "$send/intent/target"
    printf 'Pilot "%s" тест\n\n' "$scenario" > "$send/intent/body"
    sha256sum "$send/intent/body" | cut -d' ' -f1 | tr -d '\n' > "$send/intent/sha256"
    echo "$scenario" > "$send/case"
    : > "$send/requests"
    if test "$scenario" = applied; then
        printf '#!/bin/sh\necho "alula 0.37.0 (old)"\n' > old-cli
        chmod 700 old-cli
        PILOT_ALULA_CLI="$home/old-cli" invoke 2 ''
        test ! -e "$send/executor/executor.pin"
        test ! -s "$send/requests"
    fi
    if test "$scenario" = destroy; then
        touch "$send/lose-response" "$send/lose-prepare"
        invoke 2 ''
        test ! -s "$send/requests"
        cp "$send/executor/identity" "$send/original"
        if test "$TEST_MODE" = cli; then
            (
                cd "$send/executor"
                id=$(cut -d' ' -f1 identity)
                for edit in '.argv[2]="thr_other"' '.stdin |= rtrimstr("\n")'; do
                    jq -cj "$edit" grant.json > changed.json
                    test "$(sha256sum changed.json | cut -d' ' -f1)" != "$(cut -d' ' -f2 identity)"
                    jq "$edit" input.json > changed-input.json
                    if "$TEST_CLI" prepare machine.md --id "$id" --registry registry.md \
                        --config executor.toml --input changed-input.json; then
                        echo "Unexpected acceptance of $edit" >&2
                        exit 1
                    fi
                    test ! -s ../requests
                done
            )
        fi
    fi
    count=1
    case "$scenario" in
        applied) invoke 0 Applied ;;
        reject) invoke 1 Rejected; count=0 ;;
        wrong) invoke 3 Unknown; count=0 ;;
        *) invoke 3 Unknown ;;
    esac
    case "$scenario" in
        applied|destroy) expected=Applied ;;
        reject) expected=Rejected ;;
        *) expected=Unknown ;;
    esac
    grep -Fxq "finished $expected" "$send/executor/response"
    jq -j .stdin "$send/executor/grant.json" | cmp - "$send/intent/body"
    jq -e --arg program "$home/bb" --arg folder "$send/executor" '
      .program == $program and .folder == $folder and .lifetime == "foreground" and
      .argv == ["thread","tell","thr_test","--mode","auto","--message-file","-"]
    ' "$send/executor/grant.json" >/dev/null
    invoke 3 Unknown
    case "$scenario" in
        applied) invoke 0 Applied delivery-result ;;
        reject) invoke 1 Rejected delivery-result ;;
        *) invoke 3 Unknown delivery-result ;;
    esac
    if [[ $scenario == applied || $scenario == reject ]]; then
        for field in identity submitted grant.json input.json outcome; do
            file="$send/executor/$field"
            cp "$file" "$send/original-$field"
            printf x >> "$file"
            invoke 2 '' delivery-result
            mv "$send/original-$field" "$file"
        done
    fi
    cmp "$send/intent/body" "$send/executor/received"
    if test "$scenario" = destroy; then cmp "$send/original" "$send/executor/identity"; fi
    test "$(wc -l < "$send/requests")" = "$count"
    echo "PASS $scenario"
done
