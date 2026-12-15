// SPDX-License-Identifier: MIT OR Apache-2.0
//! Plan 197 — `--strict-effects` (EXPERIMENTAL, opt-in). Rust-level
//! correctness gate for the diagnostic behind the flag:
//! `E_UNDECLARED_TRANSITIVE_EFFECT`. See
//! `spec/decisions/04-effects.md` D62 for the underlying (unconditional)
//! language semantics and D448 (2026-11-29 amendment) for the withdrawn
//! effect-erasure refusal; `nova-cli/src/main.rs` for the `--strict-effects`
//! flag → `NOVA_STRICT_EFFECTS` env var plumbing;
//! `compiler-codegen/src/strict_effects.rs` for the implementation.
//!
//! The D89 `EXPECT_*` marker system (`test_runner.rs::parse_expect`) has no
//! per-file CLI-flag support, so the human-readable pos/neg `.nv` fixtures
//! under `spec_tests/strict_effects/` cannot be driven through `nova test`
//! directly — this file is the PRIMARY correctness gate instead, calling
//! `nova_codegen::types::check_module` directly on the SAME snippets (mirror
//! of the fixtures, kept inline so this file has zero I/O dependency).
//! `scripts/guards/strict_effects_smoke.sh` is a secondary CLI-level smoke test
//! against a built `nova` binary, driving the actual fixture files.
//!
//! `NOVA_STRICT_EFFECTS` is process-global state (env var), read by
//! `strict_effects::strict_effects_enabled()`. Every test here that touches
//! it goes through `check_with_flag`, which holds `ENV_LOCK` for the
//! duration — required because `cargo test` runs `#[test]` fns in this file
//! concurrently on a thread pool by default, and an unguarded env var would
//! race across threads. (This file is its own test BINARY per cargo
//! convention — `tests/*.rs` files compile to separate processes — so this
//! lock only needs to cover races WITHIN this file, not against `--lib`
//! unit tests or other integration-test files.)

use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn parse(src: &str) -> nova_codegen::ast::Module {
    nova_codegen::parser::parse(src).expect("fixture must parse")
}

/// Run `check_module` with `NOVA_STRICT_EFFECTS` set per `on`, holding
/// `ENV_LOCK` for the duration (see module doc) and restoring the env var
/// (removed — matches the CLI's "flag absent" default) afterward.
fn check_with_flag(src: &str, on: bool) -> Result<(), Vec<nova_codegen::Diagnostic>> {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if on {
        std::env::set_var("NOVA_STRICT_EFFECTS", "1");
    } else {
        std::env::remove_var("NOVA_STRICT_EFFECTS");
    }
    let module = parse(src);
    let result = nova_codegen::types::check_module(&module).map(|_| ());
    std::env::remove_var("NOVA_STRICT_EFFECTS");
    result
}

fn has_code(errs: &[nova_codegen::Diagnostic], code: &str) -> bool {
    errs.iter().any(|d| d.message.contains(code))
}

// ─── E_UNDECLARED_TRANSITIVE_EFFECT (mirrors spec_tests/strict_effects/*transitive*) ───

const TRANSITIVE_UNDECLARED_SRC: &str = r#"
module t

type Counter effect {
    next() -> int
}

fn tick() Counter -> int =>
    Counter.next()

fn caller_bad() -> int =>
    tick()
"#;

#[test]
fn transitive_undeclared_silent_without_flag() {
    // Byte-identical-behavior guarantee: this is the pre-existing, unsound
    // gap (Plan 197 brief, repro (b)) — must stay silent without the flag.
    let r = check_with_flag(TRANSITIVE_UNDECLARED_SRC, false);
    assert!(r.is_ok(), "must compile clean without --strict-effects: {:?}", r.err());
}

#[test]
fn transitive_undeclared_errors_with_flag() {
    let errs = check_with_flag(TRANSITIVE_UNDECLARED_SRC, true)
        .expect_err("must fail under --strict-effects");
    assert!(
        has_code(&errs, "E_UNDECLARED_TRANSITIVE_EFFECT"),
        "expected E_UNDECLARED_TRANSITIVE_EFFECT, got: {:?}",
        errs
    );
}

const TRANSITIVE_DECLARED_SRC: &str = r#"
module t

type Counter effect {
    next() -> int
}

fn tick() Counter -> int =>
    Counter.next()

fn caller_ok() Counter -> int =>
    tick()
"#;

