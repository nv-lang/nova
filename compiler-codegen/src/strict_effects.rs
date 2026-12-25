//! Plan 197 — `--strict-effects` (experimental, opt-in, owner-approved).
//!
//! Off by default: `nova check`/`build`/`test` behavior is BYTE-IDENTICAL to
//! before this module existed unless the flag is passed (verified by the
//! conformance gate this change ran — see the Plan-197 report). No language
//! semantics change — this is tooling-only strictness, same spirit as
//! `Nova.toml`'s (currently unimplemented) `transit_effects = "error"` lint
//! knob described in spec/decisions/04-effects.md D62 §Правило 1.
//!
//! One additive diagnostic, gated behind [`strict_effects_enabled`]:
//!
//! **`E_UNDECLARED_TRANSITIVE_EFFECT`** (implemented in
//! `types/mod.rs::CapabilityCtx::check_transitive_effect_strict`, called
//! from the existing `check_callee_effects` — reuses the already-built
//! `with_handler_stack` / `declared_effects` capability-walk state instead
//! of re-deriving handler-scope tracking here). Calling a function/method
//! whose signature carries effect `E` from a function that neither
//! declares `E` in its own signature nor has an enclosing
//! `with E = … { }` handler in lexical scope. D62 §Правило 1 already
//! specifies this as a warning by default; `--strict-effects` is the
//! CLI-flag stand-in for `transit_effects = "error"` (no `Nova.toml`
//! lint-config reader exists yet). `Fail` is EXCLUDED — D62 §Правило 2
//! makes `Fail` transitivity strict and UNCONDITIONAL already (a
//! separate, pre-existing concern, out of this flag's scope).
//!
//! Registry 221.1 №1917: a call THROUGH A VALUE used to be a third blind
//! spot of that diagnostic -- `check_callee_effects` only ever ran for a named
//! fn or a `Type.method` receiver, so a fn-typed local/param (`f()`), a
//! bound closure, a method on a value receiver (`l.emit()`), a protocol or
//! generic-bound parameter's method never reached it. `CapabilityCtx` now
//! resolves the callee's effect row from the value's static type (fn type
//! row, declared method, protocol method) -- see `value_callee_effect_rows`
//! in `types/mod.rs`. What stays out of reach, by design (D448: a fn type's
//! row is a LOWER bound): a value whose type declares nothing
//! (`fn() -> int` holding `tick`).
//!
//! The flag's second diagnostic, `E_EFFECT_ERASED_IN_FN_TYPE` (a fn VALUE
//! carrying more effects than the target fn-type slot's row, refused at the
//! binding), is WITHDRAWN by the D448 amendment of 2026-11-29 (registry
//! №1917, №488): the slot's row is a minimum, a value with extra effects is
//! substitutable, and the obligations are checked where the value is called.
//! Its module part lived here (`check_effect_erasure`) and is deleted.

/// Env-var escape hatch — same idiom as `NOVA_FIELD_CACHE*` (`field_cache.rs`
/// `from_env_or_default`) and the CLI's `--no-field-cache` family
/// (`nova-cli/src/main.rs`). `nova-cli` sets `NOVA_STRICT_EFFECTS=1` before
/// dispatch when `--strict-effects` is passed; read here at check-time so
/// that NEITHER the ~99 `check_module*` call-sites across the workspace need a
/// new parameter threaded through (§0 "no drive-by refactors" — this flag is
/// experimental and may be retracted).
// ── Plan 279 Э2 (D493 §1): effect → class, the ONE table ──────────────────────
//
// Three classes, one criterion — is there a handler (`docs/plans/279`, section
// «Модель индустрии»; D493 §1 "Классы и транзитивность"):
//
// | class | members | transitive undeclared |
// |---|---|---|
// | [`EffectClass::Capability`] | `Io`, `Db`, `Net`, `Fs`, `Log`, `Time`, every user `effect` | D62 Правило 1: warning (`--strict-effects` promotes it) |
// | [`EffectClass::Control`] | `Fail[E]` | D62 Правило 2: strict, unconditional — NOT this module's check |
// | [`EffectClass::Marker`] | [`MARKER_EFFECTS`] | compile error, not suppressed by `#allow_transit` / `transit_effects` |
//
// `CAPABILITY_EXAMPLES` is documentation, not a membership list: an effect
// declared with the `effect` keyword is a capability by the criterion, so
// the classifier reads only the marker set and `Fail`. `MARKER_EFFECTS` is
// the closed list of independent restrictions (D493 §4, E5).

/// Effect classes of D493 §1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectClass {
    /// Has a handler: extends the row implicitly.
    Capability,
    /// `Fail[E]` — strict by control, D62 Правило 2, unchanged.
    Control,
    /// No handler: only an explicit declaration carries it.
    Marker,
}

