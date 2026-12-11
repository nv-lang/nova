#!/usr/bin/env bash
# Census of EXPECT_* markers in spec_tests/conformance/standalone: no marker in the
# first 30 lines (the runner's reading window), marker not on line 1. Lists the files.
set -u
ROOT="${NOVA_REPO_ROOT:-$(cd "$(dirname "$0")/../../../../../../.." && pwd)}"
cd "$ROOT" || exit 1
git ls-files 'spec_tests/conformance/standalone/*.nv' > "${TMPDIR:-/tmp}/x6-census-all.$$"
total=$(wc -l < "${TMPDIR:-/tmp}/x6-census-all.$$")
: > "${TMPDIR:-/tmp}/x6-census-nomarker.$$"
while read -r f; do head -30 "$f" | grep -q "EXPECT_" || echo "$f" >> "${TMPDIR:-/tmp}/x6-census-nomarker.$$"; done < "${TMPDIR:-/tmp}/x6-census-all.$$"
nom=$(wc -l < "${TMPDIR:-/tmp}/x6-census-nomarker.$$")
top=$(grep -c '^spec_tests/conformance/standalone/[^/]*$' "${TMPDIR:-/tmp}/x6-census-nomarker.$$")
notline1=0
while read -r f; do t=$(grep -n '^[[:space:]]*//[!/]* *EXPECT_' "$f" | head -1 | cut -d: -f1); [ -n "$t" ] && [ "$t" != 1 ] && notline1=$((notline1+1)); done < "${TMPDIR:-/tmp}/x6-census-all.$$"
echo "fixture-marker-census: файлов $total, без маркера в первых 30 строках $nom (в корне standalone $top), маркер не на первой строке $notline1"
echo "список без маркера: ${TMPDIR:-/tmp}/x6-census-nomarker.$$"
rm -f "${TMPDIR:-/tmp}/x6-census-all.$$"
[ "$nom" -eq 159 ]
