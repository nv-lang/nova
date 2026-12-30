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

if [ "$#" -gt 0 ]; then
    NOVA_BIN="$1"
elif [ -f nova-cli/target/debug/nova.exe ]; then
    NOVA_BIN=nova-cli/target/debug/nova.exe
else
    NOVA_BIN=nova-cli/target/debug/nova
fi
if [ ! -f "$NOVA_BIN" ]; then
    echo "error: nova binary not found: $NOVA_BIN" >&2
    echo "Build it first: cd nova-cli && cargo build --bin nova" >&2
    exit 2
fi

FIXTURES_DIR="spec_tests/strict_effects"
fail_count=0
pass_count=0
finish_smoke() {
    local expected="$1"
    echo "===== strict_effects_smoke: $pass_count passed, $fail_count failed ====="
    if [ "$fail_count" -ne 0 ] || [ "$pass_count" -eq 0 ] || [ "$pass_count" -ne "$expected" ]; then
        echo "strict_effects_smoke: expected $expected passing checks and no failures" >&2
        return 1
    fi
    echo "strict_effects_smoke ok: $pass_count checks passed"
}
output=$(mktemp "${TMPDIR:-/tmp}/nova-strict-effects.XXXXXXXX")
trap 'rm -f -- "$output"' EXIT

# The predicates below consume plain diagnostic lines, including under
# CLICOLOR_FORCE. An explicit CLI setting takes precedence over the environment.
nova_check() {
    local file="$1"; shift
    "$NOVA_BIN" "$@" check --color never "$file" >"$output" 2>&1
}

record_check() {
    if [ "${NOVA_STRICT_SMOKE_REPORT:-}" = 1 ]; then
        printf 'CHECKED\t%s\t%s\n' "$1" "$2"
    fi
}

check_pass() {
    local file="$1"; shift
    local label="$1"; shift
    local mode=ordinary
    if [ "${1:-}" = --strict-effects ]; then mode=strict; fi
    if nova_check "$file" "$@"; then
        record_check "$mode" "$file"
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
    if nova_check "$file" --strict-effects; then
        echo "FAIL  $file --strict-effects (expected FAIL with $code, got PASS)"
        fail_count=$((fail_count + 1))
    elif grep -q "\[$code\]" "$output"; then
        record_check strict "$file"
        echo "PASS  $file --strict-effects (failed with $code, as expected)"
        pass_count=$((pass_count + 1))
    else
        echo "FAIL  $file --strict-effects (failed, but not with $code)"
        sed 's/^/      /' "$output"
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
    nova_check "$file" "${flags[@]}" || status=$?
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
                gsub(/\\/, "/")
                sub(/\r$/, "")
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
            record_check "$mode" "$file"
            echo "PASS  $file ($mode, all effect diagnostics pinned)"
            pass_count=$((pass_count + 1))
            return
        fi
    fi
    echo "FAIL  $file ($mode, diagnostic or exit mismatch)"
    cat "$output"
    fail_count=$((fail_count + 1))
}

# Require the complete set of primary diagnostics. Each pin is line:column
# with an optional =Effect to distinguish diagnostics at the same position.
check_exact() {
    local file="$1" mode="$2" severity="$3" pins="${4:-}" code="${5:-}"
    local status=0 expected_status=0
    local -a flags=()
    if [ "$mode" = strict ]; then flags+=(--strict-effects); fi
    if [ "$severity" = error ]; then expected_status=1; fi
    nova_check "$file" "${flags[@]}" || status=$?
    if [ "$status" -eq "$expected_status" ] && awk \
        -v file="$file" -v severity="$severity" -v pins="$pins" -v code="$code" '
        BEGIN {
            n = split(pins, positions, " ")
            for (i = 1; i <= n; i++) {
                split(positions[i], pin, "=")
                where = file ":" pin[1] ": "
                if (severity == "error") expected[i] = "  " where "error: [" code "]"
                if (severity == "warning") expected[i] = "  warning: " where "[" code "]"
                effect[i] = pin[2]
            }
        }
        {
            gsub(/\\/, "/")
            sub(/\r$/, "")
            if ($0 !~ /^  warning: .*:[0-9]+:[0-9]+: / &&
                $0 !~ /^  .*:[0-9]+:[0-9]+: error: /) next
            count++
            for (i = 1; i <= n; i++) {
                if (seen[i] || index($0, expected[i]) != 1) continue
                if (effect[i] != "" && !index($0, "requires effect `" effect[i] "`")) continue
                seen[i] = 1
                matched++
                break
            }
        }
        END { exit (count != n || matched != n) }
    ' "$output"; then
        record_check "$mode" "$file"
        echo "PASS  $file ($mode, $severity${pins:+ at $pins})"
        pass_count=$((pass_count + 1))
    else
        echo "FAIL  $file ($mode, expected exit $expected_status and $severity $code at $pins)"
        cat "$output"
        fail_count=$((fail_count + 1))
    fi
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
    finish_smoke 19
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
effect_code=E_UNDECLARED_TRANSITIVE_EFFECT
warning_2670="$FIXTURES_DIR/warn_2670_test_unhandled_effect.nv"
check_exact "$warning_2670" ordinary warning 18:12=Db "$effect_code"
check_exact "$warning_2670" strict error 18:12=Db "$effect_code"
clock_fixture="$FIXTURES_DIR/neg_d414_real_time_unhandled.nv"
check_exact "$clock_fixture" ordinary warning 15:12=Time "$effect_code"
check_exact "$clock_fixture" strict error 15:12=Time "$effect_code"

# Compile-only boundary probes. The ordinary check must succeed cleanly.
membership="$FIXTURES_DIR/neg_d519_membership.nv"
implicit_alias="$FIXTURES_DIR/neg_d448_implicit_alias_effect.nv"
check_exact "$membership" ordinary none
check_exact "$membership" strict error 14:5=Io "$effect_code"
check_exact "$implicit_alias" ordinary none
check_exact "$implicit_alias" strict error 10:5=Audit "$effect_code"

# No. 2689: dispatch through an optional handler preserves its effect row.
check_pass "$FIXTURES_DIR/neg_2689_option_effect_handler.nv" "neg_2689_option_effect_handler.nv (no flag)"
check_fail_with_code "$FIXTURES_DIR/neg_2689_option_effect_handler.nv" "E_UNDECLARED_TRANSITIVE_EFFECT"

# No. 2692: aliases preserve instantiated rows, while newtypes remain nominal.
alias_dir="$FIXTURES_DIR/alias_carrier_2692"
check_pass "$alias_dir/leaf/carriers.nv" "alias carrier dependency (no flag)"
check_pass "$alias_dir/leaf/carriers.nv" "alias carrier dependency (--strict-effects)" --strict-effects
check_pass "$alias_dir/positive/control.nv" "alias carrier with both effects handled (no flag)"
check_pass "$alias_dir/positive/control.nv" "alias carrier with both effects handled (--strict-effects)" --strict-effects
check_exact "$alias_dir/negative/strict.nv" ordinary none
check_exact "$alias_dir/negative/strict.nv" strict error "12:5=Db 18:5=Clock 23:29=Db 23:29=Clock" "$effect_code"
check_exact "$alias_dir/nominal/nominal.nv" ordinary error 12:16 E7301
check_exact "$alias_dir/nominal/nominal.nv" strict error 12:16 E7301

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
# Both modes per fixture, plus three external carrier checks (No. 2687).
fixture_count=$(find "$FIXTURES_DIR" -type f -name '*.nv' -print | wc -l)
finish_smoke "$((2 * fixture_count + 3))"
