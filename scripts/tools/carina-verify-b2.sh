#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Source this file before dispatching any Carina executable checks.
_carina_verify_b2() {
    local root="$1" rev out binary
    out="${CARINA_BOOTSTRAP_DIR:?set CARINA_BOOTSTRAP_DIR to the verified build directory}"
    rev=$(git -C "$root" rev-parse --verify HEAD) || return 1
    binary=$(python3 "$root/scripts/tools/carina-linux-bootstrap.py" verify \
        --repo "$root" --revision "$rev" --out "$out") || return 1
    [[ -n "$binary" && -f "$binary" && -x "$binary" && "$binary" -ef "$out/b2" && -s "$out/build.log" ]] || return 1
    export NOVAC="$binary" CARINA_BUILD_LOG="$out/build.log"
}
_carina_verify_b2 "$1"
