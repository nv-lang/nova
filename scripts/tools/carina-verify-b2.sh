#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Source this file before dispatching any Carina executable checks.
_carina_verify_b2() {
    local root="$1" rev out binary
    out="${CARINA_BOOTSTRAP_DIR:-}"
    if [[ -z "$out" ]]; then
        echo "carina-verify-b2: set CARINA_BOOTSTRAP_DIR to the verified build directory" >&2
        return 1
    fi
    rev=$(git -C "$root" rev-parse --verify HEAD) || return 1
    binary=$(python3 "$root/scripts/tools/carina-linux-bootstrap.py" verify \
        --repo "$root" --revision "$rev" --out "$out") || return 1
    [[ -n "$binary" && -f "$binary" && -x "$binary" && "$binary" -ef "$out/b2" && -s "$out/build.log" ]] || {
        echo "carina-verify-b2: invalid b2 or build log in $out" >&2
        return 1
    }
    export NOVAC="$binary" CARINA_BUILD_LOG="$out/build.log"
}
_carina_verify_b2 "$1"
