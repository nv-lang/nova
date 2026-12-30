#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Oracle acceptance matrix for spec_tests/strict_effects.

Run with Python 3 and Bash (Git Bash on Windows). Use a Nova binary built
from this checkout. Every fixture gets a pair of diagnostic checks, and
the runnable fixtures keep their native runner expectations in both profiles.
"""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[2]
FIXTURES = Path("spec_tests/strict_effects")
SMOKE = "scripts/guards/strict_effects_smoke.sh"
ORDINARY, STRICT = "ordinary", "strict"
MODES = (ORDINARY, STRICT)

# Each file has one role. The smoke covers both modes for every role. Files
# absent from the runner lanes have compile-only contracts, or are import peers.
# Changing the inventory requires choosing how the new file will be verified.
POSITIVE = (
    "pos_d414_real_time.nv",
    "alias_carrier_2692/positive/control.nv",
    "pos_1917_declared.nv",
    "pos_2654_bare_slot_boundary.nv",
    "pos_2654_generic_impl_declared.nv",
    "pos_2654_instantiated_declared.nv",
    "pos_2654_instantiated_pure.nv",
    "pos_2654_known_row_declared.nv",
    "pos_2654_row_var_slot_boundary.nv",
    "pos_2657_inferred_timed_declared.nv",
    "pos_2670_test_handled_effect.nv",
    "pos_2670_test_pure_call.nv",
    "pos_closure_row_is_its_signature.nv",
    "pos_d521_effect_declared.nv",
    "pos_d521_effect_deep.nv",
    "pos_d521_effect_pure.nv",
    "pos_d521_effect_suppressed.nv",
    "pos_erasure_pure.nv",
    "pos_erasure_slot_minimum.nv",
    "pos_erasure_widening.nv",
    "pos_marker_seq_call.nv",
    "pos_overload_arity_shadow.nv",
    "pos_transitive_declared.nv",
    "pos_transitive_handled.nv",
)

STRICT_NEGATIVE = (
    "neg_d414_real_time_unhandled.nv",
    "neg_2654_closure_factory.nv",
    "neg_2654_factory_result.nv",
    "neg_2654_field_chain.nv",
    "neg_2654_field_row.nv",
    "neg_2654_gen_result_instantiated_row.nv",
    "neg_2654_generic_impl_pure.nv",
    "neg_2654_inline_literal_projection.nv",
    "neg_2654_newtype_param_instantiated_row.nv",
    "neg_2654_newtype_result.nv",
    "neg_2654_run_instantiated_row.nv",
    "neg_2657_explicit_db_call_pure.nv",
    "neg_2657_inferred_timed_then_call.nv",
    "neg_2670_test_unhandled_effect.nv",
    "neg_2689_option_effect_handler.nv",
    "neg_d519_membership.nv",
    "neg_d521_effect.nv",
    "neg_d521_effect_chain.nv",
    "neg_d521_effect_deep.nv",
    "neg_d521_effect_forms.nv",
)

WARNING = (
    "neg_d448_alias_fixed_effects.nv",
    "neg_d529_shared_row.nv",
    "neg_d530_nested_carrier_field.nv",
    "neg_d530_protocol_explicit_row.nv",
    "neg_d530_protocol_inferred_row.nv",
    "warn_2670_test_unhandled_effect.nv",
)

BOTH_NEGATIVE = (
    "alias_carrier_2692/nominal/nominal.nv",
)

CHECK_ONLY_POSITIVE = (
    "alias_carrier_2692/leaf/carriers.nv",
    "pos_d432_cleanup_effect_declared.nv",
    "pos_effect_row_curried.nv",
)

CHECK_ONLY_NEGATIVE = (
    "alias_carrier_2692/negative/strict.nv",
    "neg_1917_closure_call.nv",
    "neg_1917_fn_param_call.nv",
    "neg_1917_fn_value_call.nv",
    "neg_1917_method_value.nv",
    "neg_1917_protocol_generic.nv",
    "neg_2693_vector_loop_row.nv",
    "neg_d432_cleanup_effect_hidden.nv",
    "neg_d448_implicit_alias_effect.nv",
    "neg_effect_row_instantiation.nv",
    "neg_transitive_undeclared.nv",
)

INVENTORY = {
    "positive": POSITIVE,
    "strict negative": STRICT_NEGATIVE,
    "ordinary warning": WARNING,
    "ordinary and strict negative": BOTH_NEGATIVE,
    "check-only positive or import peer": CHECK_ONLY_POSITIVE,
    "check-only strict negative": CHECK_ONLY_NEGATIVE,
}
LANES = {
    ORDINARY: POSITIVE + WARNING + BOTH_NEGATIVE,
    STRICT: POSITIVE + STRICT_NEGATIVE + BOTH_NEGATIVE,
}

# These smoke controls live in conformance and are outside the inventory.
SMOKE_CONTROLS = (
    (ORDINARY, "spec_tests/conformance/neg/p2687_carrier_row.nv"),
    (STRICT, "spec_tests/conformance/neg/p2687_carrier_row.nv"),
    (STRICT, "spec_tests/conformance/standalone/pos_p2687_carrier_row.nv"),
)


def require_exact(label, expected, actual):
    """Compare multiplicity as well as names, so duplicates cannot hide omissions."""
    expected_counts = Counter(expected)
    actual_counts = Counter(actual)
    missing = list(sorted((expected_counts - actual_counts).elements()))
    unexpected = list(sorted((actual_counts - expected_counts).elements()))
    if missing or unexpected:
        raise ValueError(f"{label}: missing {missing}; unexpected {unexpected}")


def check_inventory():
    expected = [file for files in INVENTORY.values() for file in files]
    actual = [
        path.relative_to(ROOT / FIXTURES).as_posix()
        for path in (ROOT / FIXTURES).rglob("*")
        if path.is_file()
    ]
    require_exact("fixture inventory", expected, actual)
    for role, files in INVENTORY.items():
        for file in files:
            print(f"INVENTORY {role}: {(FIXTURES / file).as_posix()}")
    return expected


def run_smoke(binary, bash, files, env):
    print("=== full strict-effects smoke ===", flush=True)
    actual = []
    receipts = []
    with subprocess.Popen(
        [bash, SMOKE, binary.as_posix()], cwd=ROOT,
        env={**env, "NOVA_STRICT_SMOKE_REPORT": "1"},
        stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
    ) as process:
        for line in process.stdout:
            print(line, end="", flush=True)
            if line.startswith("strict_effects_smoke ok:"):
                receipts.append(line.rstrip())
            if line.startswith("CHECKED\t"):
                actual.append(tuple(line.rstrip("\r\n").split("\t")[1:]))
        status = process.wait()

    expected = [(mode, (FIXTURES / file).as_posix()) for file in files for mode in MODES]
    expected.extend(SMOKE_CONTROLS)
    require_exact("smoke checks", expected, actual)
    if status:
        raise ValueError(f"smoke exited {status}")
    require_exact("smoke receipt", [f"strict_effects_smoke ok: {len(expected)} checks passed"], receipts)


def run_lane(binary, profile, mode, toolchain, jobs, timeout, env):
    label = f"{profile}/{mode}"
    print(f"=== {label} ===", flush=True)
    paths = [FIXTURES / file for file in LANES[mode]]
    command = [
        str(binary), "test", "--color", "never", "--format", "json", "--full",
        "--mode", profile, "--toolchain", toolchain, "--jobs", str(jobs),
        "--timeout", str(timeout),
    ]
    if mode == STRICT:
        command.append("--strict-effects")
    command.extend(path.as_posix() for path in paths)

    finished = []
    summaries = []
    with subprocess.Popen(
        command, cwd=ROOT, env=env, stdout=subprocess.PIPE,
        text=True, encoding="utf-8", errors="replace",
    ) as process:
        for line in process.stdout:
            print(line, end="", flush=True)
            if not line.startswith("{"):
                continue
            event = json.loads(line)
            if event["event"] == "finished":
                finished.append(event)
            elif event["event"] == "summary":
                summaries.append(event)
        status = process.wait()

    expected = [path.with_suffix("").as_posix() for path in paths]
    require_exact(f"{label} finished names", expected, [event["test"] for event in finished])
    failures = [(event["test"], event["status"]) for event in finished if event["status"] != "pass"]
    if status or failures:
        raise ValueError(f"{label}: exit {status}, non-passing results {failures}")
    negatives = BOTH_NEGATIVE + (STRICT_NEGATIVE if mode == STRICT else ())
    require_exact(
        f"{label} negative outcomes",
        [(FIXTURES / file).with_suffix("").as_posix() for file in negatives],
        [event["test"] for event in finished if event["detail"] == "(negative)"],
    )
    warnings = WARNING if mode == ORDINARY else ()
    require_exact(
        f"{label} warning outcomes",
        [(FIXTURES / file).with_suffix("").as_posix() for file in warnings],
        [event["test"] for event in finished if event["detail"].startswith("(warning: ")],
    )
    if len(summaries) != 1 or any(
        summaries[0][field] != count
        for field, count in (("pass", len(expected)), ("fail", 0), ("skip", 0))
    ):
        raise ValueError(f"{label}: unexpected summary {summaries}")
    print(f"VERIFIED {label}: {len(expected)} exact passing names", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("nova", type=Path, help="path to the candidate nova or nova.exe")
    parser.add_argument("--bash", default="bash", help="Bash executable, e.g. Git Bash on Windows")
    parser.add_argument("--toolchain", choices=("clang", "gcc", "msvc"), default="clang")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--timeout", type=int, default=150, help="seconds per native test")
    args = parser.parse_args()
    binary = args.nova.resolve()
    if not binary.is_file():
        parser.error(f"Nova binary does not exist: {binary}")
    if args.jobs < 1 or args.timeout < 1:
        parser.error("--jobs and --timeout must be positive")

    env = os.environ.copy()
    env.pop("NOVA_STRICT_EFFECTS", None)
    try:
        files = check_inventory()
        run_smoke(binary, args.bash, files, env)
        for profile in ("dev", "release"):
            for mode in MODES:
                run_lane(binary, profile, mode, args.toolchain, args.jobs, args.timeout, env)
    except (OSError, ValueError, KeyError) as error:
        print(f"strict-effects matrix: {error}", file=sys.stderr)
        return 1
    print(f"strict-effects matrix: {len(files)} fixtures, all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
