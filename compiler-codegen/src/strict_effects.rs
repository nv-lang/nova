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
// the closed list; `SameThread` (D493 §4) is deferred to Э5 and is NOT here.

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
pub const MARKER_EFFECTS: &[&'static str] = &["Exclusive"];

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

/// Э3 switch (plan 279 «Проверка после Э1–Э3 на Oracle»: a refusal must be
/// attributable to Э3). `NOVA_EXCLUSIVE=1` turns on the marker rule —
/// `E_UNDECLARED_MARKER_EFFECT` in `CapabilityCtx::check_transitive_effect_strict`,
/// independent of `--strict-effects`. Unset: Oracle is byte-identical to
/// before this table existed (the marker class falls back to the capability
/// path, where it is gated by `--strict-effects` exactly as before).
pub fn markers_strict_enabled() -> bool {
    match std::env::var("NOVA_EXCLUSIVE") {
        Ok(v) => v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on"),
        Err(_) => false,
    }
}

/// Plan 279 Э3.г, Д2: the bytes of a named fn's signature that the marker
/// fixit needs — an owned copy, so the checker's state carries no lifetime.
#[derive(Clone, Copy, Debug)]
pub struct MarkerRowSite {
    fn_start: usize,
    /// End of the last parameter's span (`None` — no parameters).
    params_end: Option<usize>,
    /// End of the last generic parameter's span (`None` — no generics).
    generics_end: Option<usize>,
    /// End of the last effect's span (`None` — an empty row).
    last_effect_end: Option<usize>,
}

impl MarkerRowSite {
    pub fn of(f: &crate::ast::FnDecl) -> Self {
        Self {
            fn_start: f.span.start,
            params_end: f.params.last().map(|p| p.span.end),
            generics_end: f.generics.last().map(|g| g.span.end),
            last_effect_end: f.effects.last().map(|e| e.span().end),
        }
    }
}

/// Plan 279 Э3.г, Д2: where ` Exclusive` goes in the effect row of a fn —
/// the fixit of `E_UNDECLARED_MARKER_EFFECT` (a marker is declared, not
/// inferred: D493 §4). Returns the byte offset of a zero-width INSERTION
/// point in `source` (the text of the fn's own file); the text is always
/// `" Exclusive"`.
///
/// A non-empty row grows at its last effect (`fn f() Io -> ()` →
/// `fn f() Io Exclusive -> ()`). An empty row is born after the parameter
/// list: the first token after `)` — the arrow, or the body when there is
/// no return type (`fn f() Exclusive -> ()`, `fn f() Exclusive { … }`).
/// `None` when the text does not have the expected shape (never a guess):
/// then the diagnostic carries its text hint only.
pub fn marker_row_insertion(source: &str, site: &MarkerRowSite) -> Option<usize> {
    if let Some(at) = site.last_effect_end {
        return (at <= source.len()).then_some(at);
    }
    let after_name = site.params_end.or(site.generics_end).unwrap_or(site.fn_start + 2);
    if after_name > source.len() {
        return None;
    }
    // No parameter list to lean on: the closing paren is the first `)`
    // after the fn's name.
    let close = if site.params_end.is_none() && site.generics_end.is_none() {
        source[after_name..].find(')').map(|i| after_name + i)
    } else {
        Some(after_name)
    }?;
    // The NEAREST of the three closes the signature (a later fn's arrow must
    // not win), and nothing but whitespace may stand between it and `)`.
    let rest = &source[close..];
    let nearest = ["->", "{", "=>"].iter().filter_map(|t| rest.find(t)).min()?;
    if !rest[1..nearest].trim().is_empty() {
        return None;
    }
    // Right after `)`: the whitespace the author already wrote stays.
    Some(close + 1)
}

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
        // Deferred to Э5: not a marker until it is implemented.
        assert_eq!(classify("SameThread"), EffectClass::Capability);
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

#[cfg(test)]
mod marker_fixit_tests {
    use super::{fiber_unsafe_suggestion, marker_row_insertion, MarkerRowSite};
    use crate::ast::Item;

    /// The fn of a one-fn module, parsed by the real parser (spans are the
    /// parser's, not a hand-built likeness of them).
    fn first_fn(src: &str) -> MarkerRowSite {
        let tokens = crate::lexer::lex(src).expect("lex");
        let module = crate::parser::Parser::new(tokens).parse_module().expect("parse");
        let Item::Fn(fd) = &module.items[0] else { panic!("no fn") };
        MarkerRowSite::of(fd)
    }

    /// The source with `" Exclusive"` applied where the fixit points.
    fn applied(src: &str) -> Option<String> {
        let at = marker_row_insertion(src, &first_fn(src))?;
        Some(format!("{} Exclusive{}", &src[..at], &src[at..]))
    }

    fn check(before: &str, after: &str) {
        let src = format!("module t\n\n{before}\n");
        let want = format!("module t\n\n{after}\n");
        assert_eq!(applied(&src).as_deref(), Some(want.as_str()));
    }

    // One sequential test on purpose (the classifier's precedent): a wrong
    // insertion point fails at its first line.
    #[test]
    fn empty_row_is_born_after_the_parameter_list() {
        check("fn helper() -> () {}", "fn helper() Exclusive -> () {}");
        check("fn helper() { marked() }", "fn helper() Exclusive { marked() }");
        check("fn helper() => marked()", "fn helper() Exclusive => marked()");
    }

    #[test]
    fn empty_row_with_params_starts_after_the_last_param() {
        // A fn-typed param carries an arrow of its own: the search starts
        // after the parameter list, not at the first `->` of the text.
        check(
            "fn helper(cb fn() -> int, x int) -> () {}",
            "fn helper(cb fn() -> int, x int) Exclusive -> () {}",
        );
        check(
            "fn helper[T](x T) -> () {}",
            "fn helper[T](x T) Exclusive -> () {}",
        );
    }

    #[test]
    fn non_empty_row_grows_at_its_last_effect() {
        check(
            "fn helper(h fn() -> ()) Io Db -> () {}",
            "fn helper(h fn() -> ()) Io Db Exclusive -> () {}",
        );
        check("fn helper() => 1", "fn helper() Exclusive => 1");
    }

    /// The arrow of a LATER fn must not be taken for this fn's: the nearest
    /// token after the parameter list is the one (seen as a wrong fixit
    /// pointing into the next function's row).
    #[test]
    fn a_later_fn_arrow_is_not_this_fn_row() {
        check(
            "fn helper() {\n    marked()\n}\n\nfn user() Io -> () {\n    helper()\n}",
            "fn helper() Exclusive {\n    marked()\n}\n\nfn user() Io -> () {\n    helper()\n}",
        );
    }

    /// A site parsed from one text, applied to another: the bytes after the
    /// signature decide, never the parse (the LSP checks a buffer that may
    /// have moved on since the AST was built).
    fn site_of_empty_row() -> MarkerRowSite {
        first_fn("module t\n\nfn helper() -> () {}\n")
    }

    #[test]
    fn the_authors_whitespace_stays() {
        let applied_to = |text: &str| marker_row_insertion(text, &site_of_empty_row())
            .map(|at| format!("{} Exclusive{}", &text[..at], &text[at..]));
        assert_eq!(
            applied_to("module t\n\nfn helper()->() {}\n").as_deref(),
            Some("module t\n\nfn helper() Exclusive->() {}\n"),
        );
        assert_eq!(
            applied_to("module t\n\nfn helper()   => 1\n").as_deref(),
            Some("module t\n\nfn helper() Exclusive   => 1\n"),
        );
    }

    #[test]
    fn unexpected_shape_is_no_insertion() {
        // No body and no arrow.
        assert_eq!(marker_row_insertion("module t\n\nfn helper()\n", &site_of_empty_row()), None);
        // Something other than whitespace between `)` and the arrow.
        assert_eq!(
            marker_row_insertion("module t\n\nfn helper() nonsense -> () {}\n", &site_of_empty_row()),
            None,
        );
        // A non-empty row ends past the end of the text.
        let site = first_fn("module t\n\nfn helper() Io -> () {}\n");
        assert_eq!(marker_row_insertion("module t\n\nfn helper() I", &site), None);
    }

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