#[test]
fn transitive_declared_directly_never_flagged() {
    // Positive control — must be clean in BOTH modes (no flag-dependent
    // behavior change for a fn that already declares the effect directly).
    assert!(check_with_flag(TRANSITIVE_DECLARED_SRC, false).is_ok());
    assert!(check_with_flag(TRANSITIVE_DECLARED_SRC, true).is_ok());
}

const TRANSITIVE_HANDLED_SRC: &str = r#"
module t

type Counter effect {
    next() -> int
}

fn tick() Counter -> int =>
    Counter.next()

fn caller_handled() -> int {
    with Counter = effect Counter {
        next() -> int => 42
    } {
        tick()
    }
}
"#;

#[test]
fn transitive_lexically_handled_never_flagged() {
    // D62 "Альтернатива через with" — a lexically-enclosing `with Counter =
    // …` handler discharges the obligation locally; `caller_handled` needs
    // no `Counter` in its own signature. Positive control, both modes.
    assert!(check_with_flag(TRANSITIVE_HANDLED_SRC, false).is_ok());
    assert!(check_with_flag(TRANSITIVE_HANDLED_SRC, true).is_ok());
}

// D22-rev / D62, registry 2149. Only a handler inside the body or the
// closure's own row can discharge a transitive call.
#[test]
fn typed_closure_checks_its_own_row() {
    for body in [
        "ro f = fn() -> int => tick()",
        "ro f = fn() { tick() }",
        "ro f = fn() Io -> int => tick()",
        "ro f = apply(1) fn(x int) -> int { tick() }",
        "ro f = fn(cb fn() Counter -> int) -> int => cb()",
    ] {
        let src = format!(r#"
module t
type Counter effect {{ next() -> int }}
fn tick() Counter -> int => Counter.next()
fn apply(x int, f fn(int) -> int) -> int => f(x)
fn caller() Counter -> int {{
    {body}
    tick()
}}
"#);
        check_with_flag(&src, false).unwrap();
        let errs = check_with_flag(&src, true).expect_err(body);
        assert_eq!(errs.len(), 1, "{body}: {errs:?}");
        assert!(has_code(&errs, "E_UNDECLARED_TRANSITIVE_EFFECT"), "{body}: {errs:?}");
    }
}

#[test]
fn typed_closure_handler_scope() {
    let outer = TRANSITIVE_HANDLED_SRC.replace(
        "        tick()",
        "        ro f = fn() -> int => tick()\n        tick()",
    );
    check_with_flag(&outer, false).unwrap();
    let errs = check_with_flag(&outer, true).unwrap_err();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(has_code(&errs, "E_UNDECLARED_TRANSITIVE_EFFECT"));

    let inner = TRANSITIVE_HANDLED_SRC.replace(
        "fn caller_handled() -> int {",
        "fn caller_handled() -> fn() -> int => fn() -> int {",
    );
    check_with_flag(&inner, true).unwrap();
}

// ─── Fn-value substitution under D448 (mirrors spec_tests/strict_effects/*erasure*) ───
//
// D448 amendment of 2026-11-29 (registry 221.1 No.1917, No.488): the effect
// row of a fn-type slot is a MINIMUM. A fn VALUE carrying MORE effects than
// the slot demands is substitutable; the former refusal
// `E_EFFECT_ERASED_IN_FN_TYPE` is withdrawn. The first two tests below pin
// that the binding is clean in BOTH modes; the obligations of the value are
// checked where it is called (E_UNDECLARED_TRANSITIVE_EFFECT, No.1916). The
// third pins the other direction of the inclusion, which is NOT withdrawn.

const ERASURE_SRC: &str = r#"
module t

type Counter effect {
    next() -> int
}

fn tick() Counter -> int =>
    Counter.next()

fn slot_minimum() -> int {
    ro f fn() -> int = tick
    f()
}
"#;

#[test]
fn extra_effects_into_empty_slot_never_flagged() {
    // The empty slot row demands nothing: `tick` (Counter) is substitutable
    // into `fn() -> int` (Plan 197 brief, repro (a): `ro f fn() -> int = tick`).
    // Before the D448 amendment the flag refused this binding; now clean in
    // both modes.
    let r = check_with_flag(ERASURE_SRC, false);
    assert!(r.is_ok(), "must compile clean without --strict-effects: {:?}", r.err());
    let r = check_with_flag(ERASURE_SRC, true);
    assert!(
        r.is_ok(),
        "must compile clean under --strict-effects (D448: the slot row is a minimum), got: {:?}",
        r.err()
    );
}

const ERASURE_SRC_EXPLICIT: &str = r#"
module t

type Counter effect {
    next() -> int
}

fn tick() Counter -> int =>
    Counter.next()

fn slot_minimum_handled() -> int {
    with Counter = effect Counter {
        next() -> int => 42
    } {
        ro f fn() -> int = tick
        f()
    }
}
"#;

#[test]
fn extra_effects_into_empty_slot_never_flagged_handled() {
    // Same binding inside a lexically-enclosing handler: clean in both modes.
    assert!(check_with_flag(ERASURE_SRC_EXPLICIT, false).is_ok());
    assert!(check_with_flag(ERASURE_SRC_EXPLICIT, true).is_ok());
}

const LOWER_BOUND_SRC: &str = r#"
module t

type Counter effect {
    next() -> int
}

fn pure_stub() -> int => 7

fn caller() -> int {
    ro f fn() Counter -> int = pure_stub
    f()
}
"#;

#[test]
fn lower_bound_still_refused_in_both_modes() {
    // The other direction of D448 inclusion is NOT withdrawn: the slot's row
    // is a lower bound the value must carry. A pure value in a `Counter` slot
    // is refused unconditionally by the ordinary checker
    // (`E_FN_EFFECT_ROW_MISSING`, fixtures conformance/neg/fn_effect_row_*).
    for on in [false, true] {
        let errs = check_with_flag(LOWER_BOUND_SRC, on).expect_err("lower bound must hold");
        assert!(
            has_code(&errs, "E_FN_EFFECT_ROW_MISSING"),
            "expected E_FN_EFFECT_ROW_MISSING (flag={on}), got: {:?}",
            errs
        );
        assert!(
            !has_code(&errs, "E_EFFECT_ERASED_IN_FN_TYPE"),
            "the withdrawn code must not be printed (flag={on}), got: {:?}",
            errs
        );
    }
}

const ERASURE_WIDENING_SRC: &str = r#"
module t

type Counter effect {
    next() -> int
}

fn tick() Counter -> int =>
    Counter.next()

fn good_widening() Counter -> int {
    ro f fn() Counter -> int = tick
    f()
}
"#;

#[test]
fn erasure_widening_never_flagged() {
    // Positive control — dest fn-type's effect-row COVERS the source's
    // effects (Counter ⊇ Counter): ordinary assignment, not erasure. Both
    // modes clean.
    assert!(check_with_flag(ERASURE_WIDENING_SRC, false).is_ok());
    assert!(check_with_flag(ERASURE_WIDENING_SRC, true).is_ok());
}

const ERASURE_PURE_SRC: &str = r#"
module t

fn pure_stub() -> int => 7

fn ok_no_erasure() -> int {
    ro g fn() -> int = pure_stub
    g()
}
"#;

#[test]
fn erasure_pure_into_pure_never_flagged() {
    // Positive control — empty ⊆ empty, nothing to erase. Both modes clean.
    assert!(check_with_flag(ERASURE_PURE_SRC, false).is_ok());
    assert!(check_with_flag(ERASURE_PURE_SRC, true).is_ok());
}

// ─── Fail is out of scope for E_UNDECLARED_TRANSITIVE_EFFECT (D62 §Правило 2) ───

const FAIL_TRANSITIVE_SRC: &str = r#"
module t

fn parses(s str) Fail -> int {
    throw RuntimeError.Generic("bad")
}

fn caller_no_fail() -> int =>
    parses("x")
"#;

#[test]
fn fail_transitivity_not_gated_by_strict_effects() {
    // D62 §Правило 2: `Fail` transitivity is strict and UNCONDITIONAL —
    // pre-existing, separate concern, deliberately excluded from
    // `E_UNDECLARED_TRANSITIVE_EFFECT` (see `check_transitive_effect_strict`
    // doc in types/mod.rs). This asserts our new check does not pile a
    // SECOND, redundant diagnostic on top of whatever the existing Fail
    // machinery does (parse may itself reject/accept this snippet
    // independently — we only assert our own code stays silent on `Fail`).
    if let Err(errs) = check_with_flag(FAIL_TRANSITIVE_SRC, true) {
        assert!(
            !has_code(&errs, "E_UNDECLARED_TRANSITIVE_EFFECT"),
            "E_UNDECLARED_TRANSITIVE_EFFECT must never fire for `Fail` (D62 §Правило 2 \
             is unconditional, out of this flag's scope): {:?}",
            errs
        );
    }
}
