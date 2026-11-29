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
pub fn strict_effects_enabled() -> bool {
    match std::env::var("NOVA_STRICT_EFFECTS") {
        Ok(v) => v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on"),
        Err(_) => false,
    }
}
