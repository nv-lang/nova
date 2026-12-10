#!/usr/bin/env bash
# Does scripts/guards/check-hunter-coverage.py fail on its own? Compiles it, runs it
# canonically, runs its selftest, then replays the CX9 message with `sh`. Green only
# when the canonical python runs exit 0.
set -u
ROOT="${NOVA_REPO_ROOT:-$(cd "$(dirname "$0")/../../../../../../.." && pwd)}"
G="$ROOT/scripts/guards/check-hunter-coverage.py"
python3 -I -m py_compile "$G"; echo "py_compile rc=$?"
python3 -I "$G" "$ROOT" 2>&1 | tail -1; echo "canonical python3 -I: rc=${PIPESTATUS[0]}"
mode=$(git ls-files -s "$G" | cut -c1-6); "$G" "$ROOT" >/dev/null 2>&1; rc=$?; echo "direct exec (git mode $mode): rc=$rc"
sh "$G" "$ROOT" 2>&1 >/dev/null | tail -1; echo "sh (the CX9 call): rc=${PIPESTATUS[0]}"
bash scripts/guards/selftest/test-check-hunter-coverage.sh 2>&1 | tail -1
