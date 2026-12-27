#!/usr/bin/env bash
# Plan 197 — smoke test for the experimental `--strict-effects` CLI flag.
#
# The D89 EXPECT_* marker system driving `nova test` has no per-file CLI-flag
# support (parse_expect / test_runner.rs), so the pos/neg fixtures under
# spec_tests/strict_effects/ cannot be verified through the normal test
# runner. This script drives `nova check` directly instead, asserting the
# exact pass/fail pattern documented per-file in the fixtures' header
# comments: `pos_*.nv` must pass BOTH with and without the flag; `neg_*.nv`
# must pass WITHOUT the flag (byte-identical-behavior guarantee) and FAIL
# WITH the flag, with stderr containing the fixture's own `[E_...]` code.
#
# Usage: scripts/guards/strict_effects_smoke.sh [path/to/nova(.exe)]
# Default binary: nova-cli/target/debug/nova(.exe) relative to repo root.
#
# Plan 231 (docs/plans/231-bug-cycle-exit.md) treats this as one of the
# machine-enforcement guards for a norm the checker enforces only behind a
# flag (track Д — "machine enforcement of norms"). NOTE (verified
# 2026-07-27): NOT invoked by scripts/gate.sh or any .github/workflows/
# *.yml — run it by hand whenever spec_tests/strict_effects/ fixtures or
# the `--strict-effects` code path change.
set -euo pipefail
# Script lives in scripts/guards/ — repo root is two levels up.
cd "$(dirname "${BASH_SOURCE[0]:-$0}")/../.."

NOVA_BIN="${1:-nova-cli/target/debug/nova.exe}"
if [ ! -f "$NOVA_BIN" ]; then
    NOVA_BIN="nova-cli/target/debug/nova"
fi
if [ ! -f "$NOVA_BIN" ]; then
    echo "error: nova binary not found (looked for nova-cli/target/debug/nova[.exe])." >&2
    echo "Build it first: cd nova-cli && cargo build --bin nova" >&2
    exit 2
fi

FIXTURES_DIR="spec_tests/strict_effects"
fail_count=0
pass_count=0

check_pass() {
    local file="$1"; shift
    local label="$1"; shift
    if "$NOVA_BIN" "$@" check "$file" >/tmp/strict_effects_smoke.out 2>&1; then
        echo "PASS  $label"
        pass_count=$((pass_count + 1))
    else
        echo "FAIL  $label (expected PASS, got FAIL)"
        sed 's/^/      /' /tmp/strict_effects_smoke.out
        fail_count=$((fail_count + 1))
    fi
}

check_fail_with_code() {
    local file="$1"; local code="$2"
    if "$NOVA_BIN" --strict-effects check "$file" >/tmp/strict_effects_smoke.out 2>&1; then
        echo "FAIL  $file --strict-effects (expected FAIL with $code, got PASS)"
        fail_count=$((fail_count + 1))
    elif grep -q "\[$code\]" /tmp/strict_effects_smoke.out; then
        echo "PASS  $file --strict-effects (failed with $code, as expected)"
        pass_count=$((pass_count + 1))
    else
        echo "FAIL  $file --strict-effects (failed, but not with $code)"
        sed 's/^/      /' /tmp/strict_effects_smoke.out
        fail_count=$((fail_count + 1))
    fi
}

# №2670: the file must pass without the flag AND carry the code as a warning.
check_warn_with_code() {
    local file="$1"; local code="$2"
    if ! "$NOVA_BIN" check "$file" >/tmp/strict_effects_smoke.out 2>&1; then
        echo "FAIL  $file (no flag, expected PASS with $code as a warning, got FAIL)"
        sed 's/^/      /' /tmp/strict_effects_smoke.out
        fail_count=$((fail_count + 1))
    elif grep -q "\[$code\]" /tmp/strict_effects_smoke.out; then
        echo "PASS  $file (no flag, warning $code as expected)"
        pass_count=$((pass_count + 1))
    else
        echo "FAIL  $file (no flag, expected the warning $code, got none)"
        fail_count=$((fail_count + 1))
    fi
}

for f in "$FIXTURES_DIR"/pos_*.nv; do
    check_pass "$f" "$f (no flag)"
    check_pass "$f" "$f (--strict-effects)" --strict-effects
done

check_pass "$FIXTURES_DIR/neg_transitive_undeclared.nv" "neg_transitive_undeclared.nv (no flag)"
check_fail_with_code "$FIXTURES_DIR/neg_transitive_undeclared.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"

