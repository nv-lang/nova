#!/usr/bin/env bash
# Linux TSan acceptance for fibers and nvchan (registry row 1041).
# Usage: bash scripts/guards/tsan_concurrency.sh [fixture.nv ...]

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

if [ "$#" -eq 0 ]; then
    set -- spec_tests/conformance/standalone/fiber_park_until.nv \
        spec_tests/conformance/standalone/nvchan_mpmc_ring_stress.nv \
        spec_tests/conformance/standalone/nvchan_select_mn_stress.nv \
        spec_tests/conformance/standalone/nvchan_select_cancel.nv
fi

for fixture in "$@"; do
    bash scripts/tools/tsan-smoke.sh "$fixture"
done
echo "TSan gate: $# fixtures passed"
