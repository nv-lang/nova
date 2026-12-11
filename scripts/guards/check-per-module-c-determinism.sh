#!/usr/bin/env bash
# check-per-module-c-determinism.sh -- the per-module emission is deterministic.
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# WHY (docs/plans/297-per-module-cu.md, D506; docs/dev/rules-for-agents.md,
# "check-per-module-c-determinism.sh"). A program is built as several C
# translation units (module-*.c) and one shared header. The object cache
# reuses a compiled unit when its text is unchanged, so two independent builds
# of one program have to give byte-identical units and header: a unit whose
# text depends on a previous run or on the environment is recompiled every
# time at best, and at worst is reused when it should not be. The single-unit
# path is held by check-codegen-determinism.sh.
#
# WHAT IT CHECKS. Two `nova build` runs of one source with NOVA_MULTI_TU=1 in
# separate directories; the module units and the shared header of each run are
# collected and compared with `diff -qr`. A run must yield at least two units
# and exactly one shared header, otherwise there is nothing to compare and the
# guard says so.
#
# HOW TO RUN:
#   bash scripts/guards/check-per-module-c-determinism.sh [nova] [source]
# The first argument is the nova binary (default: nova-cli/target/release/nova),
# the second the program to build (default: examples/basics/records.nv).
# Called from scripts/gate.sh (push tier, after the compiler build).
# Selftest: scripts/guards/selftest/test-check-per-module-c-determinism.sh.
# Exit: 0 -- byte-identical; 1 -- a difference, or a run without the expected
# artifacts; 2 -- no verdict (the build did not complete): 2 is not a pass and
# not a FAIL.
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
nova=$(realpath -- "${1:-$root/nova-cli/target/release/nova}" 2>/dev/null) || {
    # No binary, no verdict: this used to end the script with code 1 and a line
    # from realpath alone, read as "emission is not deterministic".
    printf 'check-per-module-c-determinism: no verdict: nova binary not found (%s); build nova or pass its path\\n' \
        "${1:-$root/nova-cli/target/release/nova}" >&2
    exit 2
}
source=${2:-examples/basics/records.nv}
if [[ -n ${BB_THREAD_STORAGE:-} ]]; then
    scratch=$BB_THREAD_STORAGE/scratchpad
    mkdir -p -- "$scratch"
else
    scratch=${TMPDIR:-/tmp}
fi
work=$(mktemp -d -- "$scratch/nova-c-determinism.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

cd -- "$root"
for run in first second; do
    mkdir -- "$work/$run" "$work/$run-c"
    TMPDIR="$work/$run" TEMP="$work/$run" NOVA_MULTI_TU=1 "$nova" build "$source" \
        --toolchain clang --keep-artifacts -o "$work/$run/executable" || {
        # A build that did not complete says nothing about determinism. Under
        # `set -e` this used to end the script with code 1 and no line of its own.
        printf 'check-per-module-c-determinism: no verdict: nova build did not complete (%s)\n' "$source" >&2
        exit 2
    }
    find "$work/$run" -type f \( -name 'module-*.c' -o -name '*_common.h' \) \
        -exec sh -c 'dest=$1; shift; cp -- "$@" "$dest"' cp "$work/$run-c/" {} +
    shopt -s nullglob
    modules=("$work/$run-c"/module-*.c)
    headers=("$work/$run-c"/*_common.h)
    if (( ${#modules[@]} < 2 || ${#headers[@]} != 1 )); then
        printf '%s\n' 'Expected multiple module C files and one shared header.' >&2
        exit 1
    fi
done

diff -qr -- "$work/first-c" "$work/second-c" || {
    printf 'check-per-module-c-determinism FAIL: per-module C differs between two builds (%s)\n' "$source" >&2
    exit 1
}
printf '%s\n' "check-per-module-c-determinism ok: per-module C output is byte-identical across two builds (${#modules[@]} module C files, ${#headers[@]} shared header; $source)"
