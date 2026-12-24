#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
set -euo pipefail
ulimit -c 0
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
clang -O0 -ffunction-sections -fdata-sections -Wl,--gc-sections -Wl,--wrap=uv_timer_start \
  -D_GNU_SOURCE -DNOVA_USE_LIBUV=1 -DNOVA_GC_BOEHM -DGC_THREADS -I compiler-codegen -I /usr/include/gc \
  spec_tests/conformance/standalone/p279_owner/timer_start_failure.c \
  compiler-codegen/nova_rt/{alloc_boehm,effects,fibers,fiber_arena,fiber_arena_win,fiber_stats,runtime,typeid,segv_diag,net,fs,process,eventloop}.c \
  -luv -lgc -pthread -ldl -lrt -lm -o "$work/test"
timeout 8 "$work/test" || {
    status=$?
    if (( status == 124 )); then
        echo "p279 timer failure probe timed out after 8s (inconclusive)" >&2
    fi
    exit "$status"
}
