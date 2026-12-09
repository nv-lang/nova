#!/usr/bin/env bash
# Проба «no-second-wake» (CX9, различитель): та же фикстура без второго
# будения. Ожидающий удержан дверью, будитель только публикует `go` и
# держит замок 100 мс. Выход 0 — 10 из 10 «park core deferred dispatch ok».
# Зелёная и на базе, и с правкой: показывает, что краснит именно второе
# будение, а не само удержание.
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
    elif printf '%s' "$out" | grep -q 'deferred dispatch ok'; then ok=$((ok + 1))
    else bad=$((bad + 1)); printf '%s\n' "$out" | tail -1; fi
done
echo "ok=$ok violation=$bad timeout=$hang"
[ "$ok" -eq 10 ]
