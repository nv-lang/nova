#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
source "$here/read-bb.sh"
pilot=$(realpath "${2:-$here/target/pilot}")
mkdir "${1:?new session scratch directory}"
cd "$1"
sleep() { echo "$1" >> delays; }
bb() {
    echo "$*" >> calls
    if [[ $(wc -l <calls) == 9 ]]; then echo recovered; return 0; fi
    echo '{"ok":false,"error":{"code":"http_503"}}'
    return 17
}
rc=0
pilot_read_bb "$PWD" "$pilot" "$here" output thr_test --json >reply || rc=$?
test "$rc" = 0
test "$(cat reply)" = recovered
test "$(wc -l <calls)" = 9
test "$(xargs <delays)" = '1 2 4 8 16 30 30 30'
bb() { echo denied >> calls; echo "HTTP 403" >&2; return 3; }
rc=0
pilot_read_bb "$PWD" "$pilot" "$here" show thr_test --json || rc=$?
test "$rc" = 3
for op in spawn tell archive; do
    if pilot_read_bb "$PWD" "$pilot" "$here" "$op" thr_test; then exit 1; fi
done
test "$(wc -l <calls)" = 10
test -z "$(find . -name 'read.*' -print -quit)"
echo 'PASS recovery after prolonged outage, terminal error, write exclusion and cleanup'
