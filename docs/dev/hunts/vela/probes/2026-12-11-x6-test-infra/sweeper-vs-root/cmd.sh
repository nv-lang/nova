#!/usr/bin/env bash
# Plays the sweeper that took the Vela runs: `rm -rf <base>/nova_tests-*` every 50 ms
# in a PRIVATE base, while NOVA_BIN runs a filtered suite. Prints ok/bad counts.
set -u
NOVA_BIN="${NOVA_BIN:?binary under test}"; N="${N:-10}"
T="$(mktemp -d)"; SW_TMP="$T"
( while :; do rm -rf "$SW_TMP"/nova_tests-* 2>/dev/null; sleep 0.05; done ) & SW=$!
trap 'kill $SW 2>/dev/null; wait $SW 2>/dev/null; rm -rf "$T"' EXIT
ok=0; bad=0
for i in $(seq 1 "$N"); do
    out="$(TMPDIR="$T" NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0 "$NOVA_BIN" test spec_tests std --filter park_core --timeout 120 2>&1)"; rc=$?
    if [ $rc -eq 0 ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "  run $i rc=$rc: $(printf '%s\n' "$out" | grep -m1 -E 'FAIL|No such file' | cut -c1-150)"; fi
done
echo "sweeper-vs-root: $NOVA_BIN — ok $ok, bad $bad (base private, sweep 50 ms)"
[ $bad -eq 0 ]