# Registry 221.1 No.1917 / D448 amendment 2026-11-29: the former
# `neg_erasure_fn_type.nv` (it pinned E_EFFECT_ERASED_IN_FN_TYPE) is rewritten
# as the positive `pos_erasure_slot_minimum.nv` and is driven by the pos_*
# loop above. Its runtime half (the call through the slot executes the value's
# effects) is judged by `nova test spec_tests` via its EXPECT_STDOUT marker.

# Registry 221.1 №1917: a call THROUGH A VALUE (fn-typed local/param, a
# closure, a method on a value receiver, a protocol / generic-bound parameter).
for f in "$FIXTURES_DIR"/neg_1917_*.nv; do
    check_pass "$f" "$(basename "$f") (no flag)"
    check_fail_with_code "$f" "E_UNDECLARED_TRANSITIVE_EFFECT"
done

# D432 (amendment of 2026-08-04): a cleanup that calls an effectful method
# declares the effect (the propagation to the enclosing function is
# conformance/neg/d432_effectful_cleanup_not_auto_neg.nv).
check_pass "$FIXTURES_DIR/neg_d432_cleanup_effect_hidden.nv" "neg_d432_cleanup_effect_hidden.nv (no flag)"
check_fail_with_code "$FIXTURES_DIR/neg_d432_cleanup_effect_hidden.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"

# Plan 279 Э1.д (D493 §2): an instantiated row variable is declared knowledge
# of the caller, judged hard under the flag (see the fixture's header).
check_pass "$FIXTURES_DIR/neg_effect_row_instantiation.nv" "neg_effect_row_instantiation.nv (no flag)"
check_fail_with_code "$FIXTURES_DIR/neg_effect_row_instantiation.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"

# D521: the effect of an omitted default belongs to the place of construction,
# in every literal form (D62). Controls: a pure default, an explicit value, a
# declared effect.
for f in "$FIXTURES_DIR"/neg_d521_*.nv; do
    check_pass "$f" "$(basename "$f") (no flag)"
    check_fail_with_code "$f" "E_UNDECLARED_TRANSITIVE_EFFECT"
done
# Registry 221.1 №2670: a test body notices the unhandled effect of a callee.
for f in "$FIXTURES_DIR"/neg_2670_*.nv; do
    check_pass "$f" "$(basename "$f") (no flag)"
    check_fail_with_code "$f" "E_UNDECLARED_TRANSITIVE_EFFECT"
done
check_warn_with_code "$FIXTURES_DIR/warn_2670_test_unhandled_effect.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"

# No. 2689: dispatch through an optional handler preserves its effect row.
check_pass "$FIXTURES_DIR/neg_2689_option_effect_handler.nv" "neg_2689_option_effect_handler.nv (no flag)"
check_fail_with_code "$FIXTURES_DIR/neg_2689_option_effect_handler.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"

# No. 2692: aliases preserve instantiated rows, while newtypes remain nominal.
check_pass "$FIXTURES_DIR/alias_carrier_2692/positive/control.nv" "alias carrier with both effects handled" --strict-effects
check_fail_with_code "$FIXTURES_DIR/alias_carrier_2692/negative/strict.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"
check_fail_with_code "$FIXTURES_DIR/alias_carrier_2692/nominal/nominal.nv" "E7301"

# No. 2693: the loop binding has the vector element's instantiated row.
check_pass "$FIXTURES_DIR/neg_2693_vector_loop_row.nv" "vector loop row in warning mode"
check_fail_with_code "$FIXTURES_DIR/neg_2693_vector_loop_row.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"

# Registry 221.1 №2654, D530 step A: a row variable of the callee is the
# caller's obligation once the argument or the receiver instantiates it.
# The same block, D530: the row a function value is known to have — through
# a record field, the result of a call, a name bound from either — is read at
# the call. Both halves share the `neg_2654_` prefix.
for f in "$FIXTURES_DIR"/neg_2654_*.nv; do
    check_pass "$f" "$(basename "$f") (no flag)"
    check_fail_with_code "$f" "E_UNDECLARED_TRANSITIVE_EFFECT"
done

# Registry 221.1 №2657: a record literal whose row variable is not written is
# not refused at the literal (D497 item 5); the obligation is the call's.
for f in "$FIXTURES_DIR"/neg_2657_*.nv; do
    check_pass "$f" "$(basename "$f") (no flag)"
    check_fail_with_code "$f" "E_UNDECLARED_TRANSITIVE_EFFECT"
done

echo
echo "===== strict_effects_smoke: $pass_count passed, $fail_count failed ====="
rm -f /tmp/strict_effects_smoke.out
[ "$fail_count" -eq 0 ]
