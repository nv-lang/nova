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
    echo '{"ok":false,"error":{"code":"http_503"}}'
    return 17
}
rc=0
pilot_read_bb "$PWD" "$pilot" "$here" output thr_test --json >reply || rc=$?
test "$rc" = 17
test "$(wc -l <reply)" = 1
test "$(wc -l <calls)" = 7
test "$(xargs <delays)" = '1 2 4 8 16 30'
bb() { echo denied >> calls; echo "HTTP 403" >&2; return 3; }
rc=0
pilot_read_bb "$PWD" "$pilot" "$here" show thr_test --json || rc=$?
test "$rc" = 3
for op in spawn tell archive; do
    if pilot_read_bb "$PWD" "$pilot" "$here" "$op" thr_test; then exit 1; fi
done
test "$(wc -l <calls)" = 8
test -z "$(find . -name 'read.*' -print -quit)"
echo 'PASS retry bounds, terminal error, write exclusion and cleanup'
