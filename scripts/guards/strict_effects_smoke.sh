#!/usr/bin/env bash
# Plan 197 — smoke test for the experimental `--strict-effects` CLI flag.
#
# The default invocation checks the legacy smoke cases and the D448/D529/D530
# row fixtures. The push gate runs the focused row cases after building nova.
# The same row fixtures also carry EXPECT_COMPILE_WARNING for ordinary nova test.
#
# Usage: scripts/guards/strict_effects_smoke.sh [path/to/nova(.exe)] [--focused]
# Default binary: nova-cli/target/debug/nova(.exe) relative to repo root.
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
output=$(mktemp "${TMPDIR:-/tmp}/nova-strict-effects.XXXXXXXX")
trap 'rm -f -- "$output"' EXIT

check_pass() {
    local file="$1"; shift
    local label="$1"; shift
    if "$NOVA_BIN" "$@" check "$file" >"$output" 2>&1; then
        echo "PASS  $label"
        pass_count=$((pass_count + 1))
    else
        echo "FAIL  $label (expected PASS, got FAIL)"
        sed 's/^/      /' "$output"
        fail_count=$((fail_count + 1))
    fi
}

check_fail_with_code() {
    local file="$1"; local code="$2"
    if "$NOVA_BIN" --strict-effects check "$file" >"$output" 2>&1; then
        echo "FAIL  $file --strict-effects (expected FAIL with $code, got PASS)"
        fail_count=$((fail_count + 1))
    elif grep -q "\[$code\]" "$output"; then
        echo "PASS  $file --strict-effects (failed with $code, as expected)"
        pass_count=$((pass_count + 1))
    else
        echo "FAIL  $file --strict-effects (failed, but not with $code)"
        sed 's/^/      /' "$output"
        fail_count=$((fail_count + 1))
    fi
}

# №2670: the file must pass without the flag AND carry the code as a warning.
check_warn_with_code() {
    local file="$1"; local code="$2"
    if ! "$NOVA_BIN" check "$file" >"$output" 2>&1; then
        echo "FAIL  $file (no flag, expected PASS with $code as a warning, got FAIL)"
        sed 's/^/      /' "$output"
        fail_count=$((fail_count + 1))
    elif grep -q "^  warning: .*\[$code\]" "$output"; then
        echo "PASS  $file (no flag, warning $code as expected)"
        pass_count=$((pass_count + 1))
    else
        echo "FAIL  $file (no flag, expected the warning $code, got none)"
        fail_count=$((fail_count + 1))
    fi
}

# In these dual-mode fixtures, "warn" pins the same source line in both
# modes. "expect" pins a named-function check that runs only in strict mode.
# Match primary diagnostics by file, location, severity and code.
check_row_pins() {
    local file="$1" mode="$2" status=0
    local -a flags=()
    if [ "$mode" = strict ]; then flags+=(--strict-effects); fi
    "$NOVA_BIN" "${flags[@]}" check "$file" >"$output" 2>&1 || status=$?
    if { [ "$mode" = ordinary ] && [ "$status" -eq 0 ]; } ||
       { [ "$mode" = strict ] && [ "$status" -eq 1 ]; }; then
        if awk -v mode="$mode" -v file="$file" '
            BEGIN { code = "[E_UNDECLARED_TRANSITIVE_EFFECT]" }
            FNR == NR {
                if ($0 ~ /\/\/ strict-effects: warn E_UNDECLARED_TRANSITIVE_EFFECT/) required[FNR] = 1
                if (mode == "strict" && $0 ~ /\/\/ strict-effects: expect E_UNDECLARED_TRANSITIVE_EFFECT/) required[FNR] = 1
                next
            }
            {
                prefix = "  " (mode == "ordinary" ? "warning: " : "") file ":"
                if (index($0, prefix) != 1) next
                diagnostic = substr($0, length(prefix) + 1)
                split(diagnostic, loc, ":")
                sub(/^[0-9]+:[0-9]+:/, "", diagnostic)
                message = mode == "strict" ? " error: " code : " " code
                if (index(diagnostic, message) == 1) {
                    seen[loc[1]] = 1
                    if (!(loc[1] in required)) unexpected = 1
                } else if (mode == "strict" && diagnostic ~ /^ error: /) unexpected = 1
            }
            END {
                if (!length(required) || unexpected) exit 1
                for (line in required) if (!(line in seen)) exit 1
            }
        ' "$file" "$output"; then
            echo "PASS  $file ($mode, all effect diagnostics pinned)"
            pass_count=$((pass_count + 1))
            return
        fi
    fi
    echo "FAIL  $file ($mode, diagnostic or exit mismatch)"
    cat "$output"
    fail_count=$((fail_count + 1))
}

for fixture in neg_d448_alias_fixed_effects neg_d529_shared_row \
    neg_d530_nested_carrier_field neg_d530_protocol_explicit_row neg_d530_protocol_inferred_row; do
    check_row_pins "$FIXTURES_DIR/$fixture.nv" ordinary
    check_row_pins "$FIXTURES_DIR/$fixture.nv" strict
done

carrier_fixture=spec_tests/conformance/neg/p2687_carrier_row.nv
check_pass "$carrier_fixture" "$carrier_fixture (no flag)"
check_row_pins "$carrier_fixture" strict
carrier_positive=spec_tests/conformance/standalone/pos_p2687_carrier_row.nv
check_pass "$carrier_positive" "$carrier_positive (--strict-effects)" --strict-effects

if [ "${2:-}" = --focused ]; then
    for fixture in neg_2654_field_chain neg_2654_inline_literal_projection; do
        file="$FIXTURES_DIR/$fixture.nv"
        check_pass "$file" "$file (no flag)"
        check_fail_with_code "$file" E_UNDECLARED_TRANSITIVE_EFFECT
    done
    file="$FIXTURES_DIR/pos_erasure_slot_minimum.nv"
    check_pass "$file" "$file (no flag)"
    check_pass "$file" "$file (--strict-effects)" --strict-effects
    echo "===== strict_effects_smoke: $pass_count passed, $fail_count failed ====="
    [ "$fail_count" -eq 0 ]
    exit
fi

for f in "$FIXTURES_DIR"/pos_*.nv; do
    check_pass "$f" "$f (no flag)"
    check_pass "$f" "$f (--strict-effects)" --strict-effects
done

check_pass "$FIXTURES_DIR/neg_transitive_undeclared.nv" "neg_transitive_undeclared.nv (no flag)"
check_fail_with_code "$FIXTURES_DIR/neg_transitive_undeclared.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"

# pos_erasure_slot_minimum retains its historical name. D448 J/K uses
# the closed slot as an upper bound; both effects execute through that slot.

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
[ "$fail_count" -eq 0 ]
