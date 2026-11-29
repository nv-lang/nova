#!/bin/sh
# Every probe of the hunt, in PROGRAM mode (a probe directory is the program's
# root: NOVAC_SELF_PATH), by the Carina binary $NOVAC (default: novac/target/novac).
# Writes observed.txt beside each probe: the binary, rc, bytes, sha256 and the
# diagnostics. Run it once with the binary of the wave and once with the binary
# before it; the report quotes both.
cd "$(dirname "$0")" || exit 1
HERE="$(pwd)"
ROOT="$(cd "$HERE/../../../../.." && pwd)"
NOVAC="${NOVAC:-$ROOT/novac/target/novac}"
for d in "$HERE"/p*/; do
    p="$(basename "$d")"
    out="${TMPDIR:-/tmp}/hunt-c-name-door"
    mkdir -p "$out"
    ( cd "$ROOT" && NOVA_STD_PATH="$ROOT/std/src" NOVAC_SELF_PATH="$d" "$NOVAC" emit "$d/main.nv" ) \
        > "$out/$p.c" 2> "$out/$p.err"
    rc=$?
    {
        printf 'novac: %s (%s)\nrc=%s bytes=%s sha256=%s\n' "$NOVAC" "$(sha256sum < "$NOVAC" | cut -c1-12)" "$rc" \
            "$(wc -c < "$out/$p.c" | tr -d ' ')" "$(sha256sum < "$out/$p.c" | cut -c1-64)"
        grep -o '"code":"[^"]*","severity":"[^"]*".*"message":"[^"]*"' "$out/$p.c" | head -n 3 | cut -c1-400
        printf 'stderr lines: %s\n' "$(grep -c . "$out/$p.err")"
    } > "$d/observed.txt"
    printf '%s: ' "$p"; sed -n '2p' "$d/observed.txt"
done
