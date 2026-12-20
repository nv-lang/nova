#!/usr/bin/env bash
set -eu
guard="${NOVA_REPO_ROOT:?set the checkout root}/scripts/guards/check-fixture-marker.sh"
d=$(mktemp -d "${TMPDIR:-/tmp}/fixture-scan.XXXXXX")
mkdir "$d/std"
printf 'markerless=0\n' > "$d/base"
printf '// no-marker: imported helper\r\nfn helper() -> int => 1\r\n' > "$d/std/a.nv"
NOVA_FIXTURE_DIR="$d/std" NOVA_FIXTURE_MARKER_BASELINE="$d/base" sh "$guard" "$d"
