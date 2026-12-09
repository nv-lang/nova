#!/usr/bin/env bash
# Проба «condvar-notify-twice» (CX9, путь примитива): два будения одного
# ожидающего из одной критической секции Condvar — notify_one() и
# notify_all() под замоком вызывающего, до unlock. Выход 0 — 10 из 10
# «condvar notify twice ok»; 1 — нарушение или таймаут 30 с (ожидающий
# не дошёл до done).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build "$HERE/probe.nv" -o "$BIN/probe" >"$BIN/log" 2>&1 || {
    echo "проба: не собралась"; tail -3 "$BIN/log"; exit 2; }
ok=0; bad=0; hang=0
for i in $(seq 1 10); do
    out="$(NOVA_CACHE=0 NOVA_MAXPROCS=2 NOVA_GC_INCREMENTAL=0 timeout 30 "$BIN/probe" 2>&1)"
    rc=$?
    if [ $rc -eq 124 ]; then hang=$((hang + 1))
    elif printf '%s' "$out" | grep -q 'condvar notify twice ok'; then ok=$((ok + 1))
    else bad=$((bad + 1)); printf '%s\n' "$out" | tail -1; fi
done
echo "ok=$ok violation=$bad timeout=$hang"
[ "$ok" -eq 10 ]
