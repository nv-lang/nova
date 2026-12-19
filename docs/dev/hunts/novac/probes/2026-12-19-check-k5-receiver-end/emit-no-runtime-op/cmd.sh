#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Cell lower x K5. Run from the repository root, on the tree the report names.
#   NOVA_CARINA -- a NATIVE Carina (novac) binary built from that tree; required; absolute,
#                  or relative to the repository root.
# Emits C for a consuming method that ends its receiver with `consume @` on both paths
# and prints the function. Exit 0: the run completed. Exit 3: the runner itself failed: NOVA_CARINA unset or
# empty, a run outside the repository root, a missing probe file, a binary that did not
# start (exit 126, 127, a signal).
# Nothing is written inside the tree: the C goes to a private temporary directory.
set -u
fail() { echo "cmd.sh: $*" >&2; exit 3; }
# An unset or empty NOVA_CARINA is a runner error (exit 3), not a shell usage error (exit 2).
if [ "${NOVA_CARINA-unset}" = "unset" ] || [ -z "${NOVA_CARINA}" ]; then
    fail "NOVA_CARINA is not set: give a native Carina binary built from the tree under review"
fi
root=$PWD
test -f "$root/nova.toml" || fail "run from the repository root: no nova.toml in $root"
case $0 in /*) here=$(dirname "$0") ;; *) here=$root/$(dirname "$0") ;; esac
case $NOVA_CARINA in /*) carina=$NOVA_CARINA ;; *) carina=$root/$NOVA_CARINA ;; esac
test -s "$here/p.nv" || fail "probe file missing: $here/p.nv"
test -x "$carina" || fail "carina not found or not executable: $carina"
work=$(mktemp -d "${TMPDIR:-/tmp}/probe.XXXXXX") || fail "mktemp failed"
trap 'rm -rf "$work"' 0 1 2 15
cd "$here" || fail "cannot enter $here"
NOVA_STD_PATH="$root/std/src" NOVAC_SELF_PATH="$root/novac/src" NOVA_TARGET_OS=linux "$carina" emit --target-os linux p.nv > "$work/emit.c" 2>&1; rc=$?
# 126, 127 and above mean the process did not run as a compiler (not executable, not found,
# killed by a signal 128+n); they are never read as a result.
if [ "$rc" -ge 126 ]; then fail "carina did not run: exit $rc"; fi
test -s "$work/emit.c" || fail "carina emitted nothing (exit $rc)"
echo "carina emit exit=$rc"
start=$(grep -a -n '^static nova_unit novac_fn_hunt_p21_choose' "$work/emit.c" | tail -1 | cut -d: -f1)
test -n "$start" || fail "function novac_fn_hunt_p21_choose not found in the emitted C"
end=$(awk -v s="$start" 'NR > s && /^}/ { print NR; exit }' "$work/emit.c")
test -n "$end" || fail "end of novac_fn_hunt_p21_choose not found"
sed -n "${start},${end}p" "$work/emit.c"
echo "lines of the function body: $((end - start - 1)); statements that free or clean:"
sed -n "${start},${end}p" "$work/emit.c" | grep -a -c -E 'nova_free|consume_close|consume_cleanup|nova_drop'
exit 0
