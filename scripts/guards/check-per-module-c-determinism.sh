#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Compare the C artifacts of two independent nova build processes.
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
nova=$(realpath -- "${1:-$root/nova-cli/target/release/nova}")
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
        --toolchain clang --keep-artifacts -o "$work/$run/executable"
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

diff -qr -- "$work/first-c" "$work/second-c"
printf '%s\n' "check-per-module-c-determinism ok: per-module C output is byte-identical across two builds (${#modules[@]} module C files, ${#headers[@]} shared header; $source)"
