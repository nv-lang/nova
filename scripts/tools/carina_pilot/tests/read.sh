#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
pilot=$(realpath "${2:-$here/target/pilot}")
mkdir "${1:?new session scratch directory}"
cd "$1"
export PATH="$PWD:$PATH"
printf '#!/bin/sh\necho "$1" >> delays\n' >sleep
cat >bb <<'DOUBLE'
#!/bin/bash
    echo "$*" >> calls
    if [[ $(wc -l <calls) == 9 ]]; then echo recovered; exit 0; fi
    echo '{"ok":false,"error":{"code":"http_503"}}'
    exit 17
DOUBLE
chmod +x bb sleep
rc=0
"$pilot" --read "$PWD" output thr_test --json >reply || rc=$?
test "$rc" = 0
test "$(cat reply)" = recovered
test "$(wc -l <calls)" = 9
test "$(xargs <delays)" = '1 2 4 8 16 30 30 30'
printf '#!/bin/sh\necho denied >>calls\necho "HTTP 403" >&2\nexit 3\n' >bb
rc=0
"$pilot" --read "$PWD" show thr_test --json || rc=$?
test "$rc" = 3
for op in spawn tell archive; do
    if "$pilot" --read "$PWD" "$op" thr_test; then exit 1; fi
done
test "$(wc -l <calls)" = 10
test -z "$(find . -name 'read.*' -print -quit)"
echo 'PASS recovery after prolonged outage, terminal error, write exclusion and cleanup'