/// Marker effects without a handler (D493 §1, §4). The only members of
/// [`EffectClass::Marker`].
pub const MARKER_EFFECTS: &[&'static str] = &["Exclusive", "SameThread", "MainThread"];

/// Capabilities named in D493 §1 — examples; the class is defined by the
/// criterion (has a handler), not by this list.
pub const CAPABILITY_EXAMPLES: &[&str] = &["Io", "Db", "Net", "Fs", "Log", "Time"];

/// Classifies one effect by its NAME (the last path segment, the same key
/// `check_transitive_effect_strict` and `state.declared_effects` use).
pub fn classify(name: &str) -> EffectClass {
    if MARKER_EFFECTS.contains(&name) {
        EffectClass::Marker
    } else if name == "Fail" {
        EffectClass::Control
    } else {
        EffectClass::Capability
    }
}

/// D493: both marker checks run regardless of ordinary effect strictness.
/// A caller need not repeat the marker in its declared effect row.
/// Plan 279 Э3.г, Д3–Д5: the advice of an `E_FIBER_UNSAFE_*` refusal as a
/// structured suggestion. NOT machine-applicable on purpose (plan 279
/// «Диагностика и fixit»: the cure edits a foreign signature, and the
/// choice between `forbid Exclusive` and a row variable is the author's) —
/// the edit is empty, `HasPlaceholders` carries "a note, not an action".
pub fn fiber_unsafe_suggestion(
    message: String,
    at: crate::diag::Span,
) -> crate::diag::Suggestion {
    crate::diag::Suggestion {
        message,
        span: crate::diag::Span::new(at.start, at.start),
        replacement: String::new(),
        applicability: crate::diag::Applicability::HasPlaceholders,
    }
}

#[cfg(test)]
mod classify_tests {
    use super::*;

    // One sequential test on purpose: a wrong table must fail on its first
    // line (plan 279 Э2 redness proof — moving `Io` into the marker class
    // reddens this at the `Io` assert).
    #[test]
    fn classifier_table() {
        assert_eq!(classify("Io"), EffectClass::Capability);
        for name in CAPABILITY_EXAMPLES {
            assert_eq!(classify(name), EffectClass::Capability, "{name}");
        }
        // A user `effect` is a capability by the criterion (has a handler).
        assert_eq!(classify("Job"), EffectClass::Capability);
        assert_eq!(classify("Counter"), EffectClass::Capability);
        assert_eq!(classify("Fail"), EffectClass::Control);
        assert_eq!(classify("Exclusive"), EffectClass::Marker);
        assert_eq!(classify("SameThread"), EffectClass::Marker);
        // The table is closed: no name is in two classes.
        for name in MARKER_EFFECTS {
            assert_eq!(classify(name), EffectClass::Marker, "{name}");
            assert!(!CAPABILITY_EXAMPLES.contains(&name), "{name}");
            assert_ne!(*name, "Fail", "{name}");
        }
    }
}

pub fn strict_effects_enabled() -> bool {
    match std::env::var("NOVA_STRICT_EFFECTS") {
        Ok(v) => v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on"),
        Err(_) => false,
    }
}

/// №2670 (D414 §2, note of 2026-12-25): a test body is an effect root for
/// `detach` only. A call to a function whose signature carries an effect, with
/// no handler around it, is noticed there as well: a refusal under
/// `--strict-effects`, a warning otherwise. The refusal goes through the
/// checker's `errors`; the warnings are recorded per module during the type
/// walk and read by `lints::lint_module` right after it. The module name keeps
/// a record from being read for another module.
thread_local! {
    static TEST_ROOT_WARNINGS: std::cell::RefCell<Option<(Vec<String>, Vec<crate::diag::Diagnostic>)>> =
        std::cell::RefCell::new(None);
}

/// Starts the record for `module_name`; a record of a previous module is dropped.
pub(crate) fn begin_test_root_warnings(module_name: &[String]) {
    TEST_ROOT_WARNINGS.with(|w| {
        *w.borrow_mut() = Some((module_name.to_vec(), Vec::new()));
    });
}

pub(crate) fn record_test_root_warning(diag: crate::diag::Diagnostic) {
    TEST_ROOT_WARNINGS.with(|w| {
        if let Some((_, diags)) = w.borrow_mut().as_mut() {
            diags.push(diag);
        }
    });
}

/// Takes the warnings recorded for `module_name`. A record of another module
/// stays where it is for that module's own lint pass.
pub(crate) fn take_test_root_warnings(module_name: &[String]) -> Vec<crate::diag::Diagnostic> {
    let taken = TEST_ROOT_WARNINGS.with(|w| w.borrow_mut().take());
    match taken {
        Some((name, diags)) if name == module_name => diags,
        other => {
            TEST_ROOT_WARNINGS.with(|w| {
                let mut slot = w.borrow_mut();
                if slot.is_none() {
                    *slot = other;
                }
            });
            Vec::new()
        }
    }
}

#[cfg(test)]
mod fiber_unsafe_suggestion_tests {
    use super::fiber_unsafe_suggestion;

    #[test]
    fn fiber_unsafe_advice_is_a_note_not_an_action() {
        let s = fiber_unsafe_suggestion(
            "add `forbid Exclusive` to the row of that slot".to_string(),
            crate::diag::Span::new(7, 9),
        );
        assert_eq!((s.span.start, s.span.end), (7, 7));
        assert_eq!(s.replacement, "");
        assert_eq!(s.applicability, crate::diag::Applicability::HasPlaceholders);
    }
}
