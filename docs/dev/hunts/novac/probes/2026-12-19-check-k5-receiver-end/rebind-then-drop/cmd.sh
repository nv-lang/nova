#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Run from the repository root, on the tree the report names.
#   NOVA_CARINA  -- a NATIVE Carina (novac) binary built from that tree without the Oracle;
#                  required; absolute, or relative to the repository root.
#   NOVA_ORACLE  -- the Oracle binary of the same tree, the behavior reference; default
#                  nova-cli/target/release/nova relative to the root. An empty string runs
#                  the native Carina alone.
# Prints each compiler's diagnostics as `<file>:<line> <code> <message>` and its exit code.
# Exit 0: the run completed. Exit 3: the runner itself failed: NOVA_CARINA unset or empty,
# a run outside the repository root, a missing probe or binary, a binary that did not start
# (exit 126, 127, killed by a signal), empty output of a refusing compiler, or an output line
# that is not valid JSON. A compiler's refusal is printed and never masked or turned into a
# runner error. Nothing is written inside the tree: output goes to a private temporary
# directory that is removed on exit.
set -u
fail() { echo "cmd.sh: $*" >&2; exit 3; }
# An unset or empty NOVA_CARINA is a runner error (exit 3), not a shell usage error (exit 2).
if [ "${NOVA_CARINA-unset}" = "unset" ] || [ -z "${NOVA_CARINA}" ]; then
    fail "NOVA_CARINA is not set: give a native Carina binary built from the tree under review"
fi
root=$PWD
test -f "$root/nova.toml" || fail "run from the repository root: no nova.toml in $root"
case $0 in /*) here=$(dirname "$0") ;; *) here=$root/$(dirname "$0") ;; esac
resolve() {
    case $1 in
        /*) printf '%s\n' "$1" ;;
        *) printf '%s\n' "$root/$1" ;;
    esac
}
oracle=$(resolve "${NOVA_ORACLE-nova-cli/target/release/nova}")
carina=$(resolve "$NOVA_CARINA")
test -s "$here/p.nv" || fail "probe file missing: $here/p.nv"
test -x "$carina" || fail "carina not found or not executable: $carina"
with_oracle=1
if [ "${NOVA_ORACLE-unset}" = "" ]; then with_oracle=0; fi
if [ "$with_oracle" = 1 ]; then
    test -x "$oracle" || fail "oracle not found or not executable: $oracle"
fi
work=$(mktemp -d "${TMPDIR:-/tmp}/probe.XXXXXX") || fail "mktemp failed"
trap 'rm -rf "$work"' 0 1 2 15
cd "$here" || fail "cannot enter $here"
# Exit 126, 127 and above mean the process did not run as a compiler (not executable,
# command not found, killed by a signal 128+n). They are never read as a refusal.
launched() {
    if [ "$2" -ge 126 ]; then fail "$1 did not run: exit $2$( [ "$2" -gt 128 ] && printf ' (signal %s)' "$(($2 - 128))" )"; fi
}
# Carina's answer is one JSON object per diagnostic and nothing else: every non-empty line
# must parse as a JSON object, a refusing run must name at least one, an accepting run none.
# Any other output is a runner error. Lines are cut to 240 columns here, after parsing, so a
# broken line cannot hide behind a truncating pipeline.
show() {
    python3 -I - "$1" "$2" "$3" <<'PY'
import json, sys
src = open(sys.argv[1], "rb").read()
raw = open(sys.argv[2], encoding="utf-8", errors="replace").read()
code = int(sys.argv[3])
rows = 0
for number, line in enumerate(raw.splitlines(), 1):
    line = line.strip()
    if not line:
        continue
    try:
        d = json.loads(line)
    except ValueError as error:
        sys.stderr.write("carina output line %d is not JSON: %s\n" % (number, line[:200] or "<empty>"))
        sys.exit(3)
    if not isinstance(d, dict):
        sys.stderr.write("carina output line %d is not a JSON object: %s\n" % (number, line[:200]))
        sys.exit(3)
    at = d.get("primary") or {}
    start = at.get("start", 0)
    rows += 1
    print(("%s:%d %s %s" % (at.get("file", "p.nv"), src[:start].count(b"\n") + 1, d.get("code", ""), d.get("message", "")))[:240])
# A refusal names at least one diagnostic; a success names none.
if code != 0 and rows == 0:
    sys.stderr.write("carina exit %d with no diagnostic\n" % code)
    sys.exit(3)
if code == 0 and rows != 0:
    sys.stderr.write("carina exit 0 with %d diagnostic(s)\n" % rows)
    sys.exit(3)
PY
    rc=$?
    [ "$rc" = 0 ] || fail "carina output could not be read (python exit $rc)"
}
if [ "$with_oracle" = 1 ]; then
    # The Oracle takes a package root (std with its manifest); Carina reads the sources of std
    # (std/src) and its own sources (novac/src), as the native chain does. The difference is
    # intended and is how each compiler is started everywhere in this repository.
    NOVA_STD_PATH="$root/std" "$oracle" check p.nv > "$work/oracle.raw" 2>&1; orc=$?
    launched oracle "$orc"
    test -s "$work/oracle.raw" || fail "oracle wrote no output (exit $orc)"
    echo "oracle exit=$orc"
    sed 's/\x1b\[[0-9;]*m//g' "$work/oracle.raw" | grep -a -E "error:|warning:|ok:" \
        | sed -E 's|^ +[^ ]*p\.nv:([0-9]+):[0-9]+: |p.nv:\1 |; s|^ok: .*/p\.nv$|ok: p.nv|' > "$work/oracle.out"
    cut -c1-240 "$work/oracle.out"
else
    echo "oracle skipped (NOVA_ORACLE is empty)"
fi
NOVA_STD_PATH="$root/std/src" NOVAC_SELF_PATH="$root/novac/src" NOVA_TARGET_OS=linux "$carina" check p.nv > "$work/carina.raw" 2>&1; crc=$?
launched carina "$crc"
if [ "$crc" -ne 0 ] && [ ! -s "$work/carina.raw" ]; then fail "carina exit $crc with no output"; fi
echo "carina exit=$crc"
if [ ! -s "$work/carina.raw" ]; then
    echo "carina: no diagnostics"
else
    show "$here/p.nv" "$work/carina.raw" "$crc" > "$work/carina.out"
    cut -c1-240 "$work/carina.out"
fi
exit 0
