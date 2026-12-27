// Plan 238 Ф.1 (D446 "Ф.8-НОВАЯ", решение владельца 2026-08-05): total
// per-function/method safety TAG over the RESOLVED call graph. Phase 1
// scope ONLY — measurement/dump, NO enforcement (that is Ф.2), NO
// diagnostics, nothing wired into `emit_c` (§0/196 — checker-channel-only,
// codegen untouched). See `docs/plans/238-fiber-memory-model.md`, section
// "Ф.8-НОВАЯ — ДЕЙСТВУЮЩАЯ РЕДАКЦИЯ" for the four positions (П.1-П.4) this
// module implements, and `docs/plans/wip/PROGRESS-p238-f1.md` for the
// measured numbers and every documented design/scope decision below.
//
// Entry point: [`run`], called once per `check_module_impl` (types/mod.rs),
// right after `resolved_callees` is finalized. Purely additive: builds an
// in-memory map and, iff `NOVA_DEBUG_FIBER_SAFETY=1`, prints counters to
// STDERR. Nothing here is read by any existing diagnostic path or by
// codegen — behaviorally neutral by construction (the phase-1 "Нейтральность"
// requirement).
//
// ── П.4: graph, not names ──────────────────────────────────────────────
// The graph is built over `resolved_callees` (`ExprId` → callee `FnDecl`
// declaration `Span`) — the SAME channel §0/196 already threads through the
// checker for method mangling. This is deliberately NOT
// `own_fiber_call_names_of_fn` (the legacy name-based adjacency
// builder, `types/mod.rs`): that walker matches bare `ExprKind::Ident` call
// targets ONLY and never reads `resolved_callees`, so a method call
// (`table.bump()`) is invisible to it (D446 П.4, measured in
// `PROGRESS-p238-review.md` §E — "методы вне периметра"). `resolved_callees`
// already resolves methods; building the adjacency over it closes that gap
// without touching the thread-affine machinery at all.
//
// ── П.1/П.2: total tag, default flipped ────────────────────────────────
// Every `Item::Fn` (free fn AND method — both receiver kinds; Nova has no
// separate impl-block AST, methods are flat `Item::Fn` with `receiver:
// Some(_)`) gets exactly one [`FnSafety`]. Undecided is a first-class,
// terminal outcome — not a fallback that silently becomes Safe.
//
// ── П.3: basis, and the documented phase-1 approximations ─────────────
// (a) "does not touch reachable mutable state" — a syntactic touch is a
//     direct write to `@field`/a `mut`-parameter place, OR a call whose
//     RESOLVED receiver method is declared `mut @method` (`Receiver::
//     mutable`) on such a place. Purely LOCAL `mut` accumulators (never
//     reaching `@`/a `mut` param) are NOT touches — they cannot be observed
//     from outside this one call, matching the census's own field_write-
//     vs-local_only split (`PROGRESS-p238-review.md` §A) and this phase's
//     job (a per-function property, not the full Ф.7 10-transition
//     escape-grammar, which is Ф.2's enforcement concern).
// (b) "touches under a live lock" — a lightweight, SELF-CONTAINED liveness
//     tracker for `consume`-bound locals initialized from a method call
//     (the `consume g = @mutex.lock()` shape, generalized: ANY consume-
//     bound call-result, not hardcoded to a `Mutex`-named type — matches
//     "no type-name hardcoding" doctrine). This is a DELIBERATELY SMALLER,
//     dedicated approximation of the existing D131 `VarState` flow — not
//     literal code reuse: the existing `ConsumeCtx` pass is deeply
//     entangled with its own diagnostics (E_CONSUME_*) and branch-merge
//     precision (`MaybeConsumed`); wiring THIS analysis through it would
//     require understanding/touching a ~1000-line pass for an unrelated
//     purpose. The shared IDEA (states over a linear resource) is reused;
//     the code is not. Sequential, no branch-merge: a guard is "live" from
//     its declaring `Let` to the first call made directly on that name
//     (approximates `.unlock()`) or its enclosing block's exit.
// (c) "type declared safe (#share), verified structurally" — reuses
//     `protocols::share_check::is_mut_alias_safe` VERBATIM (D415's existing
//     structural walk), applied to the precise reached field's declared
//     type (not the whole receiver type — `MetricsRegistry`'s `mutex`
//     field being `#share` must not need `counters` to also qualify).
//
// ── Combinator inference ("RESOLVED 2026-08-05") ───────────────────────
// [`compute_guarded_params`] is Pass A: for every fn, which of ITS OWN
// function-typed parameters get invoked, directly by name, while one of
// its OWN consume-guards is live — the `Mutex.with_lock`/`RwLock.
// with_read`/`with_write`/`Semaphore.with_permit` shape
// (`std/src/runtime/sync.nv`). Pass B (the main walk) then treats a
// closure LITERAL passed at such a parameter position as running under a
// SYNTHETIC live guard — not the caller's own ambient guard state (the
// caller usually holds none at all; the guard is `with_lock`'s own,
// acquired internally, and is live at the closure's ACTUAL invocation
// time, not at the textual call-site in the caller's body).
//
// ── Generics / cross-module scope (documented, not silently dropped) ──
// A fn with ANY generic parameter is Undecided("generic") — the BROAD
// rule (not bound-sensitive), matching the census methodology exactly so
// the phase-1 dump is comparable to the pre-implementation measurement
// (`PROGRESS-p238-review.md` §A: 19.0% std / 6.3% polaris / 7.4% flagship).
// Bound-sensitivity (only a generic fn that actually sends its type-param
// into parallelism should be Undecided) is explicitly future work — see
// the plan's own "Цена меньше измеренной... работа первой волны" note.
//
// A resolved call whose target `Span` is NOT one of THIS module's own
// `Item::Fn` (i.e. std called from `nova-polaris`, etc.) is
// Undecided("cross_module_callee") — phase 1 measures one compile-unit's
// `Module` at a time (mirrors how `nova check std/src` and `nova check
// nova-polaris/src` are already run separately), so it cannot chase a tag
// across that boundary. This is a REAL, measured, reportable cost — not a
// silent gap — see the PROGRESS doc's numbers.

mod callbacks;
mod receiver;
mod local_dispatch;
mod resources;
mod owner;

use std::collections::{HashMap, HashSet};

use crate::ast::{
    ArrayElem, ArrayPatternElem, Block, CallArg, ClosureBody, ElseBranch, Expr, ExprId,
    ExprKind, FnBody, FnDecl, FnSigBody, GenericParam, HandlerMethodBody, InterpStrPart, Item,
    MapElem, MatchArmBody, Module, Param, Pattern, RecordField, SelectOp, Stmt, Trailing,
    TypeDecl, TypeDeclKind, TypeRef, VariantPatternKind,
};
use crate::diag::Span;

/// Stable per-fn/method identity — its declaration span. Matches
/// `resolved_callees`'s Span TARGET (`fd.span`) — the same identity
/// convention `check_unsafe_context_in_module`'s `unsafe_decl_spans`
/// already uses for exactly this reason (methods have no unique name).
pub type FnId = Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Safe,
    Undecided,
    Unsafe,
}

impl Tag {
    fn rank(self) -> u8 {
        match self {
            Tag::Safe => 0,
            Tag::Undecided => 1,
            Tag::Unsafe => 2,
        }
    }
}

/// П.3 basis + debug-dump vocabulary. `reason` is a FIXED set of static
/// codes (see the dump in [`run`]) so counters can be grouped.
/// For graph-propagated reasons, `detail_span` identifies the callee for [`render_chain`].
#[derive(Clone, Debug)]
pub struct FnSafety {
    pub tag: Tag,
    pub reason: &'static str,
    pub detail_span: Option<Span>,
}

// ── Pass 0: flat index over Item::Fn (free fns AND methods) ───────────

fn build_fn_index(module: &Module) -> HashMap<FnId, &FnDecl> {
    let mut idx = HashMap::new();
    for item in &module.items {
        if let Item::Fn(fd) = item {
            idx.insert(fd.span, fd);
        }
    }
    // Mirror build_type_decls for registry-only signatures. Imported sync
    // methods already entered through module.items above (#2506).
    for ext_mod in crate::codegen::external_registry::builtin_sig_modules() {
        for item in &ext_mod.items {
            if let Item::Fn(fd) = item {
                idx.entry(fd.span).or_insert(fd);
            }
        }
    }
    idx
}

fn build_type_decls(module: &Module) -> HashMap<String, &TypeDecl> {
    // Mirrors `CapabilityCtx::build`'s merge exactly (types/mod.rs): module-
    // declared types first, registry-only builtin modules fill in via `or_insert` so a
    // module-declared type of the same name wins.
    let mut type_decls: HashMap<String, &TypeDecl> = HashMap::new();
    for item in &module.items {
        if let Item::Type(t) = item {
            type_decls.insert(t.name.clone(), t);
        }
    }
    for ext_mod in crate::codegen::external_registry::builtin_sig_modules() {
        for item in &ext_mod.items {
            if let Item::Type(td) = item {
                type_decls.entry(td.name.clone()).or_insert(td);
            }
        }
    }
    type_decls
}

fn is_func_type(ty: &TypeRef) -> bool {
    match ty {
        TypeRef::Func { .. } => true,
        TypeRef::Readonly(inner, _) | TypeRef::Mut(inner, _) | TypeRef::Uninit(inner, _) => {
            is_func_type(inner)
        }
        _ => false,
    }
}

/// П.2/signature-level Undecided — computed BEFORE looking at the body at
/// all (matches the census methodology's own "decide from the signature
/// first" order, `PROGRESS-p238-review.md` §A).
///
/// Plan 238 Ф.3 (D446 §4/§5 амендмент, 2026-08-06): `fn_param_in_sig` —
/// "any fn taking a function-typed parameter is blanket Undecided,
/// regardless of what it does with it" — is RETRACTED here. Ф.1/Ф.2 needed
/// it because there was no way to tell "this fn invokes its own closure
/// parameter somewhere a fiber boundary could reach" from "this fn merely
/// ACCEPTS a closure and never calls it dangerously" (`Mutex.with_lock`
/// itself never touches unguarded state — only the CALLER-supplied closure
/// might, and that closure runs UNDER `with_lock`'s own guard in the first
/// place, per the ALREADY-EXISTING `compute_guarded_params`/Pass-A
/// mechanism). Ф.3 replaces the blanket rule with a PRECISE one:
/// [`compute_required_params`] infers, per function-typed PARAMETER
/// (not per function), whether THAT parameter is ever invoked from inside
/// a `spawn`/`detach`/`parallel for` reached in the declaring fn's own
/// body — directly, or transitively by forwarding the parameter, unchanged,
/// into another local fn's own required parameter (the graph fixed point
/// mirrors Ф.1's own tag propagation, "same idea, new axis"). The
/// ENCLOSING function's own tag no longer degrades just because it HAS a
/// function-typed parameter — it settles from its OWN touches/callees
/// exactly like any other function (measured effect: `Mutex.with_lock`/
/// `RwLock.with_read`/`with_write`/`Semaphore.with_permit` — none of which
/// touch `@`/a `mut` param themselves — settle `Tag::Safe` directly instead
/// of being blanket-Undecided, `PROGRESS-p238-f3.md` §1). The actual risk
/// (an UNSAFE closure reaching a required parameter) is checked
/// SEPARATELY, at every call site that PASSES an argument into a required
/// parameter position (`check_param_passing`, `E_FIBER_UNSAFE_ARG`) — where
/// the argument's own captures are syntactically visible, unlike here.
fn signature_undecided_reason(fd: &FnDecl) -> Option<&'static str> {
    if matches!(fd.body, FnBody::External) {
        return Some("no_body");
    }
    if !fd.generics.is_empty() {
        return Some("generic");
    }
    if fd.is_external || fd.extern_abi.is_some() {
        return Some("extern");
    }
    None
}

// ── Pass A ("RESOLVED 2026-08-05"): guarded closure parameters ────────
//
// Per fn, which of ITS OWN function-typed parameters (by index) are
// invoked, directly by name, while one of its OWN consume-guards is live.
// Purely intra-procedural — computed once for every fn BEFORE Pass B.
//
// Documented coverage limit: only the literal single-hop shape — `consume
// g = <expr>.<method>(); ...; <param>()` (a bare `Ident` call of the exact
// parameter name) while a guard is on the stack. A combinator that calls
// its closure parameter through another layer of indirection is not
// recognised (out of phase-1 scope; under-recognition only makes MORE
// closures fail to be recognised as guarded, which biases toward
// Undecided/Unsafe, never toward a false Safe).

fn compute_guarded_params(module: &Module) -> HashMap<Span, HashSet<usize>> {
    let mut out = HashMap::new();
    for item in &module.items {
        if let Item::Fn(fd) = item {
            if fd.params.is_empty() {
                continue;
            }
            let param_index: HashMap<&str, usize> = fd
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| (p.name.as_str(), i))
                .collect();
            let mut guards: Vec<String> = Vec::new();
            let mut found: HashSet<usize> = HashSet::new();
            match &fd.body {
                FnBody::Block(b) => gp_walk_block(b, &param_index, &mut guards, &mut found),
                FnBody::Expr(e) => gp_walk_expr(e, &param_index, &mut guards, &mut found),
                FnBody::External => {}
            }
            if !found.is_empty() {
                out.insert(fd.span, found);
            }
        }
    }
    out
}

fn gp_walk_block(
    b: &Block,
    params: &HashMap<&str, usize>,
    guards: &mut Vec<String>,
    found: &mut HashSet<usize>,
) {
    let mark = guards.len();
    for s in &b.stmts {
        gp_walk_stmt(s, params, guards, found);
    }
    if let Some(t) = &b.trailing {
        gp_walk_expr(t, params, guards, found);
    }
    guards.truncate(mark);
}

fn gp_walk_stmt(
    s: &Stmt,
    params: &HashMap<&str, usize>,
    guards: &mut Vec<String>,
    found: &mut HashSet<usize>,
) {
    match s {
        Stmt::Let(d) => {
            gp_walk_expr(&d.value, params, guards, found);
            if d.consume {
                if let Pattern::Ident { name, .. } = &d.pattern {
                    if matches!(d.value.kind, ExprKind::Call { .. }) {
                        guards.push(name.clone());
                    }
                }
            }
        }
        Stmt::Expr(e) => gp_walk_expr(e, params, guards, found),
        Stmt::Assign { target, value, .. } => {
            gp_walk_expr(target, params, guards, found);
            gp_walk_expr(value, params, guards, found);
        }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs {
                gp_walk_expr(e, params, guards, found);
            }
            for e in rhs {
                gp_walk_expr(e, params, guards, found);
            }
        }
        Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
            if let Some(v) = value {
                gp_walk_expr(v, params, guards, found);
            }
        }
        Stmt::Throw { value, .. } => gp_walk_expr(value, params, guards, found),
        Stmt::Defer { body, .. } => gp_walk_expr(body, params, guards, found),
        Stmt::ConsumeScope { init, body, .. } => {
            gp_walk_expr(init, params, guards, found);
            gp_walk_block(body, params, guards, found);
        }
        Stmt::Const(_)
        | Stmt::ConsumeReceiver(_) | Stmt::Continue(_)
        | Stmt::AssertStatic { .. }
        | Stmt::Assume { .. }
        | Stmt::Apply { .. }
        | Stmt::Calc { .. }
        | Stmt::Reveal { .. } => {}
    }
}

fn gp_walk_expr(
    e: &Expr,
    params: &HashMap<&str, usize>,
    guards: &mut Vec<String>,
    found: &mut HashSet<usize>,
) {
    match &e.kind {
        ExprKind::Call { func, args, trailing } => {
            // The `with_lock`/`with_read`/`with_write`/`with_permit` shape:
            // a bare call of one of THIS fn's own parameters, while a guard
            // introduced earlier in this same body is still live.
            if let ExprKind::Ident(name) = &func.kind {
                if let Some(&idx) = params.get(name.as_str()) {
                    if !guards.is_empty() {
                        found.insert(idx);
                    }
                }
            }
            gp_walk_expr(func, params, guards, found);
            for a in args {
                gp_walk_expr(a.expr(), params, guards, found);
            }
            if let Some(t) = trailing {
                match t {
                    Trailing::Block(b) => gp_walk_block(b, params, guards, found),
                    Trailing::LegacyBlockWithParams(tb) => {
                        gp_walk_block(&tb.body, params, guards, found)
                    }
                    // Trailing closure-sugar — own scope, skip (mirrors
                    // `own_fiber_call_names_expr`'s stance).
                    Trailing::Fn(_) => {}
                }
            }
            // A method called directly ON a live guard name ends its
            // liveness — approximates D131's Consumed transition (`.unlock()`
            // is the common case; ANY call on the exact binding is treated
            // as consuming it, conservative in the SAFE direction: this can
            // only under-count liveness, never over-count it).
            if let ExprKind::Member { obj, .. } = &func.kind {
                if let ExprKind::Ident(name) = &obj.kind {
                    guards.retain(|g| g != name);
                }
            }
        }
        ExprKind::Spawn(_) | ExprKind::Detach(_) | ExprKind::Blocking(_) => {}
        ExprKind::ParallelFor { iter, .. } => gp_walk_expr(iter, params, guards, found),
        ExprKind::Block(b) => gp_walk_block(b, params, guards, found),
        ExprKind::If { cond, then, else_ } => {
            gp_walk_expr(cond, params, guards, found);
            gp_walk_block(then, params, guards, found);
            match else_ {
                Some(ElseBranch::Block(b)) => gp_walk_block(b, params, guards, found),
                Some(ElseBranch::If(e2)) => gp_walk_expr(e2, params, guards, found),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            gp_walk_expr(scrutinee, params, guards, found);
            if let Some(g) = guard {
                gp_walk_expr(g, params, guards, found);
            }
            gp_walk_block(then, params, guards, found);
            match else_ {
                Some(ElseBranch::Block(b)) => gp_walk_block(b, params, guards, found),
                Some(ElseBranch::If(e2)) => gp_walk_expr(e2, params, guards, found),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            gp_walk_expr(scrutinee, params, guards, found);
            for a in arms {
                if let Some(g) = &a.guard {
                    gp_walk_expr(g, params, guards, found);
                }
                match &a.body {
                    MatchArmBody::Expr(be) => gp_walk_expr(be, params, guards, found),
                    MatchArmBody::Block(bb) => gp_walk_block(bb, params, guards, found),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            gp_walk_expr(iter, params, guards, found);
            gp_walk_block(body, params, guards, found);
        }
        ExprKind::While { cond, body, .. } => {
            gp_walk_expr(cond, params, guards, found);
            gp_walk_block(body, params, guards, found);
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            gp_walk_expr(scrutinee, params, guards, found);
            if let Some(g) = guard {
                gp_walk_expr(g, params, guards, found);
            }
            gp_walk_block(body, params, guards, found);
        }
        ExprKind::Loop { body, .. } => gp_walk_block(body, params, guards, found),
        ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
            if let Some(c) = cancel {
                gp_walk_expr(c, params, guards, found);
            }
            if let Some(dl) = deadline {
                gp_walk_expr(&dl.expr, params, guards, found);
            }
            if let Some(oh) = on_timeout {
                gp_walk_expr(oh, params, guards, found);
            }
            gp_walk_block(body, params, guards, found);
        }
        ExprKind::With { body, .. } => gp_walk_block(body, params, guards, found),
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => {
            gp_walk_block(body, params, guards, found)
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) | ExprKind::RefArg(inner) => {
            gp_walk_expr(inner, params, guards, found)
        }
        ExprKind::Coalesce(a, b) => {
            gp_walk_expr(a, params, guards, found);
            gp_walk_expr(b, params, guards, found);
        }
        ExprKind::Binary { left, right, .. } => {
            gp_walk_expr(left, params, guards, found);
            gp_walk_expr(right, params, guards, found);
        }
        ExprKind::Unary { operand, .. } => gp_walk_expr(operand, params, guards, found),
        ExprKind::Member { obj, .. } => gp_walk_expr(obj, params, guards, found),
        ExprKind::Index { obj, index } => {
            gp_walk_expr(obj, params, guards, found);
            gp_walk_expr(index, params, guards, found);
        }
        _ => {}
    }
}

// ── Pass B: per-fn facts (touches + local call-graph edges) ───────────

/// Where a "touch" (a write, or a call to a `mut @method`) is rooted.
/// Only these two shapes are "reachable from outside this one call" —
/// D446 П.3(a)'s "reachable" — a bare local never escapes on its own.
#[derive(Clone, Debug)]
enum PlaceRoot {
    SelfBare,
    SelfField(String),
    MutParam(String),
}

fn place_root(e: &Expr, mut_params: &HashSet<String>) -> Option<PlaceRoot> {
    match &e.kind {
        ExprKind::SelfAccess => Some(PlaceRoot::SelfBare),
        ExprKind::Ident(name) if mut_params.contains(name) => {
            Some(PlaceRoot::MutParam(name.clone()))
        }
        ExprKind::Member { obj, name } => match place_root(obj, mut_params) {
            Some(PlaceRoot::SelfBare) => Some(PlaceRoot::SelfField(name.clone())),
            // Deeper hop: keep the FIRST-hop classification (documented
            // phase-1 approximation — `share_check`'s own recursive walk on
            // the first field's type is still a sound, if imprecise,
            // conservative check for anything reachable beneath it).
            other @ Some(_) => other,
            None => None,
        },
        ExprKind::Index { obj, .. } => place_root(obj, mut_params),
        ExprKind::TurboFish { base, .. }
        | ExprKind::Try(base)
        | ExprKind::Bang(base)
        | ExprKind::RefArg(base) => place_root(base, mut_params),
        _ => None,
    }
}

/// Companion to [`place_root`] for a FREE-function call's ARGUMENTS (not a
/// receiver) — see `pb_walk_expr`'s `ExprKind::Ident(_)` callee branch.
/// `true` = this argument's syntactic root is provably NOT `@`/a `mut`
/// param of the CURRENT fn (a plain non-`mut` param, a local, or a value
/// with no traceable `Ident` root at all — a literal/computed temporary,
/// which cannot alias anything named). Walks through `Member`/zero-arg
/// method `Call` chains (`b.ptr()`) and the same wrapper set `place_root`
/// already strips. Deliberately conservative on anything it cannot trace
/// through (a `Call` with a non-`Member` callee, e.g. a further nested
/// free-fn call) — `false`, same "can't prove ⇒ not exempted" default.
fn arg_root_safe(e: &Expr, mut_params: &HashSet<String>) -> bool {
    match &e.kind {
        ExprKind::SelfAccess => false,
        ExprKind::Ident(name) => !mut_params.contains(name),
        ExprKind::Member { obj, .. } => arg_root_safe(obj, mut_params),
        ExprKind::Index { obj, .. } => arg_root_safe(obj, mut_params),
        ExprKind::As(inner, _) => arg_root_safe(inner, mut_params),
        ExprKind::TurboFish { base, .. }
        | ExprKind::Try(base)
        | ExprKind::Bang(base)
        | ExprKind::RefArg(base) => arg_root_safe(base, mut_params),
        // `b.ptr()`-style zero-arg method call — trace through to the
        // receiver; a call with a non-`Member` callee (nested free-fn
        // call) is NOT traced (conservative — no known live pattern needs
        // it, and guessing wrong here would be a false EXEMPTION, the
        // wrong direction to be wrong in).
        ExprKind::Call { func, .. } => match &func.kind {
            ExprKind::Member { obj, .. } => arg_root_safe(obj, mut_params),
            _ => false,
        },
        // No traceable `Ident` root at all (literal, arithmetic, etc.) —
        // cannot alias anything named.
        ExprKind::IntLit(_)
        | ExprKind::FloatLit(_)
        | ExprKind::StrLit(_)
        | ExprKind::BoolLit(_)
        | ExprKind::UnitLit
        | ExprKind::CharLit(_)
        | ExprKind::NullPtrLit
        | ExprKind::Binary { .. }
        | ExprKind::Unary { .. } => true,
        _ => false,
    }
}

#[derive(Default)]
struct FnFacts {
    /// Resolved LOCAL callees (target span found in this module's own
    /// `fn_index`) reached anywhere in this fn's synchronous execution,
    /// INCLUDING nested closure-literal bodies it constructs (a deliberate
    /// OVER-approximation — see module doc "touches inside nested closures
    /// count toward the enclosing fn").
    local_callees: HashSet<receiver::Edge>,
    receiver_results: receiver::Results,
    /// A touch (write or `mut @method` call) rooted at `@`/a `mut` param.
    touches: Vec<Touch>,
    /// At least one resolved call whose target is outside THIS module's
    /// own `fn_index` — see module doc "cross-module scope".
    cross_module_callee: bool,
    /// Plan 238 Ф.3 (D446 §4/§5 амендмент) — measured live gap: at least
    /// one call reached through a self/mut-param-rooted receiver's OWN
    /// DECLARED FIELD whose type is itself function-typed
    /// (`StreamBody { priv f fn() -> Option[[]u8] }`'s `(@f)()`), left
    /// UNRESOLVED by `resolved_callees` (there is no `Item::Fn` named `f`
    /// to resolve to — the field IS the callable value). Ф.1/Ф.2's Call-arm
    /// touch detection cannot syntactically tell "a field access being
    /// invoked" from "an unresolved METHOD call" — both are `Member{obj,
    /// name}` — and previously defaulted BOTH to the conservative
    /// `unguarded_mutation` (proven-Unsafe) touch class. That default is
    /// right for a genuinely opaque unresolved method, but WRONG for THIS
    /// syntactic shape: a call through a function-typed field is exactly
    /// D446 §4's "непрямые вызовы" territory (indeterminable target, not a
    /// proven state mutation) — the SAME confidence class this section's
    /// own `unguarded_mut_param`/`fn_param_in_sig`-successor reasons
    /// already occupy, not the harder-evidenced `@`-touch class. See
    /// `field_call_is_func_type`'s call site in `pb_walk_expr` (the ONLY
    /// producer of this flag) for the exact structural check.
    field_call_unresolved: bool,
}

struct Touch {
    view_load: bool,
    guarded: bool,
    share_ok: bool,
    /// Приёмка интегратора 2026-08-06 (третий раунд) — distinguishes the
    /// TWO shapes `place_root` can return, which are NOT the same danger:
    /// `true` (`SelfBare`/`SelfField`) — the receiver's OWN persistent
    /// state (the `MetricsRegistry`/`BucketTable` shape D446 exists to
    /// catch: an object with a LIFETIME beyond one call, reachable from
    /// many call sites/fibers — an unguarded touch here is a PROVEN race,
    /// `Tag::Unsafe`). `false` (`MutParam`) — an ordinary `mut` PARAMETER
    /// of a ONE-CALL scope; whether ITS specific argument at any given
    /// call site is exclusively-owned (a fresh scratch buffer threaded
    /// down a few hops) or genuinely shared is NOT decidable from the
    /// callee's signature alone — "cannot prove either way", `Tag::
    /// Undecided`, not a proven finding. Measured: `flush_out(mut tcp
    /// TcpStream, .., mut scratch []u8)` touching `scratch` — a `mut`
    /// PARAMETER, not `@` — was blanket `Tag::Unsafe` alongside genuine
    /// `@`-field races, collapsing two different confidence levels into
    /// one.
    is_self: bool,
}

fn place_root_is_self(root: &PlaceRoot) -> bool {
    matches!(root, PlaceRoot::SelfBare | PlaceRoot::SelfField(_))
}

// D423 R2: these operations lower to pure integer intrinsics. Require a
// proven integer receiver, including blanket methods on integer type sets.
fn integer_receiver(fd: &FnDecl, checker: &super::TypeCheckCtx) -> bool {
    let Some(r) = &fd.receiver else { return false };
    if let Some(g) = fd.generics.iter().find(|g| g.name == r.type_name) {
        return g.bounds.iter().any(|b| {
            let TypeRef::Named { path, generics, span, .. } = b else { return false };
            path.len() == 1 && generics.is_empty()
                && checker.typeset_all_scalar(&path[0], span.file_id, &mut HashSet::new())
        });
    }
    super::ResolvedType::scalar_from_int_name(&r.type_name).is_some() || r.type_name == "byte"
}

struct PassBCtx<'a> {
    library: &'a receiver::Library<'a>,
    vector_reader: bool,
    forwards_owned_slots: bool,
    integer_receiver: bool,
    resolved_callees: &'a HashMap<ExprId, Span>,
    fn_index: &'a HashMap<Span, &'a FnDecl>,
    guarded_params: &'a HashMap<Span, HashSet<usize>>,
    type_decls: &'a HashMap<String, &'a TypeDecl>,
    receiver_type: Option<&'a str>,
    mut_params: &'a HashSet<String>,
    param_types: &'a HashMap<String, TypeRef>,
}

fn touch_share_ok(root: &PlaceRoot, ctx: &PassBCtx) -> bool {
    let ty: Option<TypeRef> = match root {
        PlaceRoot::SelfField(f) => ctx.receiver_type.and_then(|tn| ctx.type_decls.get(tn)).and_then(
            |td| field_type_of(td, f),
        ),
        PlaceRoot::SelfBare => ctx.receiver_type.map(|tn| TypeRef::Named {
            path: vec![tn.to_string()],
            generics: vec![],
            span: Span::default(),
        }),
        PlaceRoot::MutParam(p) => ctx.param_types.get(p).cloned(),
    };
    match ty {
        Some(t) => {
            let q = super::CapShareQuery(ctx.type_decls);
            if crate::protocols::share_check::is_mut_alias_safe(&q, &t) {
                return true;
            }
            // Приёмка интегратора 2026-08-06 (четвёртый раунд) — measured
            // live gap: `TcpStream.rc` (wave 3 representation) is now
            // `*mut AtomicInt`, and `@share()`'s `@rc.fetch_add(1)` touches
            // a POINTER field — `is_mut_alias_safe`'s own poison-base rule
            // (`share_check.rs`: "a raw pointer, ANY pointee, never share
            // by structure — only the CONTAINING type's own `#share` vouch
            // escapes") refuses it unconditionally, deliberately, for ITS
            // OWN callers (the capture-check: a raw pointer CAPTURED by
            // reference has no static guarantee its pointee stays #share
            // for the alias's whole lifetime — that rule is right there).
            // `touch_share_ok` asks a NARROWER question — is calling a
            // method through THIS receiver's OWN field, whose declared
            // POINTEE type is statically known right here, safe — and for
            // that question a pointer to an audited `#share` type carries
            // the SAME vouch its pointee does: `*mut AtomicInt`'s pointee
            // IS `AtomicInt`, whose own atomic ops are its entire purpose.
            // Deref-through-pointer does not strip `#share`-ness, it is
            // just how the field happens to be stored.
            if pointee_share_ok(&t, ctx.type_decls) {
                return true;
            }
            // Ф.2 companion fix (D446 sync brick 2 — linearity, not brick
            // 3 — synchronization): a touch on a `consume`/LINEAR-typed
            // receiver (`TcpStream`/`Transaction`/... — D415's own named
            // examples) is safe for a DIFFERENT reason than `#share`: a
            // linear type's single-ownership discipline (D131/consume)
            // ALREADY guarantees no second alias exists to race with —
            // that is what makes `spawn consume c { ... }` sound in the
            // FIRST place (D415 §4). `is_mut_alias_safe` alone only
            // implements brick 3 (audited synchronization); without this,
            // EVERY `mut`-parameter of a linear type (the ordinary way a
            // moved-in resource is threaded through a call chain once
            // inside its owning fiber) was blanket Unsafe("unguarded_
            // mutation") — measured live gap: `TcpStream.read`/`.write`
            // inside `examples/flagship/aggregator`'s `spawn`/`detach`
            // bodies (36 seed-point rejections, virtually all bottoming
            // out in `TcpStream.*`/`TlsStream.*` touching their OWN
            // receiver — a receiver that, by construction, was `consume`d
            // into this fiber and can have no second owner).
            typeref_named_base(&t)
                .and_then(|b| ctx.type_decls.get(b))
                .map(|td| td.consume)
                .unwrap_or(false)
        }
        None => false,
    }
}

/// Strips `ro`/`mut`/`uninit` binding-modifier wrappers to the named base
/// type — mirrors `TypeCheckCtx::typeref_named_base` (types/mod.rs), not
/// shared directly (this module has no `&self` `TypeCheckCtx` to call it
/// on — same small-helper-duplication precedent as `callee_bare_name`).
fn typeref_named_base(ty: &TypeRef) -> Option<&str> {
    match ty {
        TypeRef::Named { path, .. } => path.last().map(|s| s.as_str()),
        TypeRef::Readonly(inner, _) | TypeRef::Mut(inner, _) | TypeRef::Uninit(inner, _) => {
            typeref_named_base(inner)
        }
        _ => None,
    }
}

/// Приёмка интегратора 2026-08-06 (четвёртый раунд): `true` iff `ty` is a
/// raw pointer (`*T`/`*mut T`/`*ro T`/`*uninit T` — any pointee modifier,
/// strips the SAME way `typeref_named_base` does) whose POINTEE resolves
/// to a type declaration carrying the `#share` audited vouch
/// (`TypeAttr::Share`). Used ONLY by [`touch_share_ok`] — a narrower,
/// intentional widening of `is_mut_alias_safe`'s own stricter "raw
/// pointer is an unconditional poison base" rule, see that call site's
/// doc for why the two questions differ.
fn pointee_share_ok(ty: &TypeRef, type_decls: &HashMap<String, &TypeDecl>) -> bool {
    match ty {
        TypeRef::Readonly(inner, _) | TypeRef::Mut(inner, _) | TypeRef::Uninit(inner, _) => {
            pointee_share_ok(inner, type_decls)
        }
        TypeRef::Pointer(inner, _) => typeref_named_base(inner)
            .and_then(|b| type_decls.get(b))
            .map(|td| td.attrs.contains(&crate::ast::TypeAttr::Share))
            .unwrap_or(false),
        _ => false,
    }
}

fn field_type_of(td: &TypeDecl, field: &str) -> Option<TypeRef> {
    let fields: &Vec<RecordField> = match &td.kind {
        TypeDeclKind::Record(fs) => fs,
        _ => return None,
    };
    fields.iter().find(|rf| rf.name == field).map(|rf| rf.ty.clone())
}

/// True iff the resolved target `mut @method`-mutates its receiver.
/// `None` target (unresolved locally — cross-module OR genuinely indirect)
/// is treated conservatively as "yes, assume it mutates" by the caller.
fn callee_mutates(span: Span, ctx: &PassBCtx) -> bool {
    ctx.fn_index
        .get(&span)
        .map(|fd| fd.receiver.as_ref().map(|r| r.mutable).unwrap_or(false))
        .unwrap_or(false)
}

/// Plan 238 Ф.3 (D446 §4/§5 амендмент) — `true` iff `name` is a DECLARED
/// field, on the type reached at `root`, whose OWN type is function-typed
/// (`is_func_type`). Mirrors [`touch_share_ok`]'s own by-`PlaceRoot` type
/// lookup (`SelfBare`→receiver type itself, `SelfField`/`MutParam`→that
/// field's/param's declared type) but asks a DIFFERENT question of it —
/// see [`FnFacts::field_call_unresolved`]'s doc for why this matters (a
/// call through such a field is D446 §4's indirect-call territory, not a
/// proven touch, even though it is syntactically indistinguishable from an
/// unresolved method call in `pb_walk_expr`'s Call arm).
fn field_call_is_func_type(root: &PlaceRoot, name: &str, ctx: &PassBCtx) -> bool {
    let owner_ty: Option<TypeRef> = match root {
        PlaceRoot::SelfBare => ctx.receiver_type.map(|tn| TypeRef::Named {
            path: vec![tn.to_string()],
            generics: vec![],
            span: Span::default(),
        }),
        PlaceRoot::SelfField(f) => {
            ctx.receiver_type.and_then(|tn| ctx.type_decls.get(tn)).and_then(|td| field_type_of(td, f))
        }
        PlaceRoot::MutParam(p) => ctx.param_types.get(p).cloned(),
    };
    let Some(owner_ty) = owner_ty else { return false };
    let Some(base) = typeref_named_base(&owner_ty) else { return false };
    let Some(td) = ctx.type_decls.get(base) else { return false };
    field_type_of(td, name).map(|ft| is_func_type(&ft)).unwrap_or(false)
}

fn record_call_edge(
    e: &Expr,
    producer: Option<receiver::Producer>,
    ctx: &PassBCtx,
    facts: &mut FnFacts,
) {
    if let Some(span) = ctx.resolved_callees.get(&e.id).copied() {
        if let Some(fd) = ctx.fn_index.get(&span) {
            let edge = facts.receiver_results.record(e.id, producer, fd, ctx.library);
            facts.local_callees.insert(edge);
        } else {
            facts.cross_module_callee = true;
        }
    }
}

fn analyze_fn_body(fd: &FnDecl, ctx: &PassBCtx) -> FnFacts {
    let mut facts = FnFacts::default();
    let mut guards: Vec<String> = Vec::new();
    match &fd.body {
        FnBody::Block(b) => pb_walk_block(b, ctx, &mut guards, &mut facts),
        FnBody::Expr(e) => pb_walk_expr(e, ctx, &mut guards, &mut facts),
        FnBody::External => {}
    }
    facts
}

fn pb_walk_block(b: &Block, ctx: &PassBCtx, guards: &mut Vec<String>, facts: &mut FnFacts) {
    let mark = guards.len();
    for s in &b.stmts {
        pb_walk_stmt(s, ctx, guards, facts);
    }
    if let Some(t) = &b.trailing {
        pb_walk_expr(t, ctx, guards, facts);
    }
    guards.truncate(mark);
}

fn pb_walk_stmt(s: &Stmt, ctx: &PassBCtx, guards: &mut Vec<String>, facts: &mut FnFacts) {
    match s {
        Stmt::Let(d) => {
            pb_walk_expr(&d.value, ctx, guards, facts);
            if d.consume {
                if let Pattern::Ident { name, .. } = &d.pattern {
                    if matches!(d.value.kind, ExprKind::Call { .. }) {
                        guards.push(name.clone());
                    }
                }
            }
        }
        Stmt::Expr(e) => pb_walk_expr(e, ctx, guards, facts),
        Stmt::Assign { target, value, .. } => {
            pb_walk_expr(value, ctx, guards, facts);
            if let Some(root) = place_root(target, ctx.mut_params) {
                facts.touches.push(Touch {
                    view_load: false,
                    guarded: !guards.is_empty(),
                    share_ok: touch_share_ok(&root, ctx),
                    is_self: place_root_is_self(&root),
                });
            } else {
                pb_walk_expr(target, ctx, guards, facts);
            }
        }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in rhs {
                pb_walk_expr(e, ctx, guards, facts);
            }
            for e in lhs {
                if let Some(root) = place_root(e, ctx.mut_params) {
                    facts.touches.push(Touch {
                        view_load: false,
                        guarded: !guards.is_empty(),
                        share_ok: touch_share_ok(&root, ctx),
                        is_self: place_root_is_self(&root),
                    });
                } else {
                    pb_walk_expr(e, ctx, guards, facts);
                }
            }
        }
        Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
            if let Some(v) = value {
                pb_walk_expr(v, ctx, guards, facts);
            }
        }
        Stmt::Throw { value, .. } => pb_walk_expr(value, ctx, guards, facts),
        Stmt::Defer { body, .. } => pb_walk_expr(body, ctx, guards, facts),
        Stmt::ConsumeScope { init, body, .. } => {
            pb_walk_expr(init, ctx, guards, facts);
            pb_walk_block(body, ctx, guards, facts);
        }
        Stmt::Const(_)
        | Stmt::ConsumeReceiver(_) | Stmt::Continue(_)
        | Stmt::AssertStatic { .. }
        | Stmt::Assume { .. }
        | Stmt::Apply { .. }
        | Stmt::Calc { .. }
        | Stmt::Reveal { .. } => {}
    }
}

/// Walk a closure LITERAL's own body with an ISOLATED, fresh guard-stack
/// (`initial`) — NOT the caller's ambient one. A closure is invoked at some
/// later, statically-unknown point (immediately, never, or deep inside a
/// combinator like `with_lock`); the guard state at the point it is
/// TEXTUALLY WRITTEN in the outer body is irrelevant to whether a guard is
/// live when it actually RUNS. `initial` is empty by default, or the
/// single synthetic guard pushed when this closure sits at an inferred
/// [`compute_guarded_params`] position (see `pb_walk_call_args`).
fn pb_walk_closure_body(body_expr: &Expr, ctx: &PassBCtx, initial: Vec<String>, facts: &mut FnFacts) {
    let mut guards = initial;
    match &body_expr.kind {
        ExprKind::Lambda { body, .. } => pb_walk_expr(body, ctx, &mut guards, facts),
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(e) => pb_walk_expr(e, ctx, &mut guards, facts),
            ClosureBody::Block(b) => pb_walk_block(b, ctx, &mut guards, facts),
        },
        ExprKind::ClosureFull(sb) => pb_walk_fn_sig_body(sb, ctx, &mut guards, facts),
        _ => pb_walk_expr(body_expr, ctx, &mut guards, facts),
    }
}

fn pb_walk_fn_sig_body(sb: &FnSigBody, ctx: &PassBCtx, guards: &mut Vec<String>, facts: &mut FnFacts) {
    match &sb.body {
        FnBody::Block(b) => pb_walk_block(b, ctx, guards, facts),
        FnBody::Expr(e) => pb_walk_expr(e, ctx, guards, facts),
        FnBody::External => {}
    }
}

fn is_closure_literal(e: &Expr) -> bool {
    matches!(
        e.kind,
        ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_)
    )
}

/// Args + trailing of a `Call` — walked with `guarded_params` applied: an
/// argument at a position the CALLEE (once resolved) is known to invoke
/// under a live lock gets a synthetic guard for its own body; everything
/// else recurses normally (ambient `guards` still applies to non-closure
/// sub-expressions, e.g. a nested call computing an argument value).
fn pb_walk_call_args(
    e: &Expr,
    args: &[CallArg],
    trailing: &Option<Trailing>,
    ctx: &PassBCtx,
    guards: &mut Vec<String>,
    facts: &mut FnFacts,
) {
    let guarded_idx: Option<&HashSet<usize>> = ctx
        .resolved_callees
        .get(&e.id)
        .and_then(|span| ctx.guarded_params.get(span));
    let callee_arity = ctx
        .resolved_callees
        .get(&e.id)
        .and_then(|span| ctx.fn_index.get(span))
        .map(|fd| fd.params.len());

    for (i, a) in args.iter().enumerate() {
        let arg_expr = a.expr();
        if is_closure_literal(arg_expr) && guarded_idx.map(|s| s.contains(&i)).unwrap_or(false) {
            pb_walk_closure_body(arg_expr, ctx, vec!["<synthetic>".to_string()], facts);
        } else {
            pb_walk_expr(arg_expr, ctx, guards, facts);
        }
    }
    if let Some(t) = trailing {
        match t {
            Trailing::Block(b) => pb_walk_block(b, ctx, guards, facts),
            Trailing::LegacyBlockWithParams(tb) => pb_walk_block(&tb.body, ctx, guards, facts),
            Trailing::Fn(sb) => {
                // Trailing closure binds to the LAST positional param —
                // Nova's trailing-closure convention.
                let trailing_idx = callee_arity.map(|n| n.saturating_sub(1));
                let synthetic = trailing_idx
                    .zip(guarded_idx)
                    .map(|(idx, s)| s.contains(&idx))
                    .unwrap_or(false);
                let mut local_guards = if synthetic { vec!["<synthetic>".to_string()] } else { Vec::new() };
                pb_walk_fn_sig_body(sb, ctx, &mut local_guards, facts);
            }
        }
    }
}

fn pb_walk_expr(e: &Expr, ctx: &PassBCtx, guards: &mut Vec<String>, facts: &mut FnFacts) {
    match &e.kind {
        ExprKind::Call { func, args, trailing } => {
            // Touch detection: a method call rooted at `@`/a `mut` param.
            let mut skip_edge = false;
            if let ExprKind::Member { obj, name } = &func.kind {
                if let Some(root) = place_root(obj, ctx.mut_params) {
                    let resolved = ctx.resolved_callees.get(&e.id).copied();
                    // Plan 238 Ф.3 (D446 §4/§5 амендмент) — see `FnFacts::
                    // field_call_unresolved`'s doc: an UNRESOLVED call whose
                    // `name` is a DECLARED, function-typed field on the
                    // reached type is a call THROUGH that field's value, not
                    // an unresolved METHOD — D446 §4's indirect-call
                    // territory (Undecided), not a proven `@`-touch (Unsafe).
                    // Checked BEFORE the conservative "unresolved ⇒ mutates"
                    // default below, which cannot make this distinction on
                    // its own.
                    if resolved.is_none() && field_call_is_func_type(&root, name, ctx) {
                        facts.field_call_unresolved = true;
                        pb_walk_expr(func, ctx, guards, facts);
                        pb_walk_call_args(e, args, trailing, ctx, guards, facts);
                        if let ExprKind::Member { obj, .. } = &func.kind {
                            if let ExprKind::Ident(name) = &obj.kind {
                                guards.retain(|g| g != name);
                            }
                        }
                        return;
                    }
                    let mutates = match resolved {
                        Some(span) if ctx.fn_index.contains_key(&span) => callee_mutates(span, ctx),
                        // Приёмка интегратора 2026-08-06 — measured live gap:
                        // raw-pointer intrinsic methods (`*T`'s hardcoded
                        // dispatch set, `types/mod.rs`'s own `is_raw_pointer_
                        // intrinsic_method` — "read"/"write"/"offset"/"offset_from"/
                        // ...) are NEVER `Item::Fn` (special-cased directly in
                        // codegen), so `resolved_callees` has NO entry for
                        // them — this arm's conservative "unresolved from a
                        // self/mut-param place ⇒ assume mutates" default fired
                        // on `@ptr.offset(i)` inside `str.find`/`.rfind`
                        // (`std/src/runtime/string/search.nv`), poisoning BOTH
                        // (and transitively EVERY caller — `str.find` is used
                        // pervasively) even though `.offset(..)` is PURE
                        // pointer arithmetic — it computes a new address, it
                        // never touches memory at all, let alone writes
                        // through `@`. `offset`/`dist` are the only two
                        // entries in that fixed set with this property (the
                        // rest — `read`/`write`/`copy_from`/... — genuinely
                        // access memory through the pointer and stay
                        // conservative).
                        // Registry 221.1 TBD (the Canopus build on the Oracle
                        // 0.1.12 line): `compare_bytes` (D216, plan 174.5)
                        // has the same property as those two -- it READS
                        // both ranges and writes nothing. It was not in this
                        // list when the RawMem migration moved `str
                        // @starts_with`/`@ends_with` onto it, so both were
                        // tagged Unsafe("unguarded_mutation") and every
                        // detached body that reached them -- transitively,
                        // through ordinary functions -- was refused. A pure
                        // intrinsic is not a mutation, whatever its name;
                        // each new pure one belongs HERE, next to the others.
                        None if ctx.integer_receiver && matches!(obj.kind, ExprKind::SelfAccess)
                            && matches!(name.as_str(), "overflowing_add" | "overflowing_sub" | "overflowing_mul") => false,
                        _ if name == "offset" || name == "offset_from" || name == "compare_bytes" => false,
                        // Cross-module OR genuinely unresolved (indirect)
                        // target reached FROM a self/mut-param place:
                        // conservative — assume it mutates (§0 default:
                        // "not proven ⇒ unsafe").
                        _ => true,
                    };
                    // A consume receiver owns its outer slots. Projecting one
                    // slot does not touch the storage reachable through it.
                    let owned_slot_read = ctx.forwards_owned_slots
                        && matches!(root, PlaceRoot::SelfBare)
                        && resolved.and_then(|span| ctx.fn_index.get(&span))
                            .is_some_and(|fd| receiver::slot_projection(fd));
                    if mutates && !owned_slot_read {
                        facts.touches.push(Touch {
                            view_load: resolved.is_none() && receiver::view_load(obj, name, ctx),
                            guarded: !guards.is_empty(),
                            share_ok: if guards.is_empty() { touch_share_ok(&root, ctx) } else { false },
                            is_self: place_root_is_self(&root),
                        });
                    }
                    // Приёмка интегратора 2026-08-06 — measured live gap:
                    // `BucketTable.bucket_for` (`nova-polaris/src/middleware/
                    // ratelimit.nv`) does `consume g = @mutex.lock(); ...;
                    // @buckets.insert(..)` — the DIRECT touch above is
                    // correctly marked `guarded: true` (not itself flagged),
                    // but `record_call_edge` (below, unconditional) STILL
                    // added `HashMap.insert` as a graph edge regardless of
                    // guard state — and `HashMap.insert`'s OWN tag is
                    // Unsafe("unguarded_mutation") UNCONDITIONALLY (it
                    // touches ITS OWN `@`, `HashMap` is ordinary, not
                    // `#share`/`consume`) — so `bucket_for` inherited
                    // `calls_unsafe` from ITS OWN correctly-guarded callee,
                    // silently OVERRIDING the guard verdict the direct-touch
                    // check just computed. The guard protects exactly this:
                    // a call reached while `g` is live, on the SAME `@`-
                    // rooted receiver, whose ENTIRE unsafety is its own
                    // direct self-touch (not something deeper/unrelated) —
                    // skip the edge so the fixed-point does not re-derive
                    // "unguarded" from a call that plainly IS guarded here.
                    if !guards.is_empty() && mutates {
                        if let Some(span) = resolved {
                            if ctx.fn_index.contains_key(&span) {
                                skip_edge = true;
                            }
                        }
                    }
                } else {
                    // Ф.2 fix (measured live gap — `Path.join_path`'s `out.push
                    // (..)`, `read_dir`'s local `Vec`-building, pervasive across
                    // `std`/flagship): `obj` resolves to NEITHER `@` nor a
                    // `mut`-param of THIS fn — a purely LOCAL, non-escaping
                    // receiver (the SAME "local mut accumulator is not a touch"
                    // exemption the module doc already states for a DIRECT
                    // assignment `out = ...`; `record_call_edge`, unlike
                    // `place_root`'s OWN touch check above, did not previously
                    // apply that exemption to a METHOD CALL on such a receiver
                    // — `out.push(x)` unconditionally added `Vec.push` as a
                    // graph edge regardless of `out`'s locality, so ANY caller
                    // of an ordinary (non-`#share`) collection's mutating method
                    // permanently inherited that method's OWN unavoidable
                    // "touches its own `@`" tag — transitively poisoning nearly
                    // every real caller (measured: flagship `examples/flagship/
                    // aggregator` alone produced 37 seed-point rejections before
                    // this fix, virtually all bottoming out in `Vec.*`/`String.*`
                    // mutating their OWN receiver, not in anything actually
                    // reachable from OUTSIDE the local call). If the resolved
                    // target is a LOCALLY-known (`ctx.fn_index`) `mut @method`,
                    // skip the graph edge: whatever it does to ITS OWN receiver
                    // is exactly as safe as this fn mutating `out` directly,
                    // which Pass B already exempts. A genuinely opaque target
                    // (unresolved, or resolved outside this module) still
                    // records the edge — this fix narrows ONLY the provably-
                    // safe "local receiver, known same-module mutator" case,
                    // it does not touch the `@`/`mut`-param path above at all
                    // (a receiver ACTUALLY rooted at `@`/a param is unaffected
                    // — that is the genuinely observable-outside-this-call
                    // case D446 exists to catch, e.g. the metrics.nv/
                    // ratelimit.nv shape).
                    if let Some(span) = ctx.resolved_callees.get(&e.id).copied() {
                        // A bound method can dispatch outside the receiver's storage.
                        if ctx.fn_index.get(&span).is_some_and(|fd| !local_dispatch::bound_receiver(fd))
                            && callee_mutates(span, ctx)
                        {
                            skip_edge = true;
                        }
                    }
                }
            } else if matches!(func.kind, ExprKind::Ident(_)) {
                // Приёмка интегратора 2026-08-06 — companion fix, free-
                // function twin of the Member-receiver case above. Measured
                // live gap: `net_addr_loopback_into(port as u16, b.ptr())`/
                // `fs_stat_size(img.ptr())`-style raw-pointer FFI wrappers
                // (`std/src/net/ffi.nv`, `std/src/fs/ffi.nv`) — their OWN
                // signature is unconditionally `no_body`+"takes a raw
                // pointer" (nothing can vouch for an opaque `*T`/`*mut T`
                // structurally), but EVERY pointer-bearing argument at
                // THIS call site traces back to a value `b`/`img` this fn
                // owns exclusively (a fresh local, or its own non-`mut`
                // parameter — never `@`/a `mut` param, checked by
                // `arg_root_safe` below, same "not observable outside this
                // call" reasoning as `place_root`'s touch check). Checked
                // against the target's OWN SIGNATURE directly (`signature_
                // undecided_reason`, not its settled tag — the fixed-point
                // hasn't run yet at this point in `run`, ordering over
                // `fn_index` is not guaranteed) — `no_body` specifically,
                // since that is the ONLY signature-level reason this
                // exemption is meant to cover (a `generic`/`extern`/
                // `fn_param_in_sig` target is left untouched, still records
                // the edge, conservative default unchanged).
                if let Some(span) = ctx.resolved_callees.get(&e.id).copied() {
                    if let Some(target_fd) = ctx.fn_index.get(&span) {
                        if signature_undecided_reason(target_fd) == Some("no_body")
                            && args.iter().all(|a| arg_root_safe(a.expr(), ctx.mut_params))
                        {
                            skip_edge = true;
                        }
                    }
                }
            }
            // The receiver's result must be known before judging this use.
            // A factory may return an existing alias, unlike a local place.
            pb_walk_expr(func, ctx, guards, facts);
            let producer = receiver::producer(func);
            if !skip_edge || producer.is_some_and(receiver::Producer::is_temporary) {
                record_call_edge(e, producer, ctx, facts);
            }
            pb_walk_call_args(e, args, trailing, ctx, guards, facts);
            // Consume-the-guard bookkeeping (mirrors Pass A exactly).
            if let ExprKind::Member { obj, .. } = &func.kind {
                if let ExprKind::Ident(name) = &obj.kind {
                    guards.retain(|g| g != name);
                }
            }
        }
        ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_) => {
            // A closure literal reached OUTSIDE call-argument position
            // (stored in a `let`, returned, put in a record field, ...):
            // invocation timing is unknown, so it is walked with a FRESH,
            // empty guard-stack — NOT the ambient one (see
            // `pb_walk_closure_body`'s doc). Its touches still count toward
            // THIS enclosing fn's facts (deliberate over-approximation,
            // module doc).
            pb_walk_closure_body(e, ctx, Vec::new(), facts);
        }
        ExprKind::Spawn(inner) => pb_walk_expr(inner, ctx, guards, facts),
        ExprKind::Detach(b) | ExprKind::Blocking(b) => pb_walk_block(b, ctx, guards, facts),
        ExprKind::ParallelFor { iter, body, .. } => {
            pb_walk_expr(iter, ctx, guards, facts);
            pb_walk_block(body, ctx, guards, facts);
        }
        ExprKind::Block(b) => pb_walk_block(b, ctx, guards, facts),
        ExprKind::If { cond, then, else_ } => {
            pb_walk_expr(cond, ctx, guards, facts);
            pb_walk_block(then, ctx, guards, facts);
            match else_ {
                Some(ElseBranch::Block(b)) => pb_walk_block(b, ctx, guards, facts),
                Some(ElseBranch::If(e2)) => pb_walk_expr(e2, ctx, guards, facts),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            pb_walk_expr(scrutinee, ctx, guards, facts);
            if let Some(g) = guard {
                pb_walk_expr(g, ctx, guards, facts);
            }
            pb_walk_block(then, ctx, guards, facts);
            match else_ {
                Some(ElseBranch::Block(b)) => pb_walk_block(b, ctx, guards, facts),
                Some(ElseBranch::If(e2)) => pb_walk_expr(e2, ctx, guards, facts),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            pb_walk_expr(scrutinee, ctx, guards, facts);
            for a in arms {
                if let Some(g) = &a.guard {
                    pb_walk_expr(g, ctx, guards, facts);
                }
                match &a.body {
                    MatchArmBody::Expr(be) => pb_walk_expr(be, ctx, guards, facts),
                    MatchArmBody::Block(bb) => pb_walk_block(bb, ctx, guards, facts),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            pb_walk_expr(iter, ctx, guards, facts);
            pb_walk_block(body, ctx, guards, facts);
        }
        ExprKind::While { cond, body, .. } => {
            pb_walk_expr(cond, ctx, guards, facts);
            pb_walk_block(body, ctx, guards, facts);
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            pb_walk_expr(scrutinee, ctx, guards, facts);
            if let Some(g) = guard {
                pb_walk_expr(g, ctx, guards, facts);
            }
            pb_walk_block(body, ctx, guards, facts);
        }
        ExprKind::Loop { body, .. } => pb_walk_block(body, ctx, guards, facts),
        ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
            if let Some(c) = cancel {
                pb_walk_expr(c, ctx, guards, facts);
            }
            if let Some(dl) = deadline {
                pb_walk_expr(&dl.expr, ctx, guards, facts);
            }
            if let Some(oh) = on_timeout {
                pb_walk_expr(oh, ctx, guards, facts);
            }
            pb_walk_block(body, ctx, guards, facts);
        }
        ExprKind::With { bindings, body } => {
            for b in bindings {
                pb_walk_expr(&b.handler, ctx, guards, facts);
            }
            pb_walk_block(body, ctx, guards, facts);
        }
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => {
            pb_walk_block(body, ctx, guards, facts)
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) | ExprKind::RefArg(inner) => {
            pb_walk_expr(inner, ctx, guards, facts)
        }
        ExprKind::Coalesce(a, b) => {
            pb_walk_expr(a, ctx, guards, facts);
            pb_walk_expr(b, ctx, guards, facts);
        }
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => pb_walk_expr(inner, ctx, guards, facts),
        ExprKind::Binary { left, right, .. } => {
            pb_walk_expr(left, ctx, guards, facts);
            pb_walk_expr(right, ctx, guards, facts);
        }
        ExprKind::Unary { operand, .. } => pb_walk_expr(operand, ctx, guards, facts),
        ExprKind::Member { obj, .. } => pb_walk_expr(obj, ctx, guards, facts),
        ExprKind::Index { obj, index } => {
            pb_walk_expr(obj, ctx, guards, facts);
            pb_walk_expr(index, ctx, guards, facts);
        }
        ExprKind::TupleLit(elems) => {
            for el in elems {
                pb_walk_expr(el, ctx, guards, facts);
            }
        }
        ExprKind::TurboFish { base, .. } => pb_walk_expr(base, ctx, guards, facts),
        _ => {}
    }
}

// ── Fixed-point graph propagation ───────────────────────────────────────

enum Intra {
    Fixed(FnSafety),
    CandidateSafe(&'static str),
}

fn facts_to_intra(facts: &FnFacts) -> Intra {
    // Приёмка интегратора 2026-08-06 (третий раунд): a `@`/self-rooted
    // unguarded touch is a PROVEN finding (the receiver is persistent,
    // reachable-again state — `Tag::Unsafe`, always enforced). A `mut`-
    // PARAMETER-rooted one is the model's OWN limit — whether THIS
    // argument is exclusively-owned isn't decidable from the callee's
    // signature (`Tag::Undecided`, gated). Self-touches checked FIRST —
    // if a fn has BOTH kinds, the proven finding wins (worse tag).
    if facts.touches.iter().any(|t| !t.guarded && !t.share_ok && t.is_self) {
        return Intra::Fixed(FnSafety {
            tag: Tag::Unsafe,
            reason: receiver::unguarded_reason(facts),
            detail_span: None,
        });
    }
    if facts.touches.iter().any(|t| !t.guarded && !t.share_ok && !t.is_self) {
        return Intra::Fixed(FnSafety {
            tag: Tag::Undecided,
            reason: "unguarded_mut_param",
            detail_span: None,
        });
    }
    if facts.cross_module_callee {
        return Intra::Fixed(FnSafety {
            tag: Tag::Undecided,
            reason: "cross_module_callee",
            detail_span: None,
        });
    }
    // Plan 238 Ф.3 (D446 §4/§5 амендмент) — see `FnFacts::field_call_
    // unresolved`'s doc: a call through a function-typed FIELD is D446 §4's
    // indirect-call territory, model-limit Undecided, not a proven touch.
    if facts.field_call_unresolved {
        return Intra::Fixed(FnSafety {
            tag: Tag::Undecided,
            reason: "field_call_unresolved",
            detail_span: None,
        });
    }
    if facts.touches.is_empty() {
        Intra::CandidateSafe("no_mutation")
    } else if facts.touches.iter().any(|t| t.guarded) {
        Intra::CandidateSafe("guarded")
    } else {
        Intra::CandidateSafe("share_verified")
    }
}

#[derive(Default)]
pub(super) struct Safety {
    pub(super) tags: HashMap<Span, FnSafety>,
    unproven_dispatch: HashSet<Span>,
    dispatch: HashSet<(Span, Span)>,
}

/// П.1/П.2/П.4: entry point. Computes a [`FnSafety`] for every `Item::Fn`
/// in `module` and, iff `NOVA_DEBUG_FIBER_SAFETY=1`, prints the counters
/// dump this phase's acceptance invariant reads (§4 of the p238-f1 brief:
/// "число бирок == число функций+методов").
pub(super) fn run(module: &Module, checker: &super::TypeCheckCtx) -> Safety {
    let resolved_callees = &*checker.resolved_callees.borrow();
    let fn_index = build_fn_index(module);
    if fn_index.is_empty() {
        return Safety::default();
    }
    let guarded_params = compute_guarded_params(module);
    let type_decls = build_type_decls(module);
    let mut library = receiver::Library::new(module, &fn_index, resolved_callees);
    library.prepare_dispatch(checker, &fn_index);

    let mut candidates: HashMap<Span, &'static str> = HashMap::new();
    let mut local_callees_of: HashMap<Span, HashSet<receiver::Edge>> = HashMap::new();
    let mut final_tag: HashMap<Span, FnSafety> = HashMap::new();
    let mut copy_readers = Vec::new();

    for (&span, fd) in &fn_index {
        let receiver_type = fd.receiver.as_ref().map(|r| r.type_name.as_str());
        let mut_params: HashSet<String> =
            fd.params.iter().filter(|p| p.is_mut).map(|p| p.name.clone()).collect();
        let param_types: HashMap<String, TypeRef> =
            fd.params.iter().map(|p: &Param| (p.name.clone(), p.ty.clone())).collect();
        let ctx = PassBCtx {
            library: &library,
            vector_reader: receiver::vector_reader(fd, module),
            forwards_owned_slots: receiver::forwards_owned_slots(fd, resolved_callees, &fn_index),
            integer_receiver: integer_receiver(fd, checker),
            resolved_callees,
            fn_index: &fn_index,
            guarded_params: &guarded_params,
            type_decls: &type_decls,
            receiver_type,
            mut_params: &mut_params,
            param_types: &param_types,
        };
        if let Some(reason) = signature_undecided_reason(fd) {
            // Ф.2 (D446 sync brick 3): an extern (no-body) METHOD on a
            // `#share`-verified receiver type is that type's OWN audited
            // synchronized primitive (Atomic*/Mutex/CancelToken/... — the
            // white list's actual FFI implementation) — not "unprovable".
            // Measured live gap: `CancelToken.cancel`/`.is_cancelled`
            // (both `export extern "nova" fn`, `CancelToken` is `#share`,
            // D415-audited) were blanket Undecided("no_body") before this
            // fix — the white list existed on the TYPE but was never
            // consulted for its own extern methods. `is_mut_alias_safe`
            // (D415's structural walk, VERBATIM reuse — same call
            // `touch_share_ok` below already makes) on the receiver type
            // itself decides.
            if reason == "no_body" {
                // Ф.2: only an INSTANCE receiver (`@`) has an actual `self`
                // value whose OWN `#share`-ness is the right question —
                // route it through the receiver-type check below. A
                // STATIC-receiver extern (`SocketAddr.loopback(port)`,
                // `Receiver::kind == Static`, no `@` in its body at all —
                // essentially a namespaced free fn) has NOTHING to check
                // `#share` on; the args-safety check (the SAME one
                // receiverless free fns use) is the right question for it
                // instead. Measured live gap: `SocketAddr.loopback`
                // (`export extern "nova" fn SocketAddr.loopback(port u16)
                // -> Self`) was blanket Undecided("no_body") — the
                // receiver-type check tried (wrongly) to verify `#share`
                // on `SocketAddr` itself, which is not what a static ctor
                // even touches.
                let is_instance_recv = fd
                    .receiver
                    .as_ref()
                    .map(|r| r.kind == crate::ast::ReceiverKind::Instance)
                    .unwrap_or(false);
                if is_instance_recv {
                    if let Some(tn) = receiver_type {
                        let recv_ty = TypeRef::Named {
                            path: vec![tn.to_string()],
                            generics: vec![],
                            span: Span::default(),
                        };
                        let q = super::CapShareQuery(&type_decls);
                        if crate::protocols::share_check::is_mut_alias_safe(&q, &recv_ty) {
                            final_tag.insert(
                                span,
                                FnSafety {
                                    tag: Tag::Safe,
                                    reason: "share_verified_extern",
                                    detail_span: None,
                                },
                            );
                            continue;
                        }
                    }
                } else {
                    // Ф.2 companion fix — a receiverless-or-STATIC extern
                    // (no `@` value to check `#share` on — either no
                    // receiver at all, or a static/namespaced one) whose
                    // ENTIRE signature (every param, the return type) is
                    // `mut`-alias-safe (D415's own "ro/primitive ⇒
                    // shareable" brick 1, `is_mut_alias_safe` again —
                    // reused, not a new rule) receives nothing it could
                    // hand a caller-visible mutable alias through, so
                    // whatever the FFI body does internally cannot touch
                    // caller-observable shared state via ITS ARGUMENTS. A
                    // bare `mut T` parameter type is EXCLUDED on purpose
                    // (`TypeRef::Mut` fails `is_mut_alias_safe`'s own check
                    // already — no special-casing needed) since that DOES
                    // let the FFI write through a caller-visible place.
                    // Measured live gaps: `assert(cond bool)`/`assert(cond
                    // bool, msg str)` (`std/src/prelude/runtime.nv`, used
                    // pervasively inside `spawn` bodies across the ENTIRE
                    // test corpus) and `SocketAddr.loopback(port u16)` —
                    // both were blanket Undecided("no_body") despite being
                    // unable to reach any state beyond their own by-value
                    // args.
                    // NOTE: `is_mut_alias_safe` (`Access::Mut`, fixed) is
                    // the WRONG predicate here — it is D415's "is aliasing
                    // this MUT BINDING safe" check, which refuses EVERY
                    // bare scalar unconditionally (`bool`/`str`/`int` —
                    // "a writable scalar cell aliased across fibers IS the
                    // race", `share_check.rs`'s own comment) REGARDLESS of
                    // whether this specific parameter is actually mutable —
                    // it assumes `Access::Mut` universally, so `assert(cond
                    // bool)` failed THIS check even though `cond` is an
                    // ordinary by-VALUE bool copy, not an alias to
                    // anything. `is_alias_read_safe` (`Access::Read`) is
                    // the right predicate for a plain by-value PARAMETER —
                    // the callee reads/copies it, it does not hand back a
                    // caller-visible mutable place. A parameter EXPLICITLY
                    // typed `mut T` is excluded by hand (not through
                    // `share_rec`'s `TypeRef::Mut` arm, which just forwards
                    // whatever `access` it's given — see that arm's own
                    // comment: the mut/ro distinction there is meant to
                    // come from the BINDING at a capture site, not from a
                    // signature's own type annotation) — a genuine `mut`
                    // parameter DOES let the FFI write through a
                    // caller-visible place and must not be blessed here.
                    let q = super::CapShareQuery(&type_decls);
                    let param_safe = |ty: &TypeRef| -> bool {
                        if matches!(ty, TypeRef::Mut(..)) {
                            return false;
                        }
                        // `never` (a fn that does not return normally —
                        // `panic(msg str) -> never`) produces NO value
                        // ever, so it cannot hand back a caller-visible
                        // alias — trivially safe, but `share_rec` has no
                        // dedicated arm for it (parses as an ordinary
                        // `TypeRef::Named{path:["never"]}`, not in
                        // `NOVA_PRIMITIVES`, falls through to the unknown-
                        // type refusal). `Self` on a STATIC receiver
                        // (`SocketAddr.loopback(..) -> Self`) resolves to
                        // a BRAND NEW instance of the receiver type being
                        // constructed and returned — not an alias to any
                        // EXISTING caller-visible state — also trivially
                        // safe regardless of what `is_alias_read_safe`
                        // would say about the receiver type's OWN general
                        // `#share`-ness (a fresh value has no second owner
                        // yet). Both measured live gaps on `std/src/net`.
                        if let TypeRef::Named { path, generics, .. } = ty {
                            if generics.is_empty() && path.len() == 1 {
                                if path[0] == "never" || path[0] == "Self" {
                                    return true;
                                }
                            }
                        }
                        // Приёмка интегратора 2026-08-06: a raw pointer
                        // to a NON-`mut` pointee (`*T` — the parser's OWN
                        // canonical default, `parser/mod.rs`: "`*T` →
                        // Pointer(T) (default ≡ ro target)"; only `*mut T`
                        // → `Pointer(Mut(T))` is writable) cannot be
                        // written through AT ALL — `share_check.rs`'s
                        // `share_rec` refuses EVERY `TypeRef::Pointer`
                        // unconditionally (it does not consult the pointee
                        // modifier), which is the right call FOR ITS OWN
                        // callers (D415 capture-check — a captured `mut`
                        // BINDING's aliasing is a different question from a
                        // parameter's declared TYPE) but too coarse here.
                        // Measured live gap: `net_addr_port(addr *u8) ->
                        // u16`/`fs_stat_size(img *u8) -> int` (both plain
                        // `*T`, read-only by the type itself) were blanket
                        // Undecided("no_body"). Handled LOCALLY (not by
                        // editing `share_check.rs`, which other, unrelated
                        // callers rely on staying exactly as strict as it
                        // is) — only a bare `TypeRef::Pointer` whose
                        // pointee is NOT itself `TypeRef::Mut` is treated
                        // as safe; `*mut T` still falls through to
                        // `is_alias_read_safe`'s unconditional refusal.
                        if let TypeRef::Pointer(inner, _) = ty {
                            if !matches!(inner.as_ref(), TypeRef::Mut(..)) {
                                return true;
                            }
                        }
                        crate::protocols::share_check::is_alias_read_safe(&q, ty)
                    };
                    let all_safe = fd.params.iter().all(|p| param_safe(&p.ty))
                        && fd.return_type.as_ref().map_or(true, |rt| param_safe(rt));
                    if all_safe {
                        final_tag.insert(
                            span,
                            FnSafety {
                                tag: Tag::Safe,
                                reason: "share_verified_extern_args",
                                detail_span: None,
                            },
                        );
                        continue;
                    }
                }
            }
            // Приёмка интегратора 2026-08-06 (второй раунд): a GENERIC fn
            // is now the SAME fixed-point candidate as an ordinary one —
            // "Safe iff every RESOLVED callee is Safe" IS the fixed point
            // this whole graph already computes; the earlier "zero calls"
            // leaf rule was an unnecessary special case of exactly that
            // (owner's call — "не выдумывай спецслучай"). Falls through to
            // the shared `analyze_fn_body`/`facts_to_intra` path below,
            // UNCHANGED from the non-generic case; `candidates`/`local_
            // callees_of` do not know or care that a span came from a
            // "generic" signature. The residual, UNCLOSED risk this
            // accepts (same one the plan's own bound-sensitivity deferral
            // already named, D446 Ф.1 report §6 pt.4): a call dispatched
            // THROUGH the generic parameter's own protocol bound (`t.
            // display()` for `fn[T Printable]`) is invisible to `resolved_
            // callees` the SAME way any unresolvable indirect target is —
            // such a fn can settle Safe without that call ever being
            // counted. This is not NEW exposure specific to generics
            // (protocol/existential dispatch is already invisible to this
            // graph for non-generic code too); it is the owner-accepted
            // cost of closing the FAR more common "generic leaf/plumbing
            // fn calling only concrete, resolvable things" case.
            if reason != "generic" {
                final_tag.insert(
                    span,
                    FnSafety { tag: Tag::Undecided, reason, detail_span: None },
                );
                continue;
            }
        }
        let facts = analyze_fn_body(fd, &ctx);
        if receiver::copy_reads_only(fd, &facts, module) {
            copy_readers.push(span);
        }
        local_callees_of.insert(span, facts.local_callees.clone());
        match facts_to_intra(&facts) {
            Intra::Fixed(fs) => {
                final_tag.insert(span, fs);
            }
            Intra::CandidateSafe(reason) => {
                candidates.insert(span, reason);
            }
        }
    }

    // Keep the unsafe tag. Only an edge with a proven immutable byte
    // source and an independent result can discharge this read.
    for span in copy_readers {
        if receiver::copy_dependencies_safe(span, &local_callees_of, &candidates, &final_tag) {
            if let Some(tag) = final_tag.get_mut(&span) {
                tag.reason = receiver::COPY_VIEW_READ;
            }
        }
    }

    // Standard iterative dataflow: a
    // candidate settles once every LOCAL callee has settled; Fixed fns
    // settle immediately above and never wait on anything (Unsafe/
    // Undecided cannot become "better" by inspecting callees).
    let mut changed = true;
    while changed {
        changed = false;
        for (&span, &reason) in &candidates {
            if final_tag.contains_key(&span) {
                continue;
            }
            let callees = local_callees_of.get(&span).cloned().unwrap_or_default();
            if callees.iter().all(|c| final_tag.contains_key(&c.target)) {
                let mut worst = Tag::Safe;
                let mut worst_detail: Option<(&'static str, Span)> = None;
                for edge in &callees {
                    let c = &edge.target;
                    if let Some(cfs) = final_tag.get(c) {
                        if edge.proves_use(cfs) { continue; }
                        if cfs.tag.rank() > worst.rank() {
                            worst = cfs.tag;
                            let r = if cfs.tag == Tag::Unsafe { "calls_unsafe" } else { "calls_undecided" };
                            worst_detail = Some((r, *c));
                        }
                    }
                }
                let fs = match worst {
                    Tag::Safe => FnSafety { tag: Tag::Safe, reason, detail_span: None },
                    _ => {
                        let (r, callee_span) = worst_detail.unwrap();
                        FnSafety { tag: worst, reason: r, detail_span: Some(callee_span) }
                    }
                };
                final_tag.insert(span, fs);
                changed = true;
            }
        }
    }
    // Leftover: candidates stuck in a cycle among themselves (mutual
    // recursion where neither side reaches a settled base case). Resolve
    // using ONLY their own intra-procedural reason — same "cycle with no
    // path to unsafe never gets marked unsafe" reasoning
    // used for transitive SameThread.
    for (&span, &reason) in &candidates {
        final_tag.entry(span).or_insert(FnSafety { tag: Tag::Safe, reason, detail_span: None });
    }

    debug_assert_eq!(
        final_tag.len(),
        fn_index.len(),
        "Plan 238 Ф.1 invariant: every Item::Fn must receive exactly one tag"
    );

    maybe_dump(&final_tag, &fn_index);
    // A fresh argument at a boundary cannot excuse an unrelated unsafe
    // implementation reached through a bound. Follow every undischargeable
    // edge, independent of which cause the diagnostic prints.
    let mut callers = HashMap::<Span, Vec<Span>>::new();
    for (&caller, edges) in &local_callees_of {
        for edge in edges {
            if final_tag.get(&edge.target).is_some_and(|tag| tag.tag == Tag::Unsafe && !edge.proves_use(tag)) {
                callers.entry(edge.target).or_default().push(caller);
            }
        }
    }
    let mut pending: Vec<_> = fn_index.iter()
        .filter(|(span, fd)| local_dispatch::bound_receiver(fd)
            && final_tag.get(span).is_some_and(|tag| tag.tag == Tag::Unsafe))
        .map(|(&span, _)| span).collect();
    let mut unproven_dispatch = HashSet::new();
    while let Some(span) = pending.pop() {
        if unproven_dispatch.insert(span) {
            pending.extend(callers.remove(&span).into_iter().flatten());
        }
    }
    Safety { tags: final_tag, unproven_dispatch, dispatch: library.into_dispatch() }
}

fn render_fn_name(fd: &FnDecl) -> String {
    match &fd.receiver {
        Some(r) => format!("{}.{}", r.type_name, fd.name),
        None => fd.name.clone(),
    }
}

fn maybe_dump(final_tag: &HashMap<Span, FnSafety>, fn_index: &HashMap<Span, &FnDecl>) {
    if std::env::var("NOVA_DEBUG_FIBER_SAFETY").ok().as_deref() != Some("1") {
        return;
    }
    let total = final_tag.len();
    let mut safe = 0usize;
    let mut unsafe_ = 0usize;
    let mut undecided = 0usize;
    let mut by_reason: HashMap<&'static str, usize> = HashMap::new();
    for fs in final_tag.values() {
        match fs.tag {
            Tag::Safe => safe += 1,
            Tag::Unsafe => unsafe_ += 1,
            Tag::Undecided => undecided += 1,
        }
        *by_reason.entry(fs.reason).or_insert(0) += 1;
    }
    eprintln!("[NOVA_DEBUG_FIBER_SAFETY] Plan 238 Ф.1 dump");
    eprintln!(
        "[NOVA_DEBUG_FIBER_SAFETY] total={} safe={} ({:.1}%) unsafe={} ({:.1}%) undecided={} ({:.1}%)",
        total,
        safe,
        pct(safe, total),
        unsafe_,
        pct(unsafe_, total),
        undecided,
        pct(undecided, total),
    );
    let mut reasons: Vec<(&'static str, usize)> = by_reason.into_iter().collect();
    reasons.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    for (reason, count) in reasons {
        eprintln!(
            "[NOVA_DEBUG_FIBER_SAFETY]   reason={:<22} count={:<6} ({:.1}%)",
            reason,
            count,
            pct(count, total)
        );
    }
    eprintln!(
        "[NOVA_DEBUG_FIBER_SAFETY] invariant tags=={} fns=={}: {}",
        total,
        fn_index.len(),
        total == fn_index.len()
    );

    // Optional, separate opt-in: one line per fn with a globally-stable
    // identity (file_id:start-end — Span's own fields, unique per
    // declaration). `nova check <dir>` re-checks the SAME function once per
    // compile-unit that transitively imports it (each entry file's `Module`
    // flattens its own transitive-import closure), so the aggregate counters
    // above are PER COMPILE-UNIT, not per-program — summing them across a
    // whole `std/src` run double/triple-counts shared functions. This line
    // lets an external script dedupe by identity and get a true
    // whole-corpus aggregate (used for the Ф.1 measurement in
    // `docs/plans/wip/PROGRESS-p238-f1.md`; not part of the brief's own
    // "counters" ask, kept opt-in so it does not bloat the default dump).
    if std::env::var("NOVA_DEBUG_FIBER_SAFETY_VERBOSE").ok().as_deref() == Some("1") {
        // Identity for cross-run dedup: `Span.file_id` is only stable WITHIN
        // one `check_module_impl` call (`SourceMap` — diag.rs — is built
        // fresh per compile-unit, `0` = "this session's own entry file"), so
        // it CANNOT be used to recognise "the same physical declaration"
        // across the many per-entry-file compile-units a whole-directory
        // `nova check <dir>` run performs. `(start, end)` byte offsets ARE
        // stable (computed from the file's own unchanged text) and, paired
        // with the declaration's name + receiver type, are a practically
        // unique key without needing the file path at all.
        for (span, fs) in final_tag {
            let (name, recv) = fn_index
                .get(span)
                .map(|fd| (fd.name.as_str(), fd.receiver.as_ref().map(|r| r.type_name.as_str()).unwrap_or("")))
                .unwrap_or(("?", ""));
            eprintln!(
                "[NOVA_DEBUG_FIBER_SAFETY_FN] fn={}::{}@{}-{} file={} tag={:?} reason={}",
                recv, name, span.start, span.end, span.file_id, fs.tag, fs.reason
            );
        }
    }
}

fn pct(n: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        (n as f64) * 100.0 / (total as f64)
    }
}

// ============================================================================
// Plan 238 Ф.2 (D446 "Ф.8-НОВАЯ", план раздел "П.2"/"Критерий приёмки"):
// enforcement at fiber-SEEDING points. Phase 1 built the total bирка (tag)
// over the resolved call graph and deliberately enforced NOTHING (measurement
// only). This section is the missing other half: `spawn`/`detach`/`parallel
// for` bodies are exactly the places D446 §1 names as where a SECOND fiber
// gets added — `main` (and every ordinary fn body outside one of these three
// constructs) is the base unit and never seeds on its own. `supervised { }`
// is NOT a fourth boundary of its own (D446 Ф.6 decision 1's "надзор,
// порождающий детей" cashes out as: a supervised body spawns children via an
// ordinary `spawn` INSIDE it — that `spawn` node is what actually seeds, and
// `find_seeds_*` below reaches it exactly like any other, since it recurses
// through `Supervised`'s body).
// ============================================================================

/// One `Call` reached SYNCHRONOUSLY inside a seed body — its own span (for
/// diagnostic placement), `ExprId` (the `resolved_callees` lookup key), and
/// the BARE callee name (last segment only — `foo`/`Type.method`'s `method`/
/// `a::b::c`'s `c`) used by the two fallbacks below when `resolved_callees`
/// itself has no entry (see their doc comments for WHY that gap exists and
/// is not itself a soundness hole).
struct SeedCall {
    id: ExprId,
    receiver_call: Option<receiver::Producer>,
    site: Span,
    name: Option<String>,
    /// `(type_name, method_name)` for the generic-static-receiver call
    /// shapes (`Vec[T].new(...)`/`[]u8.new(...)`) — see [`static_receiver_
    /// type_method`]'s doc for why bare-`name` fallback alone cannot
    /// disambiguate these (measured: `[]u8.new()`'s bare name "new" collides
    /// with EVERY OTHER type's constructor in `name_index`).
    static_key: Option<(String, String)>,
    /// True iff this is a `obj.method(..)` call whose `obj` is a bare
    /// `Ident` bound by a `Let` WITHIN this seed body (never captured from
    /// the enclosing scope) — see the push site's doc comment.
    local_receiver: bool,
}

/// Mirrors `types/mod.rs`'s `generic_static_receiver` (duplicated — same
/// established "small, stable snippet, cheaper to copy than to plumb a
/// cross-module dependency" precedent as `callee_bare_name`/`call_callee_
/// name` below): recognises the TWO generic-static-receiver shapes the
/// parser produces — `Vec[T].new(...)` (`Member{ obj: TurboFish{ base:
/// Ident|Path(1) }, name }`) and the `[]T` slice-sugar spelling
/// (`Member{ obj: Path(["__array", elem]), name }`, normalized to the
/// `"Vec"` key — `callnorm.rs`'s own `static_key` convention). `None` for
/// every other call shape (this is intentionally narrow — ordinary
/// instance/free calls already resolve via `resolved_callees` directly or
/// via the bare-name fallback; this ONLY exists for the one measured shape
/// neither of those two handles).
fn static_receiver_type_method(func: &Expr) -> Option<(String, String)> {
    let ExprKind::Member { obj, name } = &func.kind else { return None };
    match &obj.kind {
        ExprKind::TurboFish { base, .. } => match &base.kind {
            ExprKind::Ident(n) => Some((n.clone(), name.clone())),
            ExprKind::Path(parts) if parts.len() == 1 => Some((parts[0].clone(), name.clone())),
            _ => None,
        },
        ExprKind::Path(parts) if parts.len() == 2 && parts[0] == "__array" => {
            Some(("Vec".to_string(), name.clone()))
        }
        _ => None,
    }
}

/// Mirrors `types/mod.rs`'s own `call_callee_name` (duplicated, not shared —
/// same "small, stable snippet, cheaper to copy than to plumb a shared
/// dependency across module boundaries" precedent that function's own doc
/// comment already establishes for an identical need).
fn callee_bare_name(func: &Expr) -> Option<String> {
    match &func.kind {
        ExprKind::Ident(n) => Some(n.clone()),
        ExprKind::Member { name, .. } => Some(name.clone()),
        ExprKind::Path(segs) => segs.last().cloned(),
        _ => None,
    }
}

/// D446 sync-side brick 3 ("белый список синхронизированных... концы
/// каналов"): channel send/recv and the timer-channel constructors are
/// COMPILER BUILTINS with no corresponding `Item::Fn` anywhere in `std`
/// (verified by grep — `std/src/concurrency/timer.nv`'s own comment on
/// `ChanReader.close_after` says it outright: "via compiler builtin, not
/// via this fn"; channel `send`/`recv`/`try_send`/`try_recv` have no
/// declaration in `std/src/concurrency/*.nv`/`prelude/*.nv` at all — the
/// channel TYPE itself is compiler-intrinsic, not a `std`-defined generic
/// type with ordinary methods). A call to one of these can therefore NEVER
/// have a `resolved_callees` entry — that is not "target statically
/// unknown" (D446 §4's actual concern, a value of function type invoked
/// through a param/field), it is a plumbing fact about where the dispatch
/// lives. Channel endpoints are explicitly the D446 white list's OWN
/// example of a safe-by-construction synchronized primitive — treating a
/// call to one as `Safe` here is applying that brick, not suppressing a
/// finding. A narrow, explicitly-named allowlist (mirrors the established
/// `is_suspend_op_path`/`is_raw_pointer_intrinsic_method` precedent
/// elsewhere in this file's sibling module for the identical class of
/// problem — a compiler-builtin op with no AST `FnDecl` to hang a tag on).
fn is_builtin_channel_or_timer_op(name: &str) -> bool {
    matches!(name, "send" | "recv" | "try_send" | "try_recv" | "close_after" | "tick_every")
}

/// Ф.2 entry point: walk EVERY `Item::Fn`/`Item::Test` body in `module`
/// (`module.items` is already flat — folder-modules included, `Module.
/// items`'s own doc: "остаются flat for backward compat") looking for a
/// `spawn`/`detach`/`parallel for` node anywhere in it (not just top-level —
/// `find_seeds_expr`/`find_seeds_block` recurse through the WHOLE body).
/// `tags` is the SAME map [`run`] returned for this module (Phase 1's
/// bирка) — reused, not recomputed. `fn_index` is rebuilt locally (cheap,
/// module-sized single pass — mirrors [`run`]'s own, kept separate so this
/// fn's signature does not depend on `run`'s internals).
pub(super) fn check_seed_points(
    module: &Module,
    resolved_callees: &HashMap<ExprId, Span>,
    safety: &Safety,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    let tags = &safety.tags;
    let fn_index = build_fn_index(module);
    // Name-based fallback index (bare fn/method NAME → every declaration
    // span sharing it, receiver ignored) — see `check_one_seed`'s doc for
    // WHY this is needed (a `resolved_callees` coverage gap for certain
    // call shapes, measured on the real `std` corpus: generic-blanket
    // primitive-receiver methods like `T@to_millis()`/`T@sleep()` and the
    // `__array::Elem.new(...)` slice-sugar constructor shape never get a
    // `resolved_callees` entry even though they ARE ordinary, unambiguous
    // `Item::Fn`s). Only consulted when a call's target is ambiguous by
    // NAME (2+ spans) does the fallback decline to guess (same "ambiguity
    // → don't guess" stance `resolve_tuple_call_return` already documents
    // elsewhere in this crate for an analogous problem).
    let mut name_index: HashMap<String, Vec<Span>> = HashMap::new();
    // `(receiver type, method)` fallback for the generic-static-receiver
    // shapes `static_receiver_type_method` recognises — see [`SeedCall`]'s
    // doc: `[]u8.new()`'s bare name "new" collides with every OTHER type's
    // constructor in `name_index`, this index disambiguates by receiver too.
    let mut type_method_index = SeedMethods {
        by_type: HashMap::new(),
        unproven_dispatch: &safety.unproven_dispatch,
        library: receiver::Library::new(module, &fn_index, resolved_callees),
    };
    type_method_index.library.use_dispatch(&safety.dispatch);
    for (&span, fd) in &fn_index {
        name_index.entry(fd.name.clone()).or_default().push(span);
        if let Some(r) = &fd.receiver {
            type_method_index.by_type
                .entry((r.type_name.clone(), fd.name.clone()))
                .or_default()
                .push(span);
        }
    }
    // Plan 238 Ф.3 (D446 §4/§5 амендмент): fn-typed param NAMES of the
    // Item::Fn currently being walked — see `check_one_seed`'s use of
    // `own_param_names` for why (a call to one of THESE by bare name is no
    // longer this section's problem to flag; the requirement/passing-check
    // mechanism in `check_param_passing` covers it exactly, everywhere it
    // is actually passed an argument). Empty set for `Item::Test` (a test
    // body has no params of its own).
    let empty_param_names: HashSet<String> = HashSet::new();
    for item in &module.items {
        match item {
            Item::Fn(fd) => {
                let own_param_names: HashSet<String> =
                    fd.params.iter().filter(|p| is_func_type(&p.ty)).map(|p| p.name.clone()).collect();
                match &fd.body {
                    FnBody::Block(b) => find_seeds_block(
                        b, resolved_callees, tags, &fn_index, &name_index, &type_method_index,
                        &own_param_names, errors,
                    ),
                    FnBody::Expr(e) => find_seeds_expr(
                        e, resolved_callees, tags, &fn_index, &name_index, &type_method_index,
                        &own_param_names, errors,
                    ),
                    FnBody::External => {}
                }
            }
            Item::Test(td) => find_seeds_block(
                &td.body, resolved_callees, tags, &fn_index, &name_index, &type_method_index,
                &empty_param_names, errors,
            ),
            _ => {}
        }
    }
}

/// Full recursive walk (same `ExprKind` coverage as Pass B's `pb_walk_expr`)
/// looking for a seed node ANYWHERE in the tree — including nested inside
/// call arguments, closures, branches, etc. At each `Spawn`/`Detach`/
/// `ParallelFor`, checks that ONE seed's own call surface (`check_one_seed_*`)
/// and THEN keeps recursing into its body too, so a seed nested inside
/// another seed gets its own, independent check (matches `own_fiber_call_
/// names_expr`'s established "stop the SURFACE scan at a nested boundary,
/// but the OUTER walk still visits it" split, reused here as two functions
/// instead of one flag).
fn find_seeds_block(
    b: &Block,
    rc: &HashMap<ExprId, Span>,
    tags: &HashMap<Span, FnSafety>,
    fn_index: &HashMap<Span, &FnDecl>,
    name_index: &HashMap<String, Vec<Span>>,
    type_method_index: &SeedMethods<'_>,
    own_param_names: &HashSet<String>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    for s in &b.stmts {
        find_seeds_stmt(s, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
    }
    if let Some(t) = &b.trailing {
        find_seeds_expr(t, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
    }
}

fn find_seeds_stmt(
    s: &Stmt,
    rc: &HashMap<ExprId, Span>,
    tags: &HashMap<Span, FnSafety>,
    fn_index: &HashMap<Span, &FnDecl>,
    name_index: &HashMap<String, Vec<Span>>,
    type_method_index: &SeedMethods<'_>,
    own_param_names: &HashSet<String>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    match s {
        Stmt::Let(d) => find_seeds_expr(&d.value, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        Stmt::Expr(e) => find_seeds_expr(e, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        Stmt::Assign { target, value, .. } => {
            find_seeds_expr(target, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_expr(value, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs {
                find_seeds_expr(e, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
            for e in rhs {
                find_seeds_expr(e, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
        }
        Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
            if let Some(v) = value {
                find_seeds_expr(v, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
        }
        Stmt::Throw { value, .. } => find_seeds_expr(value, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        Stmt::Defer { body, .. } => find_seeds_expr(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        Stmt::ConsumeScope { init, body, .. } => {
            find_seeds_expr(init, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        Stmt::Const(_)
        | Stmt::ConsumeReceiver(_) | Stmt::Continue(_)
        | Stmt::AssertStatic { .. }
        | Stmt::Assume { .. }
        | Stmt::Apply { .. }
        | Stmt::Calc { .. }
        | Stmt::Reveal { .. } => {}
    }
}

fn find_seeds_expr(
    e: &Expr,
    rc: &HashMap<ExprId, Span>,
    tags: &HashMap<Span, FnSafety>,
    fn_index: &HashMap<Span, &FnDecl>,
    name_index: &HashMap<String, Vec<Span>>,
    type_method_index: &SeedMethods<'_>,
    own_param_names: &HashSet<String>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    match &e.kind {
        ExprKind::Spawn(inner) => {
            let mut calls = Vec::new();
            let mut locals = HashSet::new();
            collect_seed_calls_expr(inner, &mut calls, &mut locals);
            check_one_seed("spawn", &calls, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_expr(inner, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::Detach(body) => {
            let mut calls = Vec::new();
            let mut locals = HashSet::new();
            collect_seed_calls_block(body, &mut calls, &mut locals);
            check_one_seed("detach", &calls, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::ParallelFor { iter, body, .. } => {
            find_seeds_expr(iter, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            let mut calls = Vec::new();
            let mut locals = HashSet::new();
            collect_seed_calls_block(body, &mut calls, &mut locals);
            check_one_seed("parallel for", &calls, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::Blocking(b) => find_seeds_block(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        ExprKind::Call { func, args, trailing } => {
            find_seeds_expr(func, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            for a in args {
                find_seeds_expr(a.expr(), rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
            if let Some(t) = trailing {
                match t {
                    Trailing::Block(b) => find_seeds_block(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                    Trailing::LegacyBlockWithParams(tb) => {
                        find_seeds_block(&tb.body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors)
                    }
                    Trailing::Fn(sb) => match &sb.body {
                        FnBody::Block(b) => find_seeds_block(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                        FnBody::Expr(ex) => find_seeds_expr(ex, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                        FnBody::External => {}
                    },
                }
            }
        }
        ExprKind::Lambda { body, .. } => find_seeds_expr(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(ex) => find_seeds_expr(ex, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
            ClosureBody::Block(b) => find_seeds_block(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        },
        ExprKind::ClosureFull(sb) => match &sb.body {
            FnBody::Block(b) => find_seeds_block(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
            FnBody::Expr(ex) => find_seeds_expr(ex, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
            FnBody::External => {}
        },
        ExprKind::Block(b) => find_seeds_block(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        ExprKind::If { cond, then, else_ } => {
            find_seeds_expr(cond, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_block(then, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            match else_ {
                Some(ElseBranch::Block(b)) => find_seeds_block(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                Some(ElseBranch::If(e2)) => find_seeds_expr(e2, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            find_seeds_expr(scrutinee, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            if let Some(g) = guard {
                find_seeds_expr(g, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
            find_seeds_block(then, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            match else_ {
                Some(ElseBranch::Block(b)) => find_seeds_block(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                Some(ElseBranch::If(e2)) => find_seeds_expr(e2, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            find_seeds_expr(scrutinee, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            for a in arms {
                if let Some(g) = &a.guard {
                    find_seeds_expr(g, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
                }
                match &a.body {
                    MatchArmBody::Expr(be) => find_seeds_expr(be, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                    MatchArmBody::Block(bb) => find_seeds_block(bb, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            find_seeds_expr(iter, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::While { cond, body, .. } => {
            find_seeds_expr(cond, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            find_seeds_expr(scrutinee, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            if let Some(g) = guard {
                find_seeds_expr(g, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::Loop { body, .. } => find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
            if let Some(c) = cancel {
                find_seeds_expr(c, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
            if let Some(dl) = deadline {
                find_seeds_expr(&dl.expr, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
            if let Some(oh) = on_timeout {
                find_seeds_expr(oh, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::With { bindings, body } => {
            for b in bindings {
                find_seeds_expr(&b.handler, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => {
            find_seeds_block(body, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors)
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) | ExprKind::RefArg(inner) => {
            find_seeds_expr(inner, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors)
        }
        ExprKind::Coalesce(a, b) => {
            find_seeds_expr(a, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_expr(b, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => {
            find_seeds_expr(inner, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors)
        }
        ExprKind::Binary { left, right, .. } => {
            find_seeds_expr(left, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_expr(right, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::Unary { operand, .. } => find_seeds_expr(operand, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        ExprKind::Member { obj, .. } => find_seeds_expr(obj, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        ExprKind::Index { obj, index } => {
            find_seeds_expr(obj, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            find_seeds_expr(index, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
        }
        ExprKind::TupleLit(elems) => {
            for el in elems {
                find_seeds_expr(el, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors);
            }
        }
        ExprKind::TurboFish { base, .. } => find_seeds_expr(base, rc, tags, fn_index, name_index, type_method_index, own_param_names, errors),
        _ => {}
    }
}

/// The "stop at a NESTED boundary" half — collects every `Call` reached
/// SYNCHRONOUSLY in `e`'s execution as part of THIS seed body (recursing
/// through ordinary control flow/closures-defined-and-inspected-here), but
/// does NOT descend into a nested `Spawn`/`Detach`/`ParallelFor`/`Blocking` —
/// that one is a SEPARATE seed, checked independently by `find_seeds_expr`
/// (mirrors `own_fiber_call_names_expr`'s identical stance, D441/A-V10).
fn collect_seed_calls_expr(e: &Expr, out: &mut Vec<SeedCall>, locals: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Call { func, args, trailing } => {
            // Ф.2 (приёмка 2026-08-06 — измеренный live gap, `Vec.resize`/
            // `.push`/... blanket-Unsafe from touching THEIR OWN receiver,
            // reached via `obj.method(..)` where `obj` is a name bound by a
            // `Let` WITHIN this very seed body — never captured from the
            // enclosing scope at all, provably fresh/non-escaping. Mirrors
            // `record_call_edge`'s OWN "local receiver, mutating method"
            // exemption (Pass B, used when computing ANOTHER function's own
            // facts) — this is the SAME reasoning applied at the SEED point
            // itself, which `record_call_edge`'s fix could not reach (a
            // seed body is not an `Item::Fn`, its own calls are gated
            // directly against the callee's GLOBAL tag, which is Unsafe
            // unconditionally for an ordinary `mut @method`). See
            // `check_resolved_target`'s use of this flag for the exact,
            // narrow condition under which it is honored (self-touch only,
            // never a deeper `calls_unsafe/undecided` propagation).
            let local_receiver = match &func.kind {
                ExprKind::Member { obj, .. } => match &obj.kind {
                    ExprKind::Ident(name) => locals.contains(name),
                    _ => false,
                },
                // Приёмка интегратора 2026-08-06 (третий раунд) — companion
                // for a FREE-function call whose value-bearing arguments are
                // ALL seed-local (`write_response_keepalive(shs, resp)`
                // where both `shs`/`resp` are `let`-bound in this same
                // spawn body): the exact same "fresh, non-escaping" proof,
                // just for a free fn instead of a method receiver. `true`
                // only when EVERY argument is a bare local `Ident` (no
                // partial credit — a mixed call with even one non-local
                // arg stays unexempted, conservative).
                ExprKind::Ident(_) => !args.is_empty()
                    && args.iter().all(|a| match &a.expr().kind {
                        ExprKind::Ident(name) => locals.contains(name),
                        _ => false,
                    }),
                _ => false,
            };
            out.push(SeedCall {
                id: e.id,
                receiver_call: receiver::producer(func),
                site: e.span,
                name: callee_bare_name(func),
                static_key: static_receiver_type_method(func),
                local_receiver,
            });
            collect_seed_calls_expr(func, out, locals);
            for a in args {
                collect_seed_calls_expr(a.expr(), out, locals);
            }
            if let Some(t) = trailing {
                match t {
                    Trailing::Block(b) => collect_seed_calls_block(b, out, locals),
                    Trailing::LegacyBlockWithParams(tb) => collect_seed_calls_block(&tb.body, out, locals),
                    Trailing::Fn(sb) => match &sb.body {
                        FnBody::Block(b) => collect_seed_calls_block(b, out, locals),
                        FnBody::Expr(ex) => collect_seed_calls_expr(ex, out, locals),
                        FnBody::External => {}
                    },
                }
            }
        }
        ExprKind::Lambda { body, .. } => collect_seed_calls_expr(body, out, locals),
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(ex) => collect_seed_calls_expr(ex, out, locals),
            ClosureBody::Block(b) => collect_seed_calls_block(b, out, locals),
        },
        ExprKind::ClosureFull(sb) => match &sb.body {
            FnBody::Block(b) => collect_seed_calls_block(b, out, locals),
            FnBody::Expr(ex) => collect_seed_calls_expr(ex, out, locals),
            FnBody::External => {}
        },
        // Nested seed boundary — its own, independent check (`find_seeds_*`
        // reaches it separately); do not fold its calls into THIS seed's
        // surface.
        ExprKind::Spawn(_)
        | ExprKind::Detach(_)
        | ExprKind::ParallelFor { .. }
        | ExprKind::Blocking(_) => {}
        ExprKind::Block(b) => collect_seed_calls_block(b, out, locals),
        ExprKind::If { cond, then, else_ } => {
            collect_seed_calls_expr(cond, out, locals);
            collect_seed_calls_block(then, out, locals);
            match else_ {
                Some(ElseBranch::Block(b)) => collect_seed_calls_block(b, out, locals),
                Some(ElseBranch::If(e2)) => collect_seed_calls_expr(e2, out, locals),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            collect_seed_calls_expr(scrutinee, out, locals);
            if let Some(g) = guard {
                collect_seed_calls_expr(g, out, locals);
            }
            collect_seed_calls_block(then, out, locals);
            match else_ {
                Some(ElseBranch::Block(b)) => collect_seed_calls_block(b, out, locals),
                Some(ElseBranch::If(e2)) => collect_seed_calls_expr(e2, out, locals),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            collect_seed_calls_expr(scrutinee, out, locals);
            for a in arms {
                if let Some(g) = &a.guard {
                    collect_seed_calls_expr(g, out, locals);
                }
                match &a.body {
                    MatchArmBody::Expr(be) => collect_seed_calls_expr(be, out, locals),
                    MatchArmBody::Block(bb) => collect_seed_calls_block(bb, out, locals),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            collect_seed_calls_expr(iter, out, locals);
            collect_seed_calls_block(body, out, locals);
        }
        ExprKind::While { cond, body, .. } => {
            collect_seed_calls_expr(cond, out, locals);
            collect_seed_calls_block(body, out, locals);
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            collect_seed_calls_expr(scrutinee, out, locals);
            if let Some(g) = guard {
                collect_seed_calls_expr(g, out, locals);
            }
            collect_seed_calls_block(body, out, locals);
        }
        ExprKind::Loop { body, .. } => collect_seed_calls_block(body, out, locals),
        ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
            if let Some(c) = cancel {
                collect_seed_calls_expr(c, out, locals);
            }
            if let Some(dl) = deadline {
                collect_seed_calls_expr(&dl.expr, out, locals);
            }
            if let Some(oh) = on_timeout {
                collect_seed_calls_expr(oh, out, locals);
            }
            collect_seed_calls_block(body, out, locals);
        }
        ExprKind::With { bindings, body } => {
            for b in bindings {
                collect_seed_calls_expr(&b.handler, out, locals);
            }
            collect_seed_calls_block(body, out, locals);
        }
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => {
            collect_seed_calls_block(body, out, locals)
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) | ExprKind::RefArg(inner) => {
            collect_seed_calls_expr(inner, out, locals)
        }
        ExprKind::Coalesce(a, b) => {
            collect_seed_calls_expr(a, out, locals);
            collect_seed_calls_expr(b, out, locals);
        }
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => collect_seed_calls_expr(inner, out, locals),
        ExprKind::Binary { left, right, .. } => {
            collect_seed_calls_expr(left, out, locals);
            collect_seed_calls_expr(right, out, locals);
        }
        ExprKind::Unary { operand, .. } => collect_seed_calls_expr(operand, out, locals),
        ExprKind::Member { obj, .. } => collect_seed_calls_expr(obj, out, locals),
        ExprKind::Index { obj, index } => {
            collect_seed_calls_expr(obj, out, locals);
            collect_seed_calls_expr(index, out, locals);
        }
        ExprKind::TupleLit(elems) => {
            for el in elems {
                collect_seed_calls_expr(el, out, locals);
            }
        }
        ExprKind::TurboFish { base, .. } => collect_seed_calls_expr(base, out, locals),
        _ => {}
    }
}

fn collect_seed_calls_block(b: &Block, out: &mut Vec<SeedCall>, locals: &mut HashSet<String>) {
    for s in &b.stmts {
        collect_seed_calls_stmt(s, out, locals);
    }
    if let Some(t) = &b.trailing {
        collect_seed_calls_expr(t, out, locals);
    }
}

/// Collects every `Ident`-bound name reachable in `p` into `locals` — used
/// to recognise "this receiver was bound by a `Let` WITHIN this seed body"
/// (see `collect_seed_calls_expr`'s `ExprKind::Call` arm doc). Partial
/// coverage (`Ident`/`Tuple`/`Binding` — the common `let` shapes) is safe
/// to under-approximate: a MISSED binding just means the "local receiver"
/// exemption does not fire for it, staying MORE conservative, never less.
fn collect_pattern_names(p: &Pattern, locals: &mut HashSet<String>) {
    match p {
        Pattern::Ident { name, .. } => {
            locals.insert(name.clone());
        }
        Pattern::Tuple(elems, _) => {
            for e in elems {
                collect_pattern_names(e, locals);
            }
        }
        Pattern::Binding { name, inner, .. } => {
            locals.insert(name.clone());
            collect_pattern_names(inner, locals);
        }
        _ => {}
    }
}

fn collect_seed_calls_stmt(s: &Stmt, out: &mut Vec<SeedCall>, locals: &mut HashSet<String>) {
    match s {
        Stmt::Let(d) => {
            collect_seed_calls_expr(&d.value, out, locals);
            collect_pattern_names(&d.pattern, locals);
        }
        Stmt::Expr(e) => collect_seed_calls_expr(e, out, locals),
        Stmt::Assign { target, value, .. } => {
            collect_seed_calls_expr(target, out, locals);
            collect_seed_calls_expr(value, out, locals);
        }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs {
                collect_seed_calls_expr(e, out, locals);
            }
            for e in rhs {
                collect_seed_calls_expr(e, out, locals);
            }
        }
        Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
            if let Some(v) = value {
                collect_seed_calls_expr(v, out, locals);
            }
        }
        Stmt::Throw { value, .. } => collect_seed_calls_expr(value, out, locals),
        Stmt::Defer { body, .. } => collect_seed_calls_expr(body, out, locals),
        Stmt::ConsumeScope { binding, init, body, .. } => {
            // Приёмка интегратора 2026-08-06 (третий раунд): `spawn consume
            // shs = expr { body }` (D415 §4 move-capture — desugars to a
            // `ConsumeScope` wrapping the spawn body itself, measured live:
            // `nova-polaris/src/net/serve.nv`'s `spawn consume shs = s.
            // share() { .. write_response_keepalive(shs, resp) .. }`) binds
            // `binding` EVEN MORE safely-local than an ordinary `let` — an
            // explicit move guarantees single ownership by construction
            // (D415's whole point). Register it the SAME as a `Let`-bound
            // name so the free-fn `local_receiver` check (`collect_seed_
            // calls_expr`'s `ExprKind::Ident` arm) recognises it.
            locals.insert(binding.clone());
            collect_seed_calls_expr(init, out, locals);
            collect_seed_calls_block(body, out, locals);
        }
        Stmt::Const(_)
        | Stmt::ConsumeReceiver(_) | Stmt::Continue(_)
        | Stmt::AssertStatic { .. }
        | Stmt::Assume { .. }
        | Stmt::Apply { .. }
        | Stmt::Calc { .. }
        | Stmt::Reveal { .. } => {}
    }
}


struct SeedMethods<'a> {
    by_type: HashMap<(String, String), Vec<Span>>,
    unproven_dispatch: &'a HashSet<Span>,
    library: receiver::Library<'a>,
}

/// П.2 (Ф.8-НОВАЯ): for every call reached in ONE seed body, resolve its
/// target and gate it.
///
/// `resolved_callees` has NO entry for two measured, DIFFERENT reasons —
/// conflating them was this phase's first false-positive class (measured on
/// `nova check std/src`: 124 "no entry" calls, of which only 2 were a
/// genuine indirect closure call — the rest were plumbing gaps, not D446
/// §4's actual concern):
///  1. a compiler-builtin op with no `Item::Fn` at all (channel `send`/
///     `recv`/timer constructors — [`is_builtin_channel_or_timer_op`]);
///  2. an ordinary, unambiguous `Item::Fn` that this checker version simply
///     never wrote a `resolved_callees` entry for (measured: generic-
///     blanket primitive-receiver methods like `T@to_millis()`, and the
///     `__array::Elem.new(...)` slice-sugar constructor shape) — resolved
///     via `name_index`'s unique-name fallback.
/// Once BOTH fallbacks decline (no builtin match, and the name is either
/// unknown or ambiguous in `name_index`) the call is not judged here at all
/// (plan 279 П29: the flag that refused it as `E_FIBER_INDIRECT_CALL` is
/// gone; a functional value reached that way is judged by
/// [`check_exclusive`] by the row of its slot).
///
/// A call whose target DOES resolve (directly, or via the name fallback) is
/// gated by [`check_resolved_target`]: `Safe` passes silently; a tag that
/// is neither `Safe` nor `Undecided` is `E_FIBER_UNSAFE_CALL` with the
/// backward chain ([`render_chain`]) to the root cause.
fn check_one_seed(
    boundary: &'static str,
    calls: &[SeedCall],
    rc: &HashMap<ExprId, Span>,
    tags: &HashMap<Span, FnSafety>,
    fn_index: &HashMap<Span, &FnDecl>,
    name_index: &HashMap<String, Vec<Span>>,
    type_method_index: &SeedMethods<'_>,
    _own_param_names: &HashSet<String>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    let proven = receiver::proven_uses(calls, rc, tags, fn_index, &type_method_index.library);
    for call in calls {
        let direct = rc.get(&call.id).copied();
        // Fallback 1 — `(type, method)` generic-static-receiver shape
        // (`[]u8.new()`/`Vec[T].new()`): if EVERY candidate overload the
        // receiver+name key resolves to shares the SAME tag, the identity
        // ambiguity (which overload) doesn't matter — the SAFETY verdict is
        // unanimous, so resolve to the first candidate. If they disagree,
        // decline (stay conservative — matches the plain bare-name
        // fallback's "ambiguous → don't guess" stance, just one step less
        // strict since here "ambiguous" only bites when the VERDICT, not
        // merely the identity, is actually in question).
        let via_static_key = call.static_key.as_ref().and_then(|key| {
            let candidates = type_method_index.by_type.get(key)?;
            let first = *candidates.first()?;
            let first_tag = tags.get(&first).map(|fs| fs.tag);
            if candidates.iter().all(|c| tags.get(c).map(|fs| fs.tag) == first_tag) {
                Some(first)
            } else {
                None
            }
        });
        let resolved = direct.or(via_static_key).or_else(|| {
            let name = call.name.as_deref()?;
            if is_builtin_channel_or_timer_op(name) {
                return None; // handled below — whitelisted, not a fallback target.
            }
            match name_index.get(name)?.as_slice() {
                [only] => Some(*only),
                _ => None, // zero or ambiguous — decline, stay conservative.
            }
        });
        match resolved {
            Some(target) => {
                let local = (call.local_receiver && !type_method_index.unproven_dispatch.contains(&target))
                    || proven.contains(&call.id);
                check_resolved_target(boundary, call.site, target, local, tags, fn_index, errors);
            }
            // Plan 279 П29: a target this pass cannot resolve — a builtin
            // channel/timer op, a call of another compile unit, a genuinely
            // indirect callee (D446 §4) — is not judged here. The old
            // `NOVA_FIBER_INDIRECT=1` path refused the last two as
            // "not proven"; it rejected every call across the unit boundary
            // (`println` inside `spawn`; registry 221.1 No. 866) and is
            // gone. A FUNCTIONAL value reached through a parameter, a
            // field, a local, a pattern or a factory is judged where its
            // row is read: `check_exclusive` (D493).
            None => {}
        }
    }
}

fn check_resolved_target(
    boundary: &'static str,
    site: Span,
    target: Span,
    local_receiver: bool,
    tags: &HashMap<Span, FnSafety>,
    fn_index: &HashMap<Span, &FnDecl>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    // Приёмка интегратора 2026-08-06 (третий раунд) — the governing
    // principle, stated once here rather than as a pile of per-reason
    // special cases: the tag ITSELF already draws the right line.
    //
    //   `Tag::Unsafe`     — PROVEN unsafe: an actual unguarded touch
    //                       (`unguarded_mutation`), or a call chain that
    //                       transitively REACHES one (`calls_unsafe`).
    //                       Always enforced, flag or no flag — this is a
    //                       real, demonstrated race, not a limit of the
    //                       model.
    //   `Tag::Undecided`  — the MODEL'S limit, not a finding about the
    //                       code: `no_body`/`extern` (opaque FFI),
    //                       `fn_param_in_sig` (HOF wrapper — D446 §4's
    //                       "непрямые вызовы" territory, just reached by a
    //                       direct call to the wrapper), a generic fn whose
    //                       callee resolution hit a protocol-dispatch wall
    //                       (`calls_undecided`), `cross_module_callee`, or
    //                       (the `None`-tag branch below) a target this
    //                       compile unit never computed a tag for at all.
    //                       ALL of these say "cannot prove EITHER way", not
    //                       "proven unsafe" — gated behind `NOVA_FIBER_
    //                       INDIRECT`, the SAME bucket as an unresolved
    //                       indirect call (D446 §4), because they need the
    //                       SAME missing thing: a type-level safety marker
    //                       (or, for `cross_module_callee`, a cross-unit
    //                       channel) neither of which exists yet.
    //
    // `local_receiver`'s exemption (below) is a THIRD thing — not a gate
    // on an already-Unsafe/Undecided verdict, but proof the touch was
    // never actually unsafe in the first place (a fresh, non-escaping
    // receiver) — stays unconditional, flag-independent, same as before.
    match tags.get(&target) {
        // `local_receiver` — this call's receiver is a name bound by a
        // `Let` WITHIN this seed body (never captured). If the ENTIRE
        // reason `target` isn't `Safe` is its own DIRECT self-touch
        // (`unguarded_mutation` — reached its own `@`/mut-param, not a
        // further `calls_unsafe`/`calls_undecided` hop into something
        // else), that self-touch is happening on a receiver PROVABLY local
        // to this fiber — exactly as safe as this seed body mutating it
        // directly would be (Pass B's OWN "local mut accumulator is not a
        // touch" rule, `record_call_edge`'s twin fix, applied here at the
        // seed point where that fix could not reach). Measured live gap:
        // `Vec.resize`/`.push`/... on a freshly-`let`-bound local inside a
        // `spawn` body (`std/src/net/byte_surface_test.nv`) was blanket
        // `E_FIBER_UNSAFE_CALL` even though nothing here is shared at all.
        // Приёмка интегратора 2026-08-06 (третий раунд, финальная зачистка):
        // broadened from "only a DIRECT self-touch" to "any `Tag::Unsafe`
        // verdict" — measured live gap: `resp.header(..)` (`resp` fresh/
        // `let`-bound in the seed) calling `ServerResponse.header`, whose
        // OWN reason settles as `calls_unsafe` (NOT a direct touch — it
        // transitively reaches `HeaderMap.insert`'s self-touch on `resp`'s
        // OWN `@headers` field), was still rejected under the narrower
        // rule. Since the Ф.2 self/mut-param split (this same round) means
        // `Tag::Unsafe` is now NEVER produced by a mut-param touch (only by
        // a `@`/self-rooted one, `facts_to_intra`), every `Tag::Unsafe`
        // chain — direct or propagated — bottoms out in SOME receiver's
        // own field being mutated; when the OUTERMOST receiver at the seed
        // is provably fresh, that fresh object graph is what every nested
        // self-touch in the chain is reached through in the common case.
        // Accepted, undemonstrated residual risk: a callee that reaches an
        // UNRELATED shared object via a name OTHER than the traced
        // receiver (e.g. `resp.finalize()` internally touching an
        // unrelated global registry) would ALSO be silently exempted here
        // — no live instance of this shape has been measured; flagged
        // honestly in the report rather than solved (would need per-hop
        // receiver-provenance threading through the call graph — real
        // interprocedural work, out of this window's budget).
        Some(fs) if local_receiver && fs.tag == Tag::Unsafe => {}
        // Cross-compile-unit gap (Ф.1 report §6 point 3): this compile
        // unit never computed a tag for `target` at all — genuinely
        // "cannot prove either way", the Undecided family, gated the same.
        // Plan 279 П29: a target of ANOTHER compile unit, and a target whose
        // tag is `Undecided`, are not judged here. Both were refused only
        // under `NOVA_FIBER_INDIRECT=1` — a path that rejected every call
        // across the unit boundary (`println` inside `spawn`; registry
        // 221.1 No. 866) and is gone. What it caught on FUNCTIONAL values —
        // a closure reached through a parameter, a field, a local, a
        // pattern, a factory — is judged by `check_exclusive` (D493).
        None => {}
        Some(fs) if fs.tag == Tag::Undecided => {}
        Some(fs) if fs.tag != Tag::Safe => {
            let name = fn_index.get(&target).map(|fd| render_fn_name(fd)).unwrap_or_default();
            let chain = render_chain(target, tags, fn_index);
            errors.push(crate::diag::Diagnostic::new(
                format!(
                    "[E_FIBER_UNSAFE_CALL] call to `{name}` inside a `{boundary}` \
                     body — its M:N-safety tag is `{tag:?}`, not `Safe` (D446 Ф.8-\
                     НОВАЯ П.2: not proven ⇒ unsafe, by default — every fn/method \
                     gets a tag, an unrecognised shape is a REJECTION, not a silent \
                     pass). Cause: {reason}. Chain: {chain}. Under M:N scheduling \
                     this fiber may run concurrently with, or migrate across \
                     threads from, its parent/siblings — an unguarded mutation \
                     reached through this call is a data race. Fix: guard the \
                     touched state under a live lock (`consume g = x.lock()`), \
                     make its type `#share`-safe and structurally verified, or \
                     restructure so the call happens BEFORE `{boundary}` (its \
                     result captured `ro` into the fiber).",
                    name = name,
                    boundary = boundary,
                    tag = fs.tag,
                    reason = terminal_reason_text(chain_terminal_reason(target, tags)),
                    chain = chain,
                ),
                site,
            ));
        }
        Some(_) => {} // Safe — no diagnostic.
    }
}

/// Ш.7 (D446/plan Ф.8-НОВАЯ, "диагностика — обход назад"): follow `detail_
/// span` through `calls_unsafe`/`calls_undecided` links, one hop per link,
/// rendering `` `name` → `name` → … `` until a TERMINAL reason (anything
/// else — `unguarded_mutation`/`no_body`/`generic`/`extern`/`fn_param_in_
/// sig`/`cross_module_callee`) is reached. Capped at 32 hops as a defensive
/// guard against a malformed chain — the fixed-point construction in
/// [`run`] is acyclic along `calls_unsafe`/`calls_undecided` edges by
/// design (a `Fixed` fn's tag never changes once set, so a cycle purely
/// among candidates resolves to `Safe`+its own intra reason, never a
/// `calls_*` reason — see `run`'s own "Leftover" comment), so 32 is slack,
/// not a real ceiling.
fn render_chain(start: Span, tags: &HashMap<Span, FnSafety>, fn_index: &HashMap<Span, &FnDecl>) -> String {
    let mut hops: Vec<String> = Vec::new();
    let mut span = start;
    for _ in 0..32 {
        let name = fn_index.get(&span).map(|fd| render_fn_name(fd)).unwrap_or_else(|| "?".to_string());
        hops.push(format!("`{}`", name));
        match tags.get(&span) {
            Some(fs) if matches!(fs.reason, "calls_unsafe" | "calls_undecided") => match fs.detail_span {
                Some(next) => span = next,
                None => break,
            },
            _ => break,
        }
    }
    hops.join(" → ")
}

/// The reason at the END of `render_chain`'s walk (the terminal cause) —
/// walked separately (not threaded back out of `render_chain` as a return
/// value) to keep `render_chain`'s own signature focused on rendering.
fn chain_terminal_reason(start: Span, tags: &HashMap<Span, FnSafety>) -> &'static str {
    let mut span = start;
    for _ in 0..32 {
        match tags.get(&span) {
            Some(fs) if matches!(fs.reason, "calls_unsafe" | "calls_undecided") => match fs.detail_span {
                Some(next) => span = next,
                None => return fs.reason,
            },
            Some(fs) => return fs.reason,
            None => return "unknown",
        }
    }
    "unknown"
}

fn terminal_reason_text(reason: &str) -> &'static str {
    match reason {
        "unguarded_mutation" => "mutates reachable state with no live lock and no `#share`-verified type",
        receiver::VIEW_READ | receiver::COPY_VIEW_READ => "reads reachable storage without proof of immutability or a live lock",
        "unguarded_mut_param" => "mutates a `mut` PARAMETER (not `@`) with no live lock and no `#share`/`consume`-verified type — whether this specific argument is exclusively-owned isn't decidable from the signature alone",
        "no_body" => "bottoms out in an external (no-body) fn — nothing to prove from",
        "generic" => "bottoms out in a generic fn with no safety bound on its type parameter",
        "extern" => "bottoms out in an `extern`-declared fn",
        "fn_param_in_sig" => "bottoms out in a fn taking a function-typed parameter — its target is not statically closed",
        "cross_module_callee" => "bottoms out in a call whose target is outside this compile unit",
        "field_call_unresolved" => "bottoms out in a call through a struct field of function type — the concrete target is not statically known (D446 §4)",
        _ => "reason not recovered (defensive fallback — should not normally occur)",
    }
}

// ============================================================================
// Plan 238 Ф.3 (D446 §4/§5 амендмент, owner decision 2026-08-06): AUTOMATIC
// inference of a function-typed PARAMETER's safety REQUIREMENT, and exact
// enforcement at the point the argument is PASSED. Ф.1/Ф.2 built a total
// tag over ordinary functions/methods and enforced it at fiber-seeding
// points; this section is the missing per-PARAMETER axis: `fn_param_in_sig`
// (retracted above, `signature_undecided_reason`'s doc) used to blanket-gate
// EVERY function taking a closure, regardless of what it does with it, and
// left the actual risk (an unsafe closure crossing INTO a required
// parameter) invisible to the checker entirely — a silent hole matching
// exactly the owner's stated worry ("default without a marker is a big
// hole — a rare user will remember it").
//
// ── Inference (two rules, one fixed point) ─────────────────────────────
// 1. DIRECT: a function-typed parameter `p` of fn `F` is required if `F`'s
//    OWN body calls `p()` — a bare `Ident` call of `p`'s exact name —
//    anywhere reached SYNCHRONOUSLY inside a `spawn`/`detach`/`parallel
//    for` node in `F`'s body (any nesting depth, including through nested
//    closures literally written there — the SAME "in-fiber" extent
//    `check_seed_points`'s own seed-body walk already recognises,
//    `rp_walk_*` below mirrors `find_seeds_*`'s full `ExprKind` coverage).
//    `Blocking` is NOT a fiber boundary of its own (matches `find_seeds_
//    expr`'s existing stance — it schedules onto a blocking-safe thread
//    pool, it does not fork a fiber), so it does not flip the in-fiber
//    flag; it is walked through with whatever flag state it already had.
// 2. FORWARD: if `F`'s body passes ITS OWN parameter `p`, by bare name
//    UNCHANGED (no wrapping — same "visible by syntax alone" discipline
//    `compute_guarded_params`/`arg_root_safe` already use throughout this
//    file), as the argument at position `j` of a RESOLVED, LOCAL callee
//    `G`, and `G`'s OWN parameter `j` is (transitively) required, then `p`
//    is required too — this is the `middleware(f) → helper(g)` chain from
//    the owner's example: `helper`'s `g` is required by rule 1 (`helper`
//    calls `g()` directly inside its own `spawn`), `middleware`'s `f` is
//    required by rule 2 (forwarded, unchanged, into `helper`'s `g`).
// Both rules run together as ONE fixed point over `(fn Span, param index)`
// nodes — [`compute_required_params`] — mirroring [`run`]'s own tag
// fixed-point (same "propagate along a graph until nothing changes"
// shape, a DIFFERENT graph/axis: "does this parameter need a Safe
// closure", not "is this function itself Safe"). Default is safe in BOTH
// directions (П.2/П.3's own governing discipline, reapplied to a new
// axis): a parameter nothing marks required stays UNCHECKED (no new
// diagnostic, ever); a parameter the fixed point DOES mark required is
// checked at EVERY call site that passes it an argument, program-wide —
// no "marked once, forgotten" escape hatch.
//
// ── `#fiber_safe` — the ONLY case inference cannot reach ───────────────
// A `no_body`/`extern` fn's parameters have no visible body to infer
// FROM — rule 1 can never fire for them. `#fiber_safe` (parsed on ANY
// param, `parser/mod.rs`'s `parse_fiber_safe_attr`, mirrors `#cancel_safe`
// exactly) is the explicit escape hatch for exactly that boundary: "I
// (the FFI author) attest this parameter is invoked in a context that
// needs a Safe closure — trust me, the compiler cannot see why." Accepted
// as an ADDITIONAL, unconditional base case regardless of whether the fn
// has a body too (a strictly conservative no-op there — "requires more,
// never less").
//
// ── Enforcement — [`check_param_passing`] ──────────────────────────────
// Walks EVERY call site in the WHOLE module (not just seed bodies — the
// risk crystallises wherever the argument is PASSED, which need not be
// textually inside a spawn at all; the closure might not run until deep
// inside the callee, possibly nested fibers away). At a call whose target
// has a required parameter at position `j`, the argument is resolved to a
// closure LITERAL — directly, or through ONE hop of a same-function `let
// name = <closure literal>` binding (`resolve_arg_closure` — "captures
// visible" per the owner's own phrasing: a further-indirected value (a
// parameter, a field, a name from another function) is NOT traced, stays
// silently unchecked by THIS mechanism specifically — D446 §4's existing,
// separate indirect-call machinery is untouched and still covers a
// genuinely opaque argument reaching a seed point directly). The
// closure's OWN safety is computed the SAME way Ф.1 computes any
// function's tag ([`tag_from_facts_and_callees`], reusing `facts_to_intra`
// verbatim) — but over the CLOSURE's captures instead of a receiver: any
// captured name that is a `mut` PARAMETER *or* `mut`-LOCAL of the
// ENCLOSING function (`collect_capturable_mut` — unlike an ordinary
// function-local `mut` accumulator, which this file's Ф.1 doc already
// explains is NOT a touch because it never escapes one call, a variable
// CAPTURED into a closure that is then handed to a required parameter is
// escaping BY CONSTRUCTION — the whole reason it needed capturing) is
// treated as PROVEN-reachable state (`Touch.is_self` forced `true` post-
// walk, `closure_own_facts`) — the SAME confidence class Ф.2's `facts_to_
// intra` already reserves for a receiver's own `@` field, not the softer
// "cannot prove either way" class an ordinary `mut`-PARAMETER touch gets
// for a ROUTINE function (D446 §4 Ф.2's `unguarded_mut_param` — see
// `PROGRESS-p238-f2.md` §4's own distinction; capture is a different,
// harder-evidenced question than "is this one argument fresh").
// `Safe` closures pass silently; anything else is `E_FIBER_UNSAFE_ARG`,
// new code, unconditional (this is an EXACT check, not a
// conservative-by-necessity one — the argument's shape is
// syntactically known at the point of the diagnostic), carrying BOTH the
// "why does the PARAMETER require" chain ([`RequiredParams::render_chain`])
// and, when the closure's own unsafety is itself a further graph hop
// (`calls_unsafe`/`calls_undecided`), the existing `render_chain` for that
// too.
//
// ── What this inference cannot see a NAME for ─────────────────────────
// (Plan 279 П29: what is below is judged by the marker `Exclusive` where
// the value's slot is read, `check_exclusive`.) See `PROGRESS-p238-f3.md` §5 for the full, measured remainder — in
// summary, everything this inference structurally cannot see a NAME for:
// a call through a STRUCT FIELD of function type (`self.handler(..)` —
// `place_root`/`resolve_arg_closover` only ever look at bare `Ident`
// parameters and bare `Ident` call targets, never a field path), a
// multi-hop `mut []T` scratch buffer (`unguarded_mut_param`, unrelated to
// this axis entirely — a plain data buffer, not a closure), and a closure
// value reached through more than the ONE same-function `let`-hop
// `resolve_arg_closure` traces (a parameter re-forwarded as a bare
// argument IS covered — that is exactly rule 2 above — but a value
// stored in a COLLECTION, returned from ANOTHER function, or threaded
// through two or more `let`s is not).
// ============================================================================

/// Why `(fn Span, param index)` is required — enough to render the
/// backward "why does this parameter require a Safe closure" chain
/// ([`RequiredParams::render_chain`]), mirroring how [`FnSafety`]'s own
/// `detail_span` lets [`render_chain`] walk `calls_unsafe`/
/// `calls_undecided` links on the ORIGINAL (Ф.1/Ф.2) tag axis.
#[derive(Clone, Copy, Debug)]
enum ReqReason {
    /// Rule 1 — called directly, by bare name, inside a `spawn`/`detach`/
    /// `parallel for` node reached anywhere in the declaring fn's own body.
    DirectSeedCall,
    /// `#fiber_safe` explicit annotation on the parameter itself.
    ExplicitAttr,
    /// Rule 2 — this fn passes ITS OWN parameter, unchanged, as the
    /// argument at `(Span, usize)`'s parameter position, and THAT
    /// parameter is (transitively) required too.
    Forward(Span, usize),
}

/// Result of [`compute_required_params`] — which `(fn Span, param index)`
/// pairs require a `Safe` closure, and why (for chain rendering).
pub struct RequiredParams {
    reasons: HashMap<(Span, usize), ReqReason>,
}

impl RequiredParams {
    pub fn is_required(&self, span: Span, idx: usize) -> bool {
        self.reasons.contains_key(&(span, idx))
    }

    /// Ш.7-twin for the requirement axis (mirrors [`render_chain`]): walks
    /// `Forward` links from `start` to a terminal `DirectSeedCall`/
    /// `ExplicitAttr`, rendering `` `Fn`'s parameter `p` → … ``. Capped at
    /// 32 hops — same defensive slack as `render_chain` (the forward-edge
    /// graph this walks is acyclic by construction: a node's `reasons`
    /// entry, once set by the fixed point in `compute_required_params`, is
    /// never revisited/overwritten — `or_insert`/first-writer-wins).
    pub fn render_chain(&self, start: (Span, usize), fn_index: &HashMap<Span, &FnDecl>) -> String {
        let mut hops: Vec<String> = Vec::new();
        let mut cur = start;
        for _ in 0..32 {
            let pname = fn_index
                .get(&cur.0)
                .and_then(|fd| fd.params.get(cur.1))
                .map(|p| p.name.as_str())
                .unwrap_or("?");
            let fname = fn_index.get(&cur.0).map(|fd| render_fn_name(fd)).unwrap_or_default();
            hops.push(format!("`{}`'s parameter `{}`", fname, pname));
            match self.reasons.get(&cur) {
                Some(ReqReason::Forward(ns, ni)) => cur = (*ns, *ni),
                Some(ReqReason::DirectSeedCall) => {
                    hops.push("called directly inside a spawn/detach/parallel-for body".to_string());
                    break;
                }
                Some(ReqReason::ExplicitAttr) => {
                    hops.push("explicitly annotated `#fiber_safe`".to_string());
                    break;
                }
                None => break,
            }
        }
        hops.join(" → ")
    }
}

/// Per-fn scratch collected by [`rp_walk_expr`]/[`rp_walk_block`] — kept
/// separate from [`FnFacts`] (Ф.1/Ф.2's per-fn touch/edge facts) on
/// purpose: this is a DIFFERENT question ("which of MY OWN params get
/// called-in-fiber or forwarded"), computed by its OWN dedicated walk, not
/// bolted onto Pass B's already-large `pb_walk_expr` (keeps each walk's
/// job legible — same "one function, one job" precedent `compute_guarded_
/// params` (Pass A) already set alongside Pass B).
#[derive(Default)]
struct ReqFacts {
    /// Rule 1 hits — indices of THIS fn's own function-typed params
    /// called directly by name while `in_fiber`.
    direct: HashSet<usize>,
    /// Rule 2 hits — `(this fn's own param index, resolved local callee
    /// span, that callee's param index)` for every bare-name forward.
    forwards: Vec<(usize, Span, usize)>,
}

struct ReqCtx<'a> {
    param_index: &'a HashMap<&'a str, usize>,
    resolved_callees: &'a HashMap<ExprId, Span>,
    fn_index: &'a HashMap<Span, &'a FnDecl>,
}

/// П.4-twin: forwarding is checked at EVERY call, `in_fiber` or not — a
/// parameter forwarded from ordinary (non-fiber) code into a callee that
/// itself calls it in a fiber is exactly the `middleware`/`helper` chain
/// the owner's example names; only rule 1 (the DIRECT call) needs the
/// `in_fiber` flag.
fn rp_walk_block(b: &Block, ctx: &ReqCtx, in_fiber: bool, out: &mut ReqFacts) {
    for s in &b.stmts {
        rp_walk_stmt(s, ctx, in_fiber, out);
    }
    if let Some(t) = &b.trailing {
        rp_walk_expr(t, ctx, in_fiber, out);
    }
}

fn rp_walk_stmt(s: &Stmt, ctx: &ReqCtx, in_fiber: bool, out: &mut ReqFacts) {
    match s {
        Stmt::Let(d) => rp_walk_expr(&d.value, ctx, in_fiber, out),
        Stmt::Expr(e) => rp_walk_expr(e, ctx, in_fiber, out),
        Stmt::Assign { target, value, .. } => {
            rp_walk_expr(target, ctx, in_fiber, out);
            rp_walk_expr(value, ctx, in_fiber, out);
        }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs {
                rp_walk_expr(e, ctx, in_fiber, out);
            }
            for e in rhs {
                rp_walk_expr(e, ctx, in_fiber, out);
            }
        }
        Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
            if let Some(v) = value {
                rp_walk_expr(v, ctx, in_fiber, out);
            }
        }
        Stmt::Throw { value, .. } => rp_walk_expr(value, ctx, in_fiber, out),
        Stmt::Defer { body, .. } => rp_walk_expr(body, ctx, in_fiber, out),
        Stmt::ConsumeScope { init, body, .. } => {
            rp_walk_expr(init, ctx, in_fiber, out);
            rp_walk_block(body, ctx, in_fiber, out);
        }
        Stmt::Const(_)
        | Stmt::ConsumeReceiver(_) | Stmt::Continue(_)
        | Stmt::AssertStatic { .. }
        | Stmt::Assume { .. }
        | Stmt::Apply { .. }
        | Stmt::Calc { .. }
        | Stmt::Reveal { .. } => {}
    }
}

fn rp_walk_expr(e: &Expr, ctx: &ReqCtx, in_fiber: bool, out: &mut ReqFacts) {
    match &e.kind {
        ExprKind::Call { func, args, trailing } => {
            if in_fiber {
                if let ExprKind::Ident(name) = &func.kind {
                    if let Some(&idx) = ctx.param_index.get(name.as_str()) {
                        out.direct.insert(idx);
                    }
                }
            }
            // Rule 2 — regardless of `in_fiber` (see fn doc).
            if let Some(target) = ctx.resolved_callees.get(&e.id).copied() {
                if let Some(target_fd) = ctx.fn_index.get(&target) {
                    for (j, a) in args.iter().enumerate() {
                        if let ExprKind::Ident(name) = &a.expr().kind {
                            if let Some(&i) = ctx.param_index.get(name.as_str()) {
                                if target_fd.params.get(j).map(|p| is_func_type(&p.ty)).unwrap_or(false) {
                                    out.forwards.push((i, target, j));
                                }
                            }
                        }
                    }
                }
            }
            rp_walk_expr(func, ctx, in_fiber, out);
            for a in args {
                rp_walk_expr(a.expr(), ctx, in_fiber, out);
            }
            if let Some(t) = trailing {
                match t {
                    Trailing::Block(b) => rp_walk_block(b, ctx, in_fiber, out),
                    Trailing::LegacyBlockWithParams(tb) => rp_walk_block(&tb.body, ctx, in_fiber, out),
                    Trailing::Fn(sb) => match &sb.body {
                        FnBody::Block(b) => rp_walk_block(b, ctx, in_fiber, out),
                        FnBody::Expr(ex) => rp_walk_expr(ex, ctx, in_fiber, out),
                        FnBody::External => {}
                    },
                }
            }
        }
        ExprKind::Spawn(inner) => rp_walk_expr(inner, ctx, true, out),
        ExprKind::Detach(b) => rp_walk_block(b, ctx, true, out),
        // Not a fiber boundary of its own — see module doc/`find_seeds_expr`.
        ExprKind::Blocking(b) => rp_walk_block(b, ctx, in_fiber, out),
        ExprKind::ParallelFor { iter, body, .. } => {
            rp_walk_expr(iter, ctx, in_fiber, out);
            rp_walk_block(body, ctx, true, out);
        }
        ExprKind::Lambda { body, .. } => rp_walk_expr(body, ctx, in_fiber, out),
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(ex) => rp_walk_expr(ex, ctx, in_fiber, out),
            ClosureBody::Block(b) => rp_walk_block(b, ctx, in_fiber, out),
        },
        ExprKind::ClosureFull(sb) => match &sb.body {
            FnBody::Block(b) => rp_walk_block(b, ctx, in_fiber, out),
            FnBody::Expr(ex) => rp_walk_expr(ex, ctx, in_fiber, out),
            FnBody::External => {}
        },
        ExprKind::Block(b) => rp_walk_block(b, ctx, in_fiber, out),
        ExprKind::If { cond, then, else_ } => {
            rp_walk_expr(cond, ctx, in_fiber, out);
            rp_walk_block(then, ctx, in_fiber, out);
            match else_ {
                Some(ElseBranch::Block(b)) => rp_walk_block(b, ctx, in_fiber, out),
                Some(ElseBranch::If(e2)) => rp_walk_expr(e2, ctx, in_fiber, out),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            rp_walk_expr(scrutinee, ctx, in_fiber, out);
            if let Some(g) = guard {
                rp_walk_expr(g, ctx, in_fiber, out);
            }
            rp_walk_block(then, ctx, in_fiber, out);
            match else_ {
                Some(ElseBranch::Block(b)) => rp_walk_block(b, ctx, in_fiber, out),
                Some(ElseBranch::If(e2)) => rp_walk_expr(e2, ctx, in_fiber, out),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            rp_walk_expr(scrutinee, ctx, in_fiber, out);
            for a in arms {
                if let Some(g) = &a.guard {
                    rp_walk_expr(g, ctx, in_fiber, out);
                }
                match &a.body {
                    MatchArmBody::Expr(be) => rp_walk_expr(be, ctx, in_fiber, out),
                    MatchArmBody::Block(bb) => rp_walk_block(bb, ctx, in_fiber, out),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            rp_walk_expr(iter, ctx, in_fiber, out);
            rp_walk_block(body, ctx, in_fiber, out);
        }
        ExprKind::While { cond, body, .. } => {
            rp_walk_expr(cond, ctx, in_fiber, out);
            rp_walk_block(body, ctx, in_fiber, out);
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            rp_walk_expr(scrutinee, ctx, in_fiber, out);
            if let Some(g) = guard {
                rp_walk_expr(g, ctx, in_fiber, out);
            }
            rp_walk_block(body, ctx, in_fiber, out);
        }
        ExprKind::Loop { body, .. } => rp_walk_block(body, ctx, in_fiber, out),
        ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
            if let Some(c) = cancel {
                rp_walk_expr(c, ctx, in_fiber, out);
            }
            if let Some(dl) = deadline {
                rp_walk_expr(&dl.expr, ctx, in_fiber, out);
            }
            if let Some(oh) = on_timeout {
                rp_walk_expr(oh, ctx, in_fiber, out);
            }
            rp_walk_block(body, ctx, in_fiber, out);
        }
        ExprKind::With { bindings, body } => {
            for b in bindings {
                rp_walk_expr(&b.handler, ctx, in_fiber, out);
            }
            rp_walk_block(body, ctx, in_fiber, out);
        }
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => {
            rp_walk_block(body, ctx, in_fiber, out)
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) | ExprKind::RefArg(inner) => {
            rp_walk_expr(inner, ctx, in_fiber, out)
        }
        ExprKind::Coalesce(a, b) => {
            rp_walk_expr(a, ctx, in_fiber, out);
            rp_walk_expr(b, ctx, in_fiber, out);
        }
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => rp_walk_expr(inner, ctx, in_fiber, out),
        ExprKind::Binary { left, right, .. } => {
            rp_walk_expr(left, ctx, in_fiber, out);
            rp_walk_expr(right, ctx, in_fiber, out);
        }
        ExprKind::Unary { operand, .. } => rp_walk_expr(operand, ctx, in_fiber, out),
        ExprKind::Member { obj, .. } => rp_walk_expr(obj, ctx, in_fiber, out),
        ExprKind::Index { obj, index } => {
            rp_walk_expr(obj, ctx, in_fiber, out);
            rp_walk_expr(index, ctx, in_fiber, out);
        }
        ExprKind::TupleLit(elems) => {
            for el in elems {
                rp_walk_expr(el, ctx, in_fiber, out);
            }
        }
        ExprKind::TurboFish { base, .. } => rp_walk_expr(base, ctx, in_fiber, out),
        _ => {}
    }
}

/// Entry point: computes [`RequiredParams`] for every function-typed
/// parameter in `module`. Called ONCE per compile unit, alongside [`run`]
/// (same `resolved_callees` input, same one-module-at-a-time scope — see
/// [`run`]'s own module doc on the cross-module boundary; forwarding
/// through a call whose target is OUTSIDE this module's own `fn_index` is
/// simply invisible here, same conservative "cannot see past the
/// boundary" limit Ф.1 already documents).
pub fn compute_required_params(module: &Module, resolved_callees: &HashMap<ExprId, Span>) -> RequiredParams {
    let fn_index = build_fn_index(module);
    let mut reasons: HashMap<(Span, usize), ReqReason> = HashMap::new();
    let mut forward_edges: Vec<((Span, usize), (Span, usize))> = Vec::new();

    for (&span, fd) in &fn_index {
        for (i, p) in fd.params.iter().enumerate() {
            if p.fiber_safe_attr && is_func_type(&p.ty) {
                reasons.entry((span, i)).or_insert(ReqReason::ExplicitAttr);
            }
        }
        if fd.params.is_empty() {
            continue;
        }
        let param_index: HashMap<&str, usize> = fd
            .params
            .iter()
            .enumerate()
            .filter(|(_, p)| is_func_type(&p.ty))
            .map(|(i, p)| (p.name.as_str(), i))
            .collect();
        if param_index.is_empty() {
            continue;
        }
        let ctx = ReqCtx { param_index: &param_index, resolved_callees, fn_index: &fn_index };
        let mut facts = ReqFacts::default();
        match &fd.body {
            FnBody::Block(b) => rp_walk_block(b, &ctx, false, &mut facts),
            FnBody::Expr(e) => rp_walk_expr(e, &ctx, false, &mut facts),
            FnBody::External => {}
        }
        for idx in facts.direct {
            reasons.entry((span, idx)).or_insert(ReqReason::DirectSeedCall);
        }
        for (i, target, j) in facts.forwards {
            forward_edges.push(((span, i), (target, j)));
        }
    }

    // Fixed point — propagate required-ness backward along forward edges
    // until nothing changes (finite node set, monotone growth, mirrors
    // `run`'s own dataflow loop shape).
    let mut changed = true;
    while changed {
        changed = false;
        for &(src, dst) in &forward_edges {
            if !reasons.contains_key(&src) && reasons.contains_key(&dst) {
                reasons.insert(src, ReqReason::Forward(dst.0, dst.1));
                changed = true;
            }
        }
    }

    RequiredParams { reasons }
}

/// Shared by [`run`]'s own fixed point (conceptually — NOT refactored to
/// call this, to avoid touching `run`'s already-accepted, tested loop for
/// an unrelated change) and by [`closure_own_facts`]'s tag computation
/// below: given `facts` and the ALREADY-SETTLED `tags` map, resolve the
/// `Intra::CandidateSafe` case by taking the worst tag among `facts.local_
/// callees`. A closure literal is never itself a fixed-point PARTICIPANT
/// (it has no `Item::Fn` span, cannot be waited on by anything) — its own
/// `local_callees` are ordinary, already-settled `Item::Fn`s by the time
/// [`check_param_passing`] runs (after `run` completes), so no iteration
/// is needed here, a single pass over `facts.local_callees` suffices.
fn tag_from_facts_and_callees(
    facts: &FnFacts,
    tags: &HashMap<Span, FnSafety>,
) -> FnSafety {
    match facts_to_intra(facts) {
        Intra::Fixed(fs) => fs,
        Intra::CandidateSafe(reason) => {
            let mut worst = Tag::Safe;
            let mut worst_detail: Option<(&'static str, Span)> = None;
            for edge in &facts.local_callees {
                let c = &edge.target;
                if tags.get(c).is_some_and(|fs| edge.proves_use(fs)) { continue; }
                // A callee this compile unit never tagged at all (should
                // not normally happen for a LOCAL `fn_index` member — `run`
                // tags every one — defensive only) is treated the same
                // conservative way as a genuine cross-module gap.
                let ctag = tags.get(c).map(|fs| fs.tag).unwrap_or(Tag::Undecided);
                if ctag.rank() > worst.rank() {
                    worst = ctag;
                    let r = if ctag == Tag::Unsafe { "calls_unsafe" } else { "calls_undecided" };
                    worst_detail = Some((r, *c));
                }
            }
            match worst {
                Tag::Safe => FnSafety { tag: Tag::Safe, reason, detail_span: None },
                _ => {
                    let (r, callee_span) = worst_detail.unwrap();
                    FnSafety { tag: worst, reason: r, detail_span: Some(callee_span) }
                }
            }
        }
    }
}

/// Collects, for `fd`, the set of names a closure literal defined INSIDE
/// `fd`'s body could capture and, if mutated, escape THIS one call: `mut`
/// parameters (as Ф.1/Ф.2 already track) PLUS `mut`-LOCAL `let` bindings
/// (which Ф.1/Ф.2 deliberately treat as "not a touch" for an ORDINARY
/// function — module doc's "purely local mut accumulators never escape
/// one call" — but a closure specifically CAPTURING one, then handed
/// onward to a required parameter, is the exact escape that reasoning
/// exempts elsewhere). Does NOT descend into a NESTED closure literal's
/// own body — that closure's own locals are a separate scope, not
/// capturable by another closure. Best-effort, flat (not block-scope-
/// precise — a shadowed name in an inner block is over-approximated as
/// "still capturable", the safe direction, same precedent as `collect_
/// pattern_names`'s own doc).
fn collect_capturable_mut(fd: &FnDecl, resolved_types: &HashMap<ExprId, super::ResolvedType>) -> (HashSet<String>, HashMap<String, TypeRef>) {
    let mut names: HashSet<String> = fd.params.iter().filter(|p| p.is_mut).map(|p| p.name.clone()).collect();
    let mut types: HashMap<String, TypeRef> = fd.params.iter().map(|p| (p.name.clone(), p.ty.clone())).collect();
    match &fd.body {
        FnBody::Block(b) => ccm_walk_block(b, &mut names, &mut types, resolved_types),
        FnBody::Expr(e) => ccm_walk_expr(e, &mut names, &mut types, resolved_types),
        FnBody::External => {}
    }
    (names, types)
}

fn ccm_note_let(d: &crate::ast::LetDecl, names: &mut HashSet<String>, types: &mut HashMap<String, TypeRef>, resolved_types: &HashMap<ExprId, super::ResolvedType>) {
    if d.mutable {
        if let Pattern::Ident { name, .. } = &d.pattern {
            names.insert(name.clone());
            if let Some(t) = &d.ty {
                types.insert(name.clone(), t.clone());
            } else if let Some(named) = resolved_type_named_ref(resolved_types.get(&d.value.id)) {
                // Приёмка Ф.3 (измеренный ложняк, `PROGRESS-p238-f3.md` §5):
                // idiomatic Nova almost never writes `mut x T = expr` with an
                // EXPLICIT annotation — the type is inferred from the RHS
                // (`mut counter = AtomicInt.new(0)`). Without this, EVERY
                // untyped `mut` local was invisible to `touch_share_ok`'s type
                // lookup (`ctx.param_types.get(name)` → `None` → NOT share-ok
                // → forced `Tag::Unsafe`) even when its inferred type is
                // `#share`-verified — measured live gap:
                // `standalone/mut_capture_transitive_atomic_control_test.nv`'s
                // OWN control case (a closure closing over `mut counter =
                // AtomicInt.new(0)`, passed BY VALUE into a spawn-invoking
                // parameter — the exact legal shape the fixture's own name
                // promises) went from silently-legal to a false `E_FIBER_
                // UNSAFE_ARG` before this fix. Sourced from the SAME checker
                // channel `resolved_callees` already is (§0/196) —
                // `resolved_types_buf`, keyed by the `let`'s OWN value
                // expression id (`d.value.id`), not a re-derive.
                types.insert(name.clone(), named);
            }
        }
    }
}

/// Extracts a synthetic `TypeRef::Named{path: [name], ..}` from a resolved
/// type's `Named` variant (peeling `Readonly`, mirroring `peel_view`) — the
/// SAME synthetic-carrier shape [`touch_share_ok`] already builds for
/// `PlaceRoot::SelfBare`. `None` for every other `ResolvedType` shape
/// (scalars, generics, ...) — those either need no `#share` check (`is_mut_
/// alias_safe`'s own primitive handling) or are genuinely out of reach here;
/// declining is the safe direction (falls back to the pre-existing
/// "type unknown ⇒ not share-ok" default, never a false Safe).
fn resolved_type_named_ref(rt: Option<&super::ResolvedType>) -> Option<TypeRef> {
    match rt? {
        super::ResolvedType::Readonly(inner) => resolved_type_named_ref(Some(inner)),
        super::ResolvedType::Named { name, .. } => {
            Some(TypeRef::Named { path: vec![name.clone()], generics: vec![], span: Span::default() })
        }
        _ => None,
    }
}

fn ccm_walk_block(b: &Block, names: &mut HashSet<String>, types: &mut HashMap<String, TypeRef>, resolved_types: &HashMap<ExprId, super::ResolvedType>) {
    for s in &b.stmts {
        ccm_walk_stmt(s, names, types, resolved_types);
    }
    if let Some(t) = &b.trailing {
        ccm_walk_expr(t, names, types, resolved_types);
    }
}

fn ccm_walk_stmt(s: &Stmt, names: &mut HashSet<String>, types: &mut HashMap<String, TypeRef>, resolved_types: &HashMap<ExprId, super::ResolvedType>) {
    match s {
        Stmt::Let(d) => {
            ccm_walk_expr(&d.value, names, types, resolved_types);
            ccm_note_let(d, names, types, resolved_types);
        }
        Stmt::Expr(e) => ccm_walk_expr(e, names, types, resolved_types),
        Stmt::Assign { target, value, .. } => {
            ccm_walk_expr(target, names, types, resolved_types);
            ccm_walk_expr(value, names, types, resolved_types);
        }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs {
                ccm_walk_expr(e, names, types, resolved_types);
            }
            for e in rhs {
                ccm_walk_expr(e, names, types, resolved_types);
            }
        }
        Stmt::Defer { body, .. } => ccm_walk_expr(body, names, types, resolved_types),
        Stmt::ConsumeScope { init, body, .. } => {
            ccm_walk_expr(init, names, types, resolved_types);
            ccm_walk_block(body, names, types, resolved_types);
        }
        _ => {}
    }
}

/// Only descends into constructs that share `fd`'s OWN lexical scope
/// (control flow); a closure literal's body is its own scope, deliberately
/// NOT walked (see [`collect_capturable_mut`]'s doc).
fn ccm_walk_expr(e: &Expr, names: &mut HashSet<String>, types: &mut HashMap<String, TypeRef>, resolved_types: &HashMap<ExprId, super::ResolvedType>) {
    match &e.kind {
        ExprKind::Block(b) => ccm_walk_block(b, names, types, resolved_types),
        ExprKind::If { cond, then, else_ } => {
            ccm_walk_expr(cond, names, types, resolved_types);
            ccm_walk_block(then, names, types, resolved_types);
            match else_ {
                Some(ElseBranch::Block(b)) => ccm_walk_block(b, names, types, resolved_types),
                Some(ElseBranch::If(e2)) => ccm_walk_expr(e2, names, types, resolved_types),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, then, else_, .. } => {
            ccm_walk_expr(scrutinee, names, types, resolved_types);
            ccm_walk_block(then, names, types, resolved_types);
            match else_ {
                Some(ElseBranch::Block(b)) => ccm_walk_block(b, names, types, resolved_types),
                Some(ElseBranch::If(e2)) => ccm_walk_expr(e2, names, types, resolved_types),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            ccm_walk_expr(scrutinee, names, types, resolved_types);
            for a in arms {
                match &a.body {
                    MatchArmBody::Expr(be) => ccm_walk_expr(be, names, types, resolved_types),
                    MatchArmBody::Block(bb) => ccm_walk_block(bb, names, types, resolved_types),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            ccm_walk_expr(iter, names, types, resolved_types);
            ccm_walk_block(body, names, types, resolved_types);
        }
        ExprKind::While { cond, body, .. } => {
            ccm_walk_expr(cond, names, types, resolved_types);
            ccm_walk_block(body, names, types, resolved_types);
        }
        ExprKind::WhileLet { scrutinee, body, .. } => {
            ccm_walk_expr(scrutinee, names, types, resolved_types);
            ccm_walk_block(body, names, types, resolved_types);
        }
        ExprKind::Loop { body, .. } => ccm_walk_block(body, names, types, resolved_types),
        ExprKind::Supervised { body, .. } => ccm_walk_block(body, names, types, resolved_types),
        ExprKind::Spawn(inner) => ccm_walk_expr(inner, names, types, resolved_types),
        ExprKind::Detach(b) | ExprKind::Blocking(b) => ccm_walk_block(b, names, types, resolved_types),
        ExprKind::ParallelFor { body, .. } => ccm_walk_block(body, names, types, resolved_types),
        ExprKind::With { body, .. } => ccm_walk_block(body, names, types, resolved_types),
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => ccm_walk_block(body, names, types, resolved_types),
        ExprKind::Try(inner) | ExprKind::Bang(inner) | ExprKind::RefArg(inner) => {
            ccm_walk_expr(inner, names, types, resolved_types)
        }
        _ => {}
        // Deliberately NOT recursed into: `Call` args (a `let` cannot
        // appear there), `Lambda`/`ClosureLight`/`ClosureFull` bodies (a
        // separate scope, see fn doc). Everything else (`Binary`/`Member`/
        // `Index`/...) cannot syntactically CONTAIN a `Stmt::Let` either —
        // only block-bearing constructs can.
    }
}

/// Collects `name -> &closure literal` for every same-function, top-level-
/// visible `let name = <closure literal>` binding in `fd`'s body — the ONE
/// hop [`resolve_arg_closure`] traces for a bare-`Ident` argument. Flat,
/// first-wins-per-name-is-irrelevant (later binding overwrites — `insert`
/// unconditionally, matches "most recent physical `let` for this name" as
/// the natural reading of a shadowing rebind). Same scope-imprecision
/// trade-off as [`collect_capturable_mut`] — documented there.
fn collect_closure_lets<'e>(fd: &'e FnDecl, out: &mut HashMap<String, &'e Expr>) {
    match &fd.body {
        FnBody::Block(b) => ccl_walk_block(b, out),
        FnBody::Expr(e) => ccl_walk_expr(e, out),
        FnBody::External => {}
    }
}

fn ccl_walk_block<'e>(b: &'e Block, out: &mut HashMap<String, &'e Expr>) {
    for s in &b.stmts {
        ccl_walk_stmt(s, out);
    }
    if let Some(t) = &b.trailing {
        ccl_walk_expr(t, out);
    }
}

fn ccl_walk_stmt<'e>(s: &'e Stmt, out: &mut HashMap<String, &'e Expr>) {
    match s {
        Stmt::Let(d) => {
            if is_closure_literal(&d.value) {
                if let Pattern::Ident { name, .. } = &d.pattern {
                    out.insert(name.clone(), &d.value);
                }
            }
            ccl_walk_expr(&d.value, out);
        }
        Stmt::Expr(e) => ccl_walk_expr(e, out),
        Stmt::Defer { body, .. } => ccl_walk_expr(body, out),
        Stmt::ConsumeScope { init, body, .. } => {
            ccl_walk_expr(init, out);
            ccl_walk_block(body, out);
        }
        _ => {}
    }
}

fn ccl_walk_expr<'e>(e: &'e Expr, out: &mut HashMap<String, &'e Expr>) {
    match &e.kind {
        ExprKind::Block(b) => ccl_walk_block(b, out),
        ExprKind::If { cond, then, else_ } => {
            ccl_walk_expr(cond, out);
            ccl_walk_block(then, out);
            match else_ {
                Some(ElseBranch::Block(b)) => ccl_walk_block(b, out),
                Some(ElseBranch::If(e2)) => ccl_walk_expr(e2, out),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            ccl_walk_expr(scrutinee, out);
            for a in arms {
                match &a.body {
                    MatchArmBody::Expr(be) => ccl_walk_expr(be, out),
                    MatchArmBody::Block(bb) => ccl_walk_block(bb, out),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            ccl_walk_expr(iter, out);
            ccl_walk_block(body, out);
        }
        ExprKind::While { cond, body, .. } => {
            ccl_walk_expr(cond, out);
            ccl_walk_block(body, out);
        }
        ExprKind::Loop { body, .. } => ccl_walk_block(body, out),
        ExprKind::Supervised { body, .. } => ccl_walk_block(body, out),
        ExprKind::Spawn(inner) => ccl_walk_expr(inner, out),
        ExprKind::Detach(b) | ExprKind::Blocking(b) => ccl_walk_block(b, out),
        ExprKind::ParallelFor { body, .. } => ccl_walk_block(body, out),
        _ => {}
    }
}

/// "Captures visible" at the call site: `arg` IS a closure literal
/// directly, or a bare `Ident` resolving to a same-function `let name =
/// <closure literal>` seen anywhere earlier/later in `fd`'s own body
/// (`closure_lets`). Anything else (a parameter, a field access, a value
/// forwarded through 2+ hops) declines — `None` — leaving it to the
/// pre-existing, separate indirect-call machinery if it is ALSO reached
/// directly at a seed point.
fn resolve_arg_closure<'e>(arg: &'e Expr, closure_lets: &HashMap<String, &'e Expr>) -> Option<&'e Expr> {
    if is_closure_literal(arg) {
        return Some(arg);
    }
    if let ExprKind::Ident(name) = &arg.kind {
        return closure_lets.get(name).copied();
    }
    None
}

/// Computes a closure literal's OWN [`FnSafety`], as it would be evaluated
/// AT the call site passing it into a required parameter. `ctx.mut_params`
/// must already be the CAPTURABLE set ([`collect_capturable_mut`]'s
/// output), not the ordinary per-fn `mut_params` Ф.1/Ф.2 use — see this
/// section's module doc for why a captured touch is the PROVEN class, not
/// the softer `unguarded_mut_param` one. `sig` is `None` for a bare
/// closure literal, `Some` for the trailing-closure-full sugar shape
/// (`FnSigBody`) — [`check_param_passing`]'s two call shapes.
fn closure_own_facts(
    closure_body: ClosureRef,
    ctx: &PassBCtx,
    tags: &HashMap<Span, FnSafety>,
) -> FnSafety {
    let mut facts = FnFacts::default();
    match closure_body {
        ClosureRef::Literal(e) => pb_walk_closure_body(e, ctx, Vec::new(), &mut facts),
        ClosureRef::Sig(sb) => pb_walk_fn_sig_body(sb, ctx, &mut Vec::new(), &mut facts),
    }
    // Приёмка Ф.3 — see module doc: ANY touch reached inside a closure
    // being passed to a required parameter is rooted at either `@` (already
    // `is_self == true`) or a name from `ctx.mut_params` (the CAPTURABLE
    // set here, not an ordinary fn's own `mut` param) — both are the
    // PROVEN-escaping class for a value being handed across a boundary by
    // construction of being captured, so every touch is forced into that
    // class uniformly rather than relying on `place_root`'s ordinary
    // self-vs-param distinction (which encodes a DIFFERENT, softer
    // question for a routine function's OWN `mut` parameter).
    for t in facts.touches.iter_mut() {
        t.is_self = true;
    }
    tag_from_facts_and_callees(&facts, tags)
}

enum ClosureRef<'e> {
    Literal(&'e Expr),
    Sig(&'e FnSigBody),
}

/// Ф.3 entry point: walk EVERY call site in the WHOLE module (module doc —
/// the risk crystallises at the PASSING site, not necessarily inside a
/// fiber-seed construct at all) checking arguments passed into a required
/// parameter position. Mirrors [`check_seed_points`]'s per-`Item::Fn`/
/// `Item::Test` outer loop and full-tree inner walk shape, adapted: no
/// seed-specific collection step, every `Call` anywhere is a candidate.
pub(super) fn check_param_passing(
    module: &Module,
    checker: &super::TypeCheckCtx,
    resolved_types: &HashMap<ExprId, super::ResolvedType>,
    tags: &HashMap<Span, FnSafety>,
    required: &RequiredParams,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    let resolved_callees = &*checker.resolved_callees.borrow();
    if required.reasons.is_empty() {
        return;
    }
    let fn_index = build_fn_index(module);
    let type_decls = build_type_decls(module);
    let guarded_params = compute_guarded_params(module);
    let library = receiver::Library::new(module, &fn_index, resolved_callees);

    let check_fn_body = |fd: &FnDecl, errors: &mut Vec<crate::diag::Diagnostic>| {
        let receiver_type = fd.receiver.as_ref().map(|r| r.type_name.as_str());
        let (mut_params, param_types) = collect_capturable_mut(fd, resolved_types);
        let mut closure_lets: HashMap<String, &Expr> = HashMap::new();
        collect_closure_lets(fd, &mut closure_lets);
        let ctx = PassBCtx {
            library: &library,
            vector_reader: receiver::vector_reader(fd, module),
            // The body under examination here is a callback, not the method's
            // own forwarding body.
            forwards_owned_slots: false,
            integer_receiver: integer_receiver(fd, checker),
            resolved_callees,
            fn_index: &fn_index,
            guarded_params: &guarded_params,
            type_decls: &type_decls,
            receiver_type,
            mut_params: &mut_params,
            param_types: &param_types,
        };
        match &fd.body {
            FnBody::Block(b) => cpp_walk_block(b, &ctx, &closure_lets, tags, required, &fn_index, errors),
            FnBody::Expr(e) => cpp_walk_expr(e, &ctx, &closure_lets, tags, required, &fn_index, errors),
            FnBody::External => {}
        }
    };

    for item in &module.items {
        match item {
            Item::Fn(fd) => check_fn_body(fd, errors),
            Item::Test(td) => {
                // Synthesize a receiverless, paramless `FnDecl`-shaped walk
                // by reusing the block walker directly — a `test` body has
                // no params of its own to capture-check FOR, but its
                // top-level `mut let`s are still capturable by a closure
                // literal defined inside it, same as any fn body.
                let mut mut_params: HashSet<String> = HashSet::new();
                let mut param_types: HashMap<String, TypeRef> = HashMap::new();
                ccm_walk_block(&td.body, &mut mut_params, &mut param_types, resolved_types);
                let mut closure_lets: HashMap<String, &Expr> = HashMap::new();
                ccl_walk_block(&td.body, &mut closure_lets);
                let ctx = PassBCtx {
                    library: &library,
                    vector_reader: false,
                    forwards_owned_slots: false,
                    integer_receiver: false,
                    resolved_callees,
                    fn_index: &fn_index,
                    guarded_params: &guarded_params,
                    type_decls: &type_decls,
                    receiver_type: None,
                    mut_params: &mut_params,
                    param_types: &param_types,
                };
                cpp_walk_block(&td.body, &ctx, &closure_lets, tags, required, &fn_index, errors);
            }
            _ => {}
        }
    }
}

fn cpp_walk_block(
    b: &Block,
    ctx: &PassBCtx,
    closure_lets: &HashMap<String, &Expr>,
    tags: &HashMap<Span, FnSafety>,
    required: &RequiredParams,
    fn_index: &HashMap<Span, &FnDecl>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    for s in &b.stmts {
        cpp_walk_stmt(s, ctx, closure_lets, tags, required, fn_index, errors);
    }
    if let Some(t) = &b.trailing {
        cpp_walk_expr(t, ctx, closure_lets, tags, required, fn_index, errors);
    }
}

fn cpp_walk_stmt(
    s: &Stmt,
    ctx: &PassBCtx,
    closure_lets: &HashMap<String, &Expr>,
    tags: &HashMap<Span, FnSafety>,
    required: &RequiredParams,
    fn_index: &HashMap<Span, &FnDecl>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    match s {
        Stmt::Let(d) => cpp_walk_expr(&d.value, ctx, closure_lets, tags, required, fn_index, errors),
        Stmt::Expr(e) => cpp_walk_expr(e, ctx, closure_lets, tags, required, fn_index, errors),
        Stmt::Assign { target, value, .. } => {
            cpp_walk_expr(target, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_expr(value, ctx, closure_lets, tags, required, fn_index, errors);
        }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs {
                cpp_walk_expr(e, ctx, closure_lets, tags, required, fn_index, errors);
            }
            for e in rhs {
                cpp_walk_expr(e, ctx, closure_lets, tags, required, fn_index, errors);
            }
        }
        Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
            if let Some(v) = value {
                cpp_walk_expr(v, ctx, closure_lets, tags, required, fn_index, errors);
            }
        }
        Stmt::Throw { value, .. } => cpp_walk_expr(value, ctx, closure_lets, tags, required, fn_index, errors),
        Stmt::Defer { body, .. } => cpp_walk_expr(body, ctx, closure_lets, tags, required, fn_index, errors),
        Stmt::ConsumeScope { init, body, .. } => {
            cpp_walk_expr(init, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors);
        }
        Stmt::Const(_)
        | Stmt::ConsumeReceiver(_) | Stmt::Continue(_)
        | Stmt::AssertStatic { .. }
        | Stmt::Assume { .. }
        | Stmt::Apply { .. }
        | Stmt::Calc { .. }
        | Stmt::Reveal { .. } => {}
    }
}

fn cpp_walk_expr(
    e: &Expr,
    ctx: &PassBCtx,
    closure_lets: &HashMap<String, &Expr>,
    tags: &HashMap<Span, FnSafety>,
    required: &RequiredParams,
    fn_index: &HashMap<Span, &FnDecl>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    if let ExprKind::Call { func, args, trailing } = &e.kind {
        cpp_check_call(e, args, trailing, ctx, closure_lets, tags, required, fn_index, errors);
        cpp_walk_expr(func, ctx, closure_lets, tags, required, fn_index, errors);
        for a in args {
            cpp_walk_expr(a.expr(), ctx, closure_lets, tags, required, fn_index, errors);
        }
        if let Some(t) = trailing {
            match t {
                Trailing::Block(b) => cpp_walk_block(b, ctx, closure_lets, tags, required, fn_index, errors),
                Trailing::LegacyBlockWithParams(tb) => {
                    cpp_walk_block(&tb.body, ctx, closure_lets, tags, required, fn_index, errors)
                }
                Trailing::Fn(sb) => match &sb.body {
                    FnBody::Block(b) => cpp_walk_block(b, ctx, closure_lets, tags, required, fn_index, errors),
                    FnBody::Expr(ex) => cpp_walk_expr(ex, ctx, closure_lets, tags, required, fn_index, errors),
                    FnBody::External => {}
                },
            }
        }
        return;
    }
    match &e.kind {
        ExprKind::Lambda { body, .. } => cpp_walk_expr(body, ctx, closure_lets, tags, required, fn_index, errors),
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(ex) => cpp_walk_expr(ex, ctx, closure_lets, tags, required, fn_index, errors),
            ClosureBody::Block(b) => cpp_walk_block(b, ctx, closure_lets, tags, required, fn_index, errors),
        },
        ExprKind::ClosureFull(sb) => match &sb.body {
            FnBody::Block(b) => cpp_walk_block(b, ctx, closure_lets, tags, required, fn_index, errors),
            FnBody::Expr(ex) => cpp_walk_expr(ex, ctx, closure_lets, tags, required, fn_index, errors),
            FnBody::External => {}
        },
        ExprKind::Spawn(inner) => cpp_walk_expr(inner, ctx, closure_lets, tags, required, fn_index, errors),
        ExprKind::Detach(b) | ExprKind::Blocking(b) => {
            cpp_walk_block(b, ctx, closure_lets, tags, required, fn_index, errors)
        }
        ExprKind::ParallelFor { iter, body, .. } => {
            cpp_walk_expr(iter, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::Block(b) => cpp_walk_block(b, ctx, closure_lets, tags, required, fn_index, errors),
        ExprKind::If { cond, then, else_ } => {
            cpp_walk_expr(cond, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_block(then, ctx, closure_lets, tags, required, fn_index, errors);
            match else_ {
                Some(ElseBranch::Block(b)) => cpp_walk_block(b, ctx, closure_lets, tags, required, fn_index, errors),
                Some(ElseBranch::If(e2)) => cpp_walk_expr(e2, ctx, closure_lets, tags, required, fn_index, errors),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            cpp_walk_expr(scrutinee, ctx, closure_lets, tags, required, fn_index, errors);
            if let Some(g) = guard {
                cpp_walk_expr(g, ctx, closure_lets, tags, required, fn_index, errors);
            }
            cpp_walk_block(then, ctx, closure_lets, tags, required, fn_index, errors);
            match else_ {
                Some(ElseBranch::Block(b)) => cpp_walk_block(b, ctx, closure_lets, tags, required, fn_index, errors),
                Some(ElseBranch::If(e2)) => cpp_walk_expr(e2, ctx, closure_lets, tags, required, fn_index, errors),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            cpp_walk_expr(scrutinee, ctx, closure_lets, tags, required, fn_index, errors);
            for a in arms {
                if let Some(g) = &a.guard {
                    cpp_walk_expr(g, ctx, closure_lets, tags, required, fn_index, errors);
                }
                match &a.body {
                    MatchArmBody::Expr(be) => cpp_walk_expr(be, ctx, closure_lets, tags, required, fn_index, errors),
                    MatchArmBody::Block(bb) => cpp_walk_block(bb, ctx, closure_lets, tags, required, fn_index, errors),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            cpp_walk_expr(iter, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::While { cond, body, .. } => {
            cpp_walk_expr(cond, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            cpp_walk_expr(scrutinee, ctx, closure_lets, tags, required, fn_index, errors);
            if let Some(g) = guard {
                cpp_walk_expr(g, ctx, closure_lets, tags, required, fn_index, errors);
            }
            cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::Loop { body, .. } => cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors),
        ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
            if let Some(c) = cancel {
                cpp_walk_expr(c, ctx, closure_lets, tags, required, fn_index, errors);
            }
            if let Some(dl) = deadline {
                cpp_walk_expr(&dl.expr, ctx, closure_lets, tags, required, fn_index, errors);
            }
            if let Some(oh) = on_timeout {
                cpp_walk_expr(oh, ctx, closure_lets, tags, required, fn_index, errors);
            }
            cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::With { bindings, body } => {
            for b in bindings {
                cpp_walk_expr(&b.handler, ctx, closure_lets, tags, required, fn_index, errors);
            }
            cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => {
            cpp_walk_block(body, ctx, closure_lets, tags, required, fn_index, errors)
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) | ExprKind::RefArg(inner) => {
            cpp_walk_expr(inner, ctx, closure_lets, tags, required, fn_index, errors)
        }
        ExprKind::Coalesce(a, b) => {
            cpp_walk_expr(a, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_expr(b, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => {
            cpp_walk_expr(inner, ctx, closure_lets, tags, required, fn_index, errors)
        }
        ExprKind::Binary { left, right, .. } => {
            cpp_walk_expr(left, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_expr(right, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::Unary { operand, .. } => cpp_walk_expr(operand, ctx, closure_lets, tags, required, fn_index, errors),
        ExprKind::Member { obj, .. } => cpp_walk_expr(obj, ctx, closure_lets, tags, required, fn_index, errors),
        ExprKind::Index { obj, index } => {
            cpp_walk_expr(obj, ctx, closure_lets, tags, required, fn_index, errors);
            cpp_walk_expr(index, ctx, closure_lets, tags, required, fn_index, errors);
        }
        ExprKind::TupleLit(elems) => {
            for el in elems {
                cpp_walk_expr(el, ctx, closure_lets, tags, required, fn_index, errors);
            }
        }
        ExprKind::TurboFish { base, .. } => cpp_walk_expr(base, ctx, closure_lets, tags, required, fn_index, errors),
        _ => {}
    }
}

/// The actual check, at one `Call` node: for every parameter position the
/// resolved target requires (`RequiredParams::is_required`), resolve the
/// argument to a closure ([`resolve_arg_closure`] for a positional
/// argument, or the trailing-closure-full sugar bound to the LAST
/// parameter — Nova's own trailing-closure convention, mirrors `pb_walk_
/// call_args`'s identical `trailing_idx` computation), compute its OWN
/// safety ([`closure_own_facts`]), and emit `E_FIBER_UNSAFE_ARG` if it is
/// not `Safe`.
fn cpp_check_call(
    e: &Expr,
    args: &[CallArg],
    trailing: &Option<Trailing>,
    ctx: &PassBCtx,
    closure_lets: &HashMap<String, &Expr>,
    tags: &HashMap<Span, FnSafety>,
    required: &RequiredParams,
    fn_index: &HashMap<Span, &FnDecl>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    let Some(target) = ctx.resolved_callees.get(&e.id).copied() else { return };
    let Some(target_fd) = fn_index.get(&target).copied() else { return };
    let callee_arity = target_fd.params.len();
    let trailing_idx = if trailing.is_some() { Some(callee_arity.saturating_sub(1)) } else { None };

    for j in 0..callee_arity {
        if !required.is_required(target, j) {
            continue;
        }
        let found: Option<(Span, FnSafety)> = if let Some(a) = args.get(j) {
            resolve_arg_closure(a.expr(), closure_lets)
                .map(|cl| (a.expr().span, closure_own_facts(ClosureRef::Literal(cl), ctx, tags)))
        } else if trailing_idx == Some(j) {
            match trailing {
                Some(Trailing::Fn(sb)) => {
                    Some((sb.span, closure_own_facts(ClosureRef::Sig(sb), ctx, tags)))
                }
                _ => None,
            }
        } else {
            None
        };
        let Some((arg_span, fs)) = found else { continue };
        if fs.tag == Tag::Safe {
            continue;
        }
        let fname = render_fn_name(target_fd);
        let pname = target_fd.params[j].name.clone();
        let req_chain = required.render_chain((target, j), fn_index);
        let mut msg = format!(
            "[E_FIBER_UNSAFE_ARG] passing this closure to `{fname}`'s parameter \
             `{pname}` is unsafe — that parameter REQUIRES a `Safe` closure \
             (Plan 238 Ф.3, D446 §4/§5 амендмент: the requirement is either \
             inferred from `{fname}`'s own body (or from a callee it forwards \
             `{pname}` to, unchanged), or an explicit `#fiber_safe` annotation \
             — see the chain below — enforced at every call site that passes \
             an argument, not just where the parameter is itself invoked). The \
             closure passed here is `{tag:?}` (cause: {reason}): it captures \
             mutable state reachable from the enclosing scope with no live \
             lock and no `#share`/`consume` proof. Under M:N scheduling this \
             closure may run concurrently with, or migrate across threads \
             from, the code that captured it — an unguarded mutation reached \
             through it is a data race. Requirement chain: {chain}.",
            fname = fname,
            pname = pname,
            tag = fs.tag,
            reason = terminal_reason_text(fs.reason),
            chain = req_chain,
        );
        if let Some(detail_span) = fs.detail_span {
            msg.push_str(&format!(
                " Closure's own callee chain: {}.",
                render_chain(detail_span, tags, fn_index)
            ));
        }
        msg.push_str(
            " Fix: guard the captured state under a live lock before \
             capturing it, make its type `#share`-safe, or pass a closure \
             that only touches exclusively-owned/`#share`-verified state.",
        );
        errors.push(crate::diag::Diagnostic::new(msg, arg_span));
    }
}

// ============================================================================
// Plan 279 Э3 (D493 + amendment 2026-12-08, "модель индустрии"): the
// `Exclusive` marker — inferred at closure creation (Э3.б) and judged at
// fiber boundaries and `forbid Exclusive` contracts (Э3.в).
//
// Unconditional (plan 279 П29: the rollout switch `NOVA_EXCLUSIVE` is
// gone).
//
// ── Э3.б, the rule (plan 279, "`#share` и `Exclusive`") ────────────────
// For every free name a closure captures:
//   | captured                              | holders after creation | row  |
//   |---------------------------------------|------------------------|------|
//   | `ro` primitive (copied)               | any                    | none |
//   | `#share` type (D441 §2 whitelist)     | any                    | none |
//   | boxed `mut` primitive / managed value | one (`bump()`)         | none |
//   |   without `#share`                    | more than one          | mark |
//   |   — a `mut` capture is share by the   |                        |      |
//   |     vouch only: it writes non-`mut`   |                        |      |
//   |     fields too; a `ro` capture, which |                        |      |
//   |     cannot write, by the memberwise   |                        |      |
//   |     rule of D441                      |                        |      |
//   |   "                                   | undecidable            | mark |
//   | a fn value whose row has `Exclusive`  | any                    | mark |
// "More than one holder" is read off the declaring frame, with no control
// flow: the frame uses the name again in a way other than a read, another
// closure of the same frame captures it, or the closure itself outlives its
// creation. `bump()` is the one shape that keeps a single holder: the
// closure is bound to a name and every later use of that name is a direct
// call in the frame, or the value of a `return` — after the frame has
// returned, the closure is the only holder (`bump()`). A closure returned
// by a named fn of the same module is read at the call by that fn's own
// frame: every fn is judged for what it returns, and the verdict travels to
// the caller (`ro f = bump()` is clean when `bump()` returns a clean
// closure). A fn of another module, an unresolved callee or a recursive
// chain stays what it was: an unproven slot at the call (`Undecided`).
// The marker lives in a side table keyed by the closure's span. Written into the
// checker's `ResolvedType::Func` it would reach Д2's
// `value_callee_effect_rows` and refuse a plain sequential call of a marked
// closure, which the amendment forbids ("отказы — только при передаче в
// контракт forbid и на границе").
//
// ── Э3.в, the rule ─────────────────────────────────────────────────────
// A fn value crosses a boundary (`spawn`, `parallel for`, `detach`) only
// when the row of the slot it is read from forbids the marker explicitly; a
// slot without `forbid Exclusive` does not prove its absence (D493 §2
// amendment). So, at every point:
//   direct     a fn value called in the boundary body: its own row;
//   (a) param  a fn parameter called in a boundary: its declared row —
//              without `forbid Exclusive` / a `[E forbid Exclusive]` bound
//              it is `Undecided` (Д5);
//   (b) send   `tx.send(g)`: the channel's element row and the row of `g`;
//   (c) with   the handler of a `with` around a body holding a boundary;
//   (d) field  a fn field read and called in the boundary: the field's row.
// A contract `forbid Exclusive` (concrete row or row-variable bound) refuses
// a marked argument and an `Undecided` one at the argument (Д3). Every
// refusal is fail-closed; the codes are D446's existing
// `E_FIBER_UNSAFE_CALL` (boundary) and `E_FIBER_UNSAFE_ARG` (contract).
//
// ── What this pass does not see (reported, not hidden) ─────────────────
// Types come from annotations — a parameter's and a local's — and from
// syntax (a literal, `T { .. }`, `T.new(..)`, the declared return of a
// named fn, the bare name of one), falling back to the checker's
// `resolved_types`; a value of a shape none of these types is not judged.
// A binding of an unknown type, `ro` or `mut`, is undecidable: the marker
// (owner's decision 2026-12-08, plan 279 P12 question 2 — before, a `ro`
// one was read as alias-safe). The captures of a `handler { .. }` literal are
// judged by the same table as a closure's (plan 279 P13). A closure crosses
// a fn return inside the module by the returning fn's verdict; from another
// module, an unresolved callee or a recursive chain it is `Undecided`
// wherever it is read.
// ============================================================================

/// The marker effects (D493 §4; `strict_effects::MARKER_EFFECTS`). A slot
/// proves a value safe only by forbidding EVERY one of them (owner's decision
/// 2026-12-08, plan 279 «Правило полного запрета»): a new marker in the
/// table reddens the former carriers instead of opening a hole.
fn markers() -> &'static [&'static str] {
    crate::strict_effects::MARKER_EFFECTS
}

/// D493: a partial contract tests only the markers it forbids. Keep both
/// facts through closure capture and joins of function-valued returns.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Marks {
    exclusive: bool,
    same_thread: bool,
    main_thread: bool,
}

impl Marks {
    fn union(self, other: Self) -> Self {
        Self {
            exclusive: self.exclusive || other.exclusive,
            same_thread: self.same_thread || other.same_thread,
            main_thread: self.main_thread || other.main_thread,
        }
    }

    fn from_names(names: &[&str]) -> Self {
        Self {
            exclusive: names.contains(&"Exclusive"),
            same_thread: names.contains(&"SameThread") || names.contains(&"MainThread"),
            main_thread: names.contains(&"MainThread"),
        }
    }

    fn violates(self, allowed: &[&str]) -> bool {
        (self.exclusive && !allowed.contains(&"Exclusive"))
            || (self.same_thread && !allowed.contains(&"SameThread"))
            || (self.main_thread && !allowed.contains(&"MainThread"))
    }
}

/// The row of a fn value as seen at one point of the module.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    /// A closure literal or a named fn: the row IS the value's row.
    Exact { marked: Marks },
    /// A value read from a slot (a parameter, a field, a channel, a local
    /// with a fn-type annotation): the row is a LOWER bound (D448 §2). It
    /// proves each marker absent only by an explicit prohibition.
    Slot {
        proven: bool,
        /// The marker effects the slot does NOT forbid (empty when proven).
        /// They are passed in, not read off the table, so that the rule can
        /// be proven on a table of two markers.
        missing: Vec<&'static str>,
        /// Names the slot for the diagnostic: where the value was read from.
        what: String,
        /// A fn parameter without a proven row — Д5.
        param: Option<String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    /// The callee of a call: `g(..)`.
    Call,
    /// The root of an assignment target.
    Mut,
    /// A bare argument of a call.
    Arg,
    /// The receiver of a method call.
    Receiver,
    /// The value of a `return` written in the body that declared the name.
    Return,
    /// Anything else: a read.
    Read,
}

struct Use {
    boundary: Option<&'static str>,
    name: String,
    id: ExprId,
    span: Span,
    role: Role,
    /// How many closure-like bodies (a closure literal, a boundary body, a
    /// defer, a handler method) enclose the use.
    depth: usize,
}

/// Where a pattern-bound name gets its type from.
#[derive(Clone, Copy)]
enum Src<'a> {
    /// `Some(x) = rx.recv()`: `x` has the channel's element type.
    Recv(&'a Expr),
    /// `x = rx.recv()` in a `select` arm: the element itself.
    Chan(&'a Expr),
    /// `for x in xs`: the element of a slice / `Vec`.
    Iter(&'a Expr),
}

struct Decl<'a> {
    name: String,
    span: Span,
    mutable: bool,
    is_param: bool,
    ty: Option<TypeRef>,
    init: Option<&'a Expr>,
    src: Option<Src<'a>>,
    /// The depth of the closure-like body that declares the name.
    depth: usize,
    /// Where the name sits in the value its declaration destructures
    /// (`ro { tx, rx } = ..` reads `tx` as field `tx` OF the value, never as
    /// the value itself — plan 279 P17). Empty: the name is the whole value.
    proj: Vec<Proj>,
}

/// One step from a destructured value to the part a name was declared as.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Proj {
    /// Element `i` of a tuple.
    Tuple(usize),
    /// Element `i` of the tuple payload of the variant `v` (`Ok(x)`).
    Payload(String, usize),
    /// A field of a record.
    Field(String),
    /// A shorthand field of a pattern, `{ tx, rx }`: the `i`-th field of a
    /// record, or the `i`-th element of a pair (`Channel.new`'s ends). The
    /// pattern names every field of the value in its order.
    Short(String, usize),
    /// An element of an array / slice (`[a, x]`).
    Elem,
    /// The rest of an array / slice (`[..rest]`).
    Rest,
}

struct ClosureInfo {
    span: Span,
    handler_operation: bool,
    free: Vec<String>,
    /// The `let` that binds the closure to a name, by its declaration span.
    bound: Option<Span>,
    bound_name: Option<String>,
    /// `(|| { .. })()` — called where it is created.
    immediate: bool,
    /// `return || { .. }` — the value of a `return` of its frame.
    returned: bool,
}

enum ValueKind {
    Fn,
    /// Copied into the closure environment.
    Primitive,
    Share,
    /// Aliased: needs more than one holder to be marked.
    Managed,
    /// A `mut` binding whose type this pass cannot see: undecidable.
    Undecided,
    /// A `ro` binding of a type this pass cannot see: undecidable too
    /// (owner's decision 2026-12-08, plan 279 P12: a type parameter without
    /// a bound is not `Send` in Rust either).
    UndecidedRo,
}

/// One fn body (or test/bench body): every name declared in it, every
/// closure literal written in it, every use of a name. Lookups are positional
/// — a use resolves to the latest declaration of that name before it.
struct Frame<'a> {
    same_owner_edges: HashSet<Span>,
    thread_sites: Vec<(&'a Expr, Option<&'static str>)>,
    decls: Vec<Decl<'a>>,
    closures: Vec<ClosureInfo>,
    boundaries: Vec<Span>,
    groups: Vec<Span>,
    loops: Vec<Span>,
    uses: Vec<Use>,
    generics: Vec<GenericParam>,
    receiver_type: Option<TypeRef>,
    /// The values of the frame's own `return`s (and of its trailing
    /// expressions), for what the fn returns.
    returns: Vec<&'a Expr>,
    scopes: Vec<Span>,
    values: Vec<&'a Expr>,
    sends: Vec<&'a Expr>,
    throws: Vec<&'a Expr>,
    fail_handlers: Vec<owner::Catch<'a>>,
    receiver_uses: Vec<(Span, bool)>,
}

// ── Sites: what the collector hands the judge, in source order ────────────

/// A `with` block open around a site, identified by the full handler span across files.
type WithId = Span;

enum Site<'a> {
    LocalAssign { target: &'a Expr, value: &'a Expr },
    Call {
        id: ExprId,
        call: &'a Expr,
        withs: Vec<WithId>,
        func: &'a Expr,
        args: Vec<&'a Expr>,
        /// The row of a trailing `fn(..) { .. }` closure, by its span.
        trailing_fn: Option<Span>,
        /// The boundary body the call stands in, if any.
        bd: Option<&'static str>,
        /// `obj.name(..)` when the callee is a member.
        member: Option<(&'a Expr, &'a str)>,
    },
    /// Entering a boundary: the handlers of the `with` blocks around it are
    /// judged here (entry point (c)).
    Boundary { span: Span, withs: Vec<WithId> },
    Handler { handler: &'a Expr, with: WithId },
    RecordField { type_name: &'a str, field: &'a str, value: &'a Expr },
    FieldAssign { obj: &'a Expr, field: &'a str, value: &'a Expr },
}

fn is_closure_lit(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_) | ExprKind::Lambda { .. })
}

fn peel_ty(ty: &TypeRef) -> &TypeRef {
    match ty {
        TypeRef::Readonly(inner, _)
        | TypeRef::Mut(inner, _)
        | TypeRef::Uninit(inner, _)
        | TypeRef::Ref(inner, _) => peel_ty(inner),
        _ => ty,
    }
}

/// The last path segment of a named type — the key every effect check uses.
fn effect_name(ty: &TypeRef) -> Option<&str> {
    match peel_ty(ty) {
        TypeRef::Named { path, .. } => path.last().map(|s| s.as_str()),
        _ => None,
    }
}

fn named_base(ty: &TypeRef) -> Option<&str> {
    match peel_ty(ty) {
        TypeRef::Named { path, .. } => path.last().map(|s| s.as_str()),
        _ => None,
    }
}

fn is_primitive_name(name: &str) -> bool {
    matches!(
        name,
        "int" | "i8" | "i16" | "i32" | "i64" | "uint" | "u8" | "u16" | "u32" | "u64"
            | "f32" | "f64" | "bool" | "char" | "str" | "byte"
    ) || crate::protocols::auto_derive::NOVA_PRIMITIVES.contains(&name)
}

fn is_channel_name(name: &str) -> bool {
    name.contains("Channel") || name.starts_with("Chan")
}

fn primitive_ty(name: &str, span: Span) -> TypeRef {
    TypeRef::Named { path: vec![name.to_string()], generics: vec![], span }
}

/// The single name a `let` binds, when it binds one.
fn pattern_ident(pat: &Pattern) -> Option<&str> {
    match pat {
        Pattern::Ident { name, .. } => Some(name.as_str()),
        _ => None,
    }
}

/// [`pattern_names`], each name with the [`Proj`] steps from the matched
/// value to the part the name was declared as. Same names, same order.
fn pattern_paths(pat: &Pattern, out: &mut Vec<(String, Span, bool, Vec<Proj>)>) {
    pattern_paths_at(pat, &mut Vec::new(), out);
}

fn pattern_paths_at(
    pat: &Pattern,
    at: &mut Vec<Proj>,
    out: &mut Vec<(String, Span, bool, Vec<Proj>)>,
) {
    match pat {
        Pattern::Ident { name, span, is_mut, .. } => {
            out.push((name.clone(), *span, *is_mut, at.clone()));
        }
        Pattern::Literal(..) | Pattern::Wildcard(_) => {}
        Pattern::Variant { path, kind, .. } => {
            if let VariantPatternKind::Tuple { patterns, .. } = kind {
                let Some(v) = path.last() else { return };
                for (i, p) in patterns.iter().enumerate() {
                    at.push(Proj::Payload(v.clone(), i));
                    pattern_paths_at(p, at, out);
                    at.pop();
                }
            }
        }
        Pattern::Record { fields, rest, .. } => {
            for (i, f) in fields.iter().enumerate() {
                // A shorthand field is the `i`-th element of a pair — unless
                // the pattern skips some (`{ a, .. }`): then the position
                // says nothing, and only a record's field of that name reads.
                let step = match (&f.pattern, rest) {
                    (Some(p), _) => {
                        at.push(Proj::Field(f.name.clone()));
                        pattern_paths_at(p, at, out);
                        at.pop();
                        continue;
                    }
                    (None, false) => Proj::Short(f.name.clone(), i),
                    (None, true) => Proj::Field(f.name.clone()),
                };
                at.push(step);
                out.push((f.name.clone(), f.span, false, at.clone()));
                at.pop();
            }
        }
        Pattern::Array { elems, .. } => {
            for el in elems {
                let (p, step) = match el {
                    ArrayPatternElem::Item(p) => (Some(p), Proj::Elem),
                    ArrayPatternElem::RestBind(_) => (None, Proj::Rest),
                    ArrayPatternElem::Rest => continue,
                };
                at.push(step);
                match p {
                    Some(p) => pattern_paths_at(p, at, out),
                    // No span of its own: a zero-width one stands in.
                    None => {
                        if let ArrayPatternElem::RestBind(n) = el {
                            out.push((n.clone(), Span::new(0, 0), false, at.clone()));
                        }
                    }
                }
                at.pop();
            }
        }
        Pattern::Tuple(items, _) => {
            for (i, p) in items.iter().enumerate() {
                at.push(Proj::Tuple(i));
                pattern_paths_at(p, at, out);
                at.pop();
            }
        }
        Pattern::Binding { name, inner, span, .. } => {
            out.push((name.clone(), *span, false, at.clone()));
            pattern_paths_at(inner, at, out);
        }
        Pattern::Or { alternatives, .. } => {
            // The alternatives bind the same names; the first stands for them.
            if let Some(p) = alternatives.first() {
                pattern_paths_at(p, at, out);
            }
        }
    }
}

#[cfg(test)]
fn pattern_names(pat: &Pattern, out: &mut Vec<(String, Span, bool)>) {
    match pat {
        Pattern::Ident { name, span, is_mut, .. } => out.push((name.clone(), *span, *is_mut)),
        Pattern::Literal(..) | Pattern::Wildcard(_) => {}
        Pattern::Variant { kind, .. } => {
            if let VariantPatternKind::Tuple { patterns, .. } = kind {
                for p in patterns {
                    pattern_names(p, out);
                }
            }
        }
        Pattern::Record { fields, .. } => {
            for f in fields {
                match &f.pattern {
                    Some(p) => pattern_names(p, out),
                    // Shorthand `{ tx, rx }`: the field name is the binding.
                    None => out.push((f.name.clone(), f.span, false)),
                }
            }
        }
        Pattern::Array { elems, .. } => {
            for el in elems {
                match el {
                    ArrayPatternElem::Item(p) => pattern_names(p, out),
                    // No span of its own: a zero-width one stands in.
                    ArrayPatternElem::RestBind(n) => {
                        out.push((n.clone(), Span::new(0, 0), false));
                    }
                    ArrayPatternElem::Rest => {}
                }
            }
        }
        Pattern::Tuple(items, _) => {
            for p in items {
                pattern_names(p, out);
            }
        }
        Pattern::Binding { name, inner, span, .. } => {
            out.push((name.clone(), *span, false));
            pattern_names(inner, out);
        }
        Pattern::Or { alternatives, .. } => {
            for p in alternatives {
                pattern_names(p, out);
            }
        }
    }
}

struct ShareQ<'a>(&'a HashMap<String, &'a TypeDecl>);

impl<'a> crate::protocols::share_check::ShareQuery for ShareQ<'a> {
    fn lookup_type(&self, name: &str) -> Option<&TypeDecl> {
        self.0.get(name).copied()
    }
}

/// `fn() Job Io, forbid Db -> int` — enough of the row for a diagnostic.
fn render_fn_row(ty: &TypeRef) -> String {
    let TypeRef::Func { effects, forbid, .. } = peel_ty(ty) else {
        return String::new();
    };
    let names = |ts: &[TypeRef]| ts.iter().filter_map(effect_name).collect::<Vec<_>>().join(" ");
    let (eff, fb) = (names(effects), names(forbid));
    let mut row = String::from("fn(..)");
    if !eff.is_empty() {
        row.push(' ');
        row.push_str(&eff);
    }
    if !fb.is_empty() {
        row.push_str(if eff.is_empty() { " " } else { ", " });
        row.push_str("forbid ");
        row.push_str(&fb);
    }
    row.push_str(" -> ..");
    row
}

/// The marker effects that no entry of `names` forbids — neither as the
/// marker's own name, nor through the bound of the row variable it names.
/// Empty: every marker is forbidden.
fn forbids_marker(name: &str, marker: &str) -> bool {
    name == marker || (name == "SameThread" && marker == "MainThread")
}

fn unforbidden_markers(names: &[TypeRef], generics: &[GenericParam], markers: &[&'static str]) -> Vec<&'static str> {
    markers
        .iter()
        .filter(|m| {
            let m = **m;
            !names.iter().any(|f| {
                let Some(n) = effect_name(f) else { return false };
                forbids_marker(n, m)
                    || generics
                        .iter()
                        .find(|g| g.name == n)
                        .map(|g| g.forbid.iter().any(|x| effect_name(x).is_some_and(|name| forbids_marker(name, m))))
                        .unwrap_or(false)
            })
        })
        .copied()
        .collect()
}

/// The marker effects that no entry of `names` forbids through the bound of
/// the row variable it names. The effects half of a row only NAMES an effect
/// (D493 §2: the row of a slot is a minimum, so `fn() Exclusive -> ()` is a
/// slot a marked value fits); a prohibition is written `forbid Exclusive`.
/// Empty: every marker is forbidden by a bound.
fn unbound_markers(names: &[TypeRef], generics: &[GenericParam], markers: &[&'static str]) -> Vec<&'static str> {
    markers
        .iter()
        .filter(|m| {
            let m = **m;
            !generics
                .iter()
                .filter(|g| names.iter().any(|f| effect_name(f).as_deref() == Some(g.name.as_str())))
                .any(|g| g.forbid.iter().any(|x| effect_name(x).is_some_and(|name| forbids_marker(name, m))))
        })
        .copied()
        .collect()
}

/// `forbid Exclusive` of a diagnostic: one marker is named as before, several
/// are named in a row.
fn forbid_text(missing: &[&str]) -> String {
    missing.join(" ")
}

/// Д3 for an `Undecided` value: the slot it comes from does not forbid every
/// marker; the ones it leaves unforbidden are named.
fn unfit_undecided_msg(code: &str, value: &str, target: &str, what: &str, missing: &[&str]) -> String {
    format!(
        "[{code}] {value} passed to {target} is not proven free of {} \
         (`Undecided`): it is read from {what}, whose row has no `forbid {}` (D493 \
         §2, amendment of 2026-12-08){}. Fix: add `forbid {}` to \
         the row of that slot.",
        if missing.len() > 1 { "the marker effects".to_string() } else { format!("`{}`", missing[0]) },
        forbid_text(missing),
        if missing.len() > 1 { " — a slot must forbid every marker effect of the table, not one of them" } else { "" },
        forbid_text(missing)
    )
}

/// The fn type a named carrier stands for: `Handler[E forbid Exclusive]
/// fn(int) E -> int` written as `Handler[]`, `Handler[E]` or bare `Handler`.
/// The carrier's own `forbid Exclusive` is a contract of the slot in every
/// entry point (D441 §3), same as the inline fn type — so the name is
/// expanded here with the written arguments substituted (the shape of
/// `types::expand_fn_alias`). A type parameter with no written argument
/// (`Handler` bare, `Handler[]`) becomes the name itself: resolved against
/// the frame's row variables it is proven by their bound, otherwise it is an
/// ordinary effect and the slot stays `Undecided`. Returned with the row
/// variables the expanded row may name: the outermost carrier's own
/// parameters (their bounds are part of the carrier's contract) and those of
/// every carrier nested in it. `None` when the name is not a fn-shaped
/// alias, a newtype over a fn type, or a chain of those.
fn carrier_fn_type(
    ty: &TypeRef,
    type_decls: &HashMap<String, &TypeDecl>,
    depth: u32,
) -> Option<(TypeRef, Vec<GenericParam>)> {
    let mut vars = Vec::new();
    let ty = carrier_fn_type_inner(ty, type_decls, depth, &mut vars)?;
    Some((ty, vars))
}

fn carrier_fn_type_inner(
    ty: &TypeRef,
    type_decls: &HashMap<String, &TypeDecl>,
    depth: u32,
    vars: &mut Vec<GenericParam>,
) -> Option<TypeRef> {
    if depth > 16 {
        return None;
    }
    let TypeRef::Named { path, generics: args, .. } = peel_ty(ty) else {
        return None;
    };
    let td = *type_decls.get(path.last()?)?;
    let inner = match &td.kind {
        TypeDeclKind::Alias(inner) | TypeDeclKind::Newtype(inner) => inner,
        _ => return None,
    };
    if args.len() > td.generics.len() {
        return None;
    }
    let subst: HashMap<String, TypeRef> = td
        .generics
        .iter()
        .enumerate()
        // An unwritten argument is the parameter's own name.
        .map(|(i, g)| {
            let a = args.get(i).cloned().unwrap_or_else(|| primitive_ty(&g.name, td.span));
            (g.name.clone(), a)
        })
        .collect();
    let applied = super::subst_typeref(inner, &subst);
    if matches!(peel_ty(&applied), TypeRef::Func { .. }) {
        *vars = td.generics.clone();
        return Some(applied);
    }
    // Innermost carriers first: their parameter shadows an outer one's.
    let found = carrier_fn_type_inner(&applied, type_decls, depth + 1, vars);
    vars.extend(td.generics.iter().cloned());
    found
}

/// Does a (chain of) carrier(s) declare a row variable that forbids the
/// marker? `Handler[E forbid Exclusive] fn(int) E -> int` — yes; the bound
/// travels to every instantiation of the name.
#[cfg(test)]
fn carrier_row_variable_forbids(
    ty: &TypeRef,
    type_decls: &HashMap<String, &TypeDecl>,
    depth: u32,
    markers: &[&'static str],
) -> bool {
    carrier_unforbidden(ty, type_decls, depth, markers).is_empty()
}

/// The markers no row variable of the (chain of) carrier(s) forbids. A
/// marker is forbidden when ANY carrier of the chain bounds a row variable
/// against it; a non-carrier leaves every marker unforbidden.
fn carrier_unforbidden(
    ty: &TypeRef,
    type_decls: &HashMap<String, &TypeDecl>,
    depth: u32,
    markers: &[&'static str],
) -> Vec<&'static str> {
    let forbidden = carrier_forbidden_names(ty, type_decls, depth);
    markers.iter().filter(|m| !forbidden.iter().any(|n| forbids_marker(n, m))).copied().collect()
}

fn carrier_forbidden_names(
    ty: &TypeRef,
    type_decls: &HashMap<String, &TypeDecl>,
    depth: u32,
) -> HashSet<String> {
    let mut forbidden = HashSet::new();
    // Nothing is proven past the guard or outside a carrier.
    let TypeRef::Named { path, .. } = peel_ty(ty) else { return forbidden };
    let Some(td) = type_decls.get(path.last().map(|s| s.as_str()).unwrap_or("")).copied() else {
        return forbidden;
    };
    if depth > 16 {
        return forbidden;
    }
    for g in &td.generics {
        forbidden.extend(g.forbid.iter().filter_map(|x| effect_name(x).map(str::to_string)));
    }
    if let TypeDeclKind::Newtype(inner) | TypeDeclKind::Alias(inner) = &td.kind {
        forbidden.extend(carrier_forbidden_names(inner, type_decls, depth + 1));
    }
    forbidden
}

/// The contract of a fn-type slot: `Some` only for a fn type, inline or
/// behind a named carrier. A row variable is proven only by its bound;
/// `[E effects]` and an unbounded `E` leave the slot `Undecided`.
fn fn_row_of_type(
    ty: &TypeRef,
    type_decls: &HashMap<String, &TypeDecl>,
    generics: &[GenericParam],
    what: String,
    param: Option<String>,
) -> Option<Row> {
    fn_row_of_type_in(ty, type_decls, generics, what, param, markers())
}

/// [`fn_row_of_type`] against a given marker table (the table of two markers
/// is what the unit check proves the rule on).
fn fn_row_of_type_in(
    ty: &TypeRef,
    type_decls: &HashMap<String, &TypeDecl>,
    generics: &[GenericParam],
    what: String,
    param: Option<String>,
    markers: &[&'static str],
) -> Option<Row> {
    let (expanded, mut vars) = match peel_ty(ty) {
        TypeRef::Func { .. } => (None, Vec::<GenericParam>::new()),
        TypeRef::Named { .. } => {
            let (t, v) = carrier_fn_type(ty, type_decls, 0)?;
            (Some(t), v)
        }
        _ => return None,
    };
    // The row variable declared by a carrier is bounded on the carrier:
    // `Handler[E forbid Exclusive] fn(int) E -> int` is proven for EVERY
    // instantiation, and a written argument (`Handler[Io]`) says nothing
    // about the bound — it is read off the declaration, not the expansion.
    let carrier_missing = expanded.as_ref().map(|_| carrier_unforbidden(ty, type_decls, 0, markers));
    // A written argument (`Open[E]`, `E` being the frame's row variable) is
    // the frame's name; an unwritten one is the carrier's own parameter.
    let unwritten = matches!(peel_ty(ty), TypeRef::Named { generics: args, .. } if args.is_empty());
    let ty = expanded.as_ref().unwrap_or(ty);
    let TypeRef::Func { effects, forbid, .. } = peel_ty(ty) else {
        return None;
    };
    if !unwritten {
        // A row variable is read against the frame's parameters first,
        // then against the carriers' own.
        let mut ordered = generics.to_vec();
        ordered.append(&mut vars);
        vars = ordered;
    } else {
        vars.extend(generics.iter().cloned());
    }
    // Every marker must be forbidden, by the `forbid` list OR by a row
    // variable of the row bounded against the marker (in either half): a
    // marker missing from both keeps the slot `Undecided` and is named in the
    // diagnostic. A marker merely NAMED in the effects half of the row is no
    // prohibition (D493, amendment of 2026-12-08 item 4 and its additions).
    let by_forbid = unforbidden_markers(forbid, &vars, markers);
    let by_effects = unbound_markers(effects, &vars, markers);
    let mut missing: Vec<&'static str> =
        by_forbid.iter().filter(|m| by_effects.contains(m)).copied().collect();
    if let Some(open) = carrier_missing {
        missing.retain(|m| open.contains(m));
    }
    Some(Row::Slot { proven: missing.is_empty(), missing, what, param })
}

/// The row of a slot, with the row rendered into `what` for the diagnostic.
fn slot_of_type(
    ty: &TypeRef,
    type_decls: &HashMap<String, &TypeDecl>,
    generics: &[GenericParam],
    what: &str,
) -> Option<Row> {
    let rendered = carrier_fn_type(ty, type_decls, 0).map(|(t, _)| t).unwrap_or_else(|| ty.clone());
    let what = format!("{what} (row `{}`)", render_fn_row(&rendered));
    fn_row_of_type(ty, type_decls, generics, what, None)
}

/// Does the type carry the audited `#share` vouch — its own, or the one of
/// the newtype / alias it is transparent over (D441 §2)? For a builtin with
/// no declaration the vouch is `share_check`'s own listing (the channel
/// ends): the answer `is_mut_alias_safe` gives a `ro` capture of the same
/// type, so the two captures do not diverge (plan 279 P17).
fn has_share_vouch(ty: &TypeRef, type_decls: &HashMap<String, &TypeDecl>, depth: u32) -> bool {
    if depth > 16 {
        return false;
    }
    let TypeRef::Named { path, .. } = peel_ty(ty) else { return false };
    let name = path.last().map(|s| s.as_str()).unwrap_or("");
    let Some(td) = type_decls.get(name).copied() else {
        return crate::protocols::share_check::is_builtin_share(name);
    };
    if td.attrs.contains(&crate::ast::TypeAttr::Share) {
        return true;
    }
    match &td.kind {
        TypeDeclKind::Newtype(inner) | TypeDeclKind::Alias(inner) => {
            has_share_vouch(inner, type_decls, depth + 1)
        }
        _ => false,
    }
}

fn td_field_ty(td: &TypeDecl, name: &str) -> Option<TypeRef> {
    match &td.kind {
        TypeDeclKind::Record(fields) => fields.iter().find(|f| f.name == name).map(|f| f.ty.clone()),
        _ => None,
    }
}

/// The checker's own type of an expression, as a `TypeRef` this pass reads.
fn rt_to_typeref(rt: &super::ResolvedType) -> Option<TypeRef> {
    let span = Span::new(0, 0);
    match rt {
        super::ResolvedType::Readonly(inner) => rt_to_typeref(inner),
        super::ResolvedType::Named { name, args, .. } => Some(TypeRef::Named {
            path: vec![name.clone()],
            generics: args.iter().filter_map(rt_to_typeref).collect(),
            span,
        }),
        super::ResolvedType::Scalar { .. } => Some(primitive_ty("int", span)),
        super::ResolvedType::Float { .. } => Some(primitive_ty("f64", span)),
        super::ResolvedType::Str => Some(primitive_ty("str", span)),
        super::ResolvedType::Bool => Some(primitive_ty("bool", span)),
        super::ResolvedType::Array(inner) => rt_to_typeref(inner).map(|t| TypeRef::Array(Box::new(t), span)),
        _ => None,
    }
}

/// The type a static receiver names: `T`, `T[int]`, or the path `T.m`.
fn static_head_name(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Ident(n) => Some(n.as_str()),
        ExprKind::TurboFish { base, .. } => match &base.kind {
            ExprKind::Ident(n) => Some(n.as_str()),
            ExprKind::Path(p) => p.first().map(|s| s.as_str()),
            _ => None,
        },
        ExprKind::Path(p) => p.first().map(|s| s.as_str()),
        _ => None,
    }
}

/// Every `forbid` clause written in a type, as (the fn type, one name).
fn forbid_refs<'t>(ty: &'t TypeRef, out: &mut Vec<(&'t TypeRef, &'t TypeRef)>) {
    match ty {
        TypeRef::Named { generics, .. } => {
            for g in generics {
                forbid_refs(g, out);
            }
        }
        TypeRef::Array(inner, _)
        | TypeRef::FixedArray(_, inner, _)
        | TypeRef::Readonly(inner, _)
        | TypeRef::Mut(inner, _)
        | TypeRef::Uninit(inner, _)
        | TypeRef::Pointer(inner, _)
        | TypeRef::Ref(inner, _) => forbid_refs(inner, out),
        TypeRef::Tuple(items, _) => {
            for t in items {
                forbid_refs(t, out);
            }
        }
        TypeRef::Func { params, effects, return_type, forbid, .. } => {
            for t in params.iter().chain(effects.iter()) {
                forbid_refs(t, out);
            }
            if let Some(r) = return_type {
                forbid_refs(r, out);
            }
            for f in forbid {
                out.push((ty, f));
            }
        }
        TypeRef::Protocol { .. } | TypeRef::Unit(_) => {}
    }
}

// ============================================================================
// The collector: one frame → declarations, closures, uses, sites
// ============================================================================

struct Collector<'a> {
    frame: Frame<'a>,
    sites: Vec<Site<'a>>,
    storage_bindings: Option<Vec<receiver::Binding<'a>>>,
    bd: Option<&'static str>,
    /// The `with` blocks open around the point being walked.
    withs_stack: Vec<WithId>,
    /// Every `forbid` clause of the frame's annotations.
    forbids: Vec<(&'a TypeRef, &'a TypeRef)>,
    fd: Option<&'a FnDecl>,
    /// Whether the trailing expression of the block being walked is the
    /// value of its frame's `return`. Off in a branch that produces no
    /// value (`if c { .. }` as a statement) and in a branch of an `if` /
    /// `match` that is not what the frame returns.
    tail_return: bool,
}

/// An expression whose value is the value of one of its branches — a
/// block, an `if`, a `match`: the frame returns what the branches return,
/// not the expression itself (their values are collected separately).
fn is_branching(e: &Expr) -> bool {
    matches!(
        e.kind,
        ExprKind::Block(_) | ExprKind::If { .. } | ExprKind::IfLet { .. } | ExprKind::Match { .. }
    )
}

impl<'a> Collector<'a> {
    fn new(fd: Option<&'a FnDecl>) -> Self {
        let mut decls = Vec::new();
        let mut forbids = Vec::new();
        let (generics, receiver_type) = match fd {
            Some(fd) => {
                for p in &fd.params {
                    decls.push(Decl {
                        name: p.name.clone(),
                        span: p.span,
                        mutable: p.is_mut,
                        is_param: true,
                        ty: Some(p.ty.clone()),
                        init: None,
                        src: None,
                        depth: 0,
                        proj: Vec::new(),
                    });
                    forbid_refs(&p.ty, &mut forbids);
                }
                if let Some(r) = &fd.return_type {
                    forbid_refs(r, &mut forbids);
                }
                // `[E forbid Exclusive Db]`: the bound of a row variable.
                for g in &fd.generics {
                    for f in &g.forbid {
                        forbids.push((f, f));
                    }
                }
                (
                    fd.generics.clone(),
                    fd.receiver.as_ref().map(|r| TypeRef::Named {
                        path: vec![r.type_name.clone()],
                        generics: vec![],
                        span: r.span,
                    }),
                )
            }
            None => (Vec::new(), None),
        };
        Collector {
            frame: Frame {
                same_owner_edges: HashSet::new(),
                thread_sites: Vec::new(),
                decls,
                closures: Vec::new(),
                boundaries: Vec::new(),
                groups: Vec::new(),
                loops: Vec::new(),
                uses: Vec::new(),
                generics,
                receiver_type,
                returns: Vec::new(),
                scopes: Vec::new(),
                values: Vec::new(),
                sends: Vec::new(),
                throws: Vec::new(),
                fail_handlers: Vec::new(),
                receiver_uses: Vec::new(),
            },
            sites: Vec::new(),
            storage_bindings: None,
            // D172 offloads the entire function body to the blocking pool.
            bd: fd.filter(|f| f.blocking_attr).map(|_| "#thread(pool)"),
            withs_stack: Vec::new(),
            forbids,
            fd,
            tail_return: true,
        }
    }

    fn note_decls(&mut self, pat: &Pattern, init: Option<&'a Expr>, src: Option<Src<'a>>, force_mut: bool, depth: usize) {
        self.note_decls_ty(pat, init, src, force_mut, depth, None)
    }

    /// `ty`: the annotation of the `let`, when the pattern binds one name.
    /// The type of a local IS its annotation (plan 279 P15, registry 221.1
    /// defect №1): a local annotated `fn() forbid Exclusive -> ()` is read
    /// by that row like a parameter is.
    #[allow(clippy::too_many_arguments)]
    fn note_decls_ty(
        &mut self,
        pat: &Pattern,
        init: Option<&'a Expr>,
        src: Option<Src<'a>>,
        force_mut: bool,
        depth: usize,
        ty: Option<TypeRef>,
    ) {
        let mut names = Vec::new();
        pattern_paths(pat, &mut names);
        // `Some(x) = rx.recv()` binds the element inside a nested pattern; a
        // plain `x = rx.recv()` binds the WHOLE received value. A loop
        // variable is the element either way.
        let src = match src {
            Some(Src::Recv(_)) if pattern_ident(pat).is_some() => None,
            other => other,
        };
        for (name, span, is_mut, proj) in names {
            self.frame.decls.push(Decl {
                name,
                span,
                mutable: is_mut || force_mut,
                is_param: false,
                ty: ty.clone(),
                init,
                src,
                depth,
                // `ty` is the annotation of the whole value here; for an
                // `Ident` pattern that IS the name, for any other pattern
                // `decl_ty` projects it along `proj`.
                proj,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn note_closure(
        &mut self,
        span: Span,
        free: HashSet<String>,
        bound: Option<Span>,
        bound_name: Option<String>,
        immediate: bool,
        returned: bool,
    ) {
        self.frame.closures.push(ClosureInfo {
            span,
            handler_operation: false,
            free: free.into_iter().collect(),
            bound,
            bound_name,
            immediate,
            returned,
        });
    }

    fn note_closure_expr(&mut self, e: &'a Expr, bound: Option<Span>, bound_name: Option<String>, role: Role) {
        // A let-binding records its closure before visiting the initializer.
        // Walking the same expression must retain the declaration and name,
        // rather than registering an anonymous twin at the same span.
        if self.frame.closures.last().is_some_and(|c| c.bound.is_some() && c.span == e.span) {
            return;
        }
        let mut free = HashSet::new();
        super::capture_scan_expr(e, &mut HashSet::new(), &mut free);
        self.note_closure(e.span, free, bound, bound_name, role == Role::Call, role == Role::Return);
    }

    fn block(&mut self, b: &'a Block, ic: usize) {
        self.frame.scopes.push(b.span);
        for s in &b.stmts {
            let first = self.frame.decls.len();
            self.stmt(s, ic);
            let Some(bindings) = &mut self.storage_bindings else { continue };
            match s {
                Stmt::Let(d) => {
                    let scope = Span { start: d.value.span.end, ..b.span };
                    for decl in &self.frame.decls[first..] {
                        if decl.init.is_some_and(|init| std::ptr::eq(init, &d.value)) {
                            let init = (!decl.mutable && decl.proj.is_empty()).then_some(&d.value);
                            bindings.push(receiver::Binding { name: decl.name.clone(), scope, init, depth: ic });
                        }
                    }
                }
                Stmt::Const(d) => bindings.push(receiver::Binding::shadow(
                    &d.name, Span { start: d.span.end, ..b.span },
                )),
                Stmt::ConsumeScope { result: Some(d), span, .. } => bindings.push(receiver::Binding::shadow(
                    &d.name, Span { start: span.end, ..b.span },
                )),
                _ => {}
            }
        }
        if let Some(t) = &b.trailing {
            // The trailing expression of the frame's own body is what the
            // fn returns; inside a nested body — or in a branch that
            // produces no value — it is an ordinary read.
            let own = ic == 0 && self.tail_return;
            let role = if own { Role::Return } else { Role::Read };
            if own {
                self.frame.returns.push(t);
            }
            self.expr(t, role, ic);
        }
    }

    fn throw_value(&mut self, value: &'a Expr, ic: usize) {
        self.frame.throws.push(value);
        self.expr(value, Role::Read, ic);
    }

    fn stmt(&mut self, s: &'a Stmt, ic: usize) {
        match s {
            Stmt::Let(d) => {
                let bound_name = pattern_ident(&d.pattern).map(|s| s.to_string());
                self.note_decls_ty(&d.pattern, Some(&d.value), None, d.mutable, ic, d.ty.clone());
                if is_closure_lit(&d.value) {
                    // The closure is bound by the declaration of its name.
                    let bound = if bound_name.is_some() { self.frame.decls.last().map(|x| x.span) } else { None };
                    self.note_closure_expr(&d.value, bound, bound_name, Role::Read);
                }
                if let Some(ty) = &d.ty {
                    forbid_refs(ty, &mut self.forbids);
                }
                self.expr(&d.value, Role::Read, ic);
            }
            Stmt::Expr(e) => self.expr(e, Role::Read, ic),
            Stmt::Assign { target, value, .. } => {
                if let ExprKind::Member { obj, name } = &target.kind {
                    self.sites.push(Site::FieldAssign { obj, field: name, value });
                } else {
                    self.sites.push(Site::LocalAssign { target, value });
                }
                self.expr(target, Role::Mut, ic);
                self.expr(value, Role::Read, ic);
            }
            Stmt::TupleAssign { lhs, rhs, .. } => {
                for (target, value) in lhs.iter().zip(rhs) {
                    self.sites.push(Site::LocalAssign { target, value });
                }
                for e in lhs {
                    self.expr(e, Role::Mut, ic);
                }
                for e in rhs {
                    self.expr(e, Role::Read, ic);
                }
            }
            Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
                if let Some(v) = value {
                    // A `return` of the frame itself hands its value over;
                    // one written in a nested body does not.
                    let role = if ic == 0 { Role::Return } else { Role::Read };
                    if ic == 0 {
                        self.frame.returns.push(v);
                    }
                    self.expr(v, role, ic);
                }
            }
            Stmt::Throw { value, .. } => self.throw_value(value, ic),
            Stmt::Defer { body, outcome_binding, .. } => {
                self.shadow_storage(body.span, outcome_binding.iter().map(String::as_str));
                self.expr(body, Role::Read, ic + 1);
            }
            Stmt::ConsumeScope { binding, init, body, .. } => {
                // The binding becomes visible at the opening brace, not
                // after the full statement. Keep its extent in this block.
                self.frame.decls.push(Decl {
                    name: binding.clone(),
                    span: Span { end: body.span.start, ..body.span },
                    mutable: true,
                    is_param: false,
                    ty: None,
                    init: Some(init),
                    src: None,
                    depth: ic,
                    proj: Vec::new(),
                });
                self.shadow_storage(body.span, std::iter::once(binding.as_str()));
                self.expr(init, Role::Read, ic);
                self.block(body, ic);
            }
            Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => self.expr(expr, Role::Read, ic),
            // Constants, control transfer and proof steps carry no fn value
            // that crosses anything.
            Stmt::Const(_) | Stmt::ConsumeReceiver(_) | Stmt::Continue(_) => {}
            Stmt::Apply { .. } | Stmt::Calc { .. } | Stmt::Reveal { .. } => {}
        }
    }

    fn shadow_storage(&mut self, scope: Span, names: impl Iterator<Item = &'a str>) {
        if let Some(bindings) = &mut self.storage_bindings {
            bindings.extend(names.map(|name| receiver::Binding::shadow(name, scope)));
        }
    }

    fn fn_sig_body(&mut self, sb: &'a FnSigBody, ic: usize) {
        self.shadow_storage(sb.span, sb.params.iter().map(|p| p.name.as_str()));
        for p in &sb.params {
            forbid_refs(&p.ty, &mut self.forbids);
        }
        match &sb.body {
            FnBody::Expr(e) => self.expr(e, Role::Read, ic + 1),
            FnBody::Block(b) => self.block(b, ic + 1),
            FnBody::External => {}
        }
    }

    /// A branch of an `if` / `match` written in `role`: its trailing
    /// expression is the frame's return value only when the branching
    /// expression itself is (`role == Role::Return`) and the branch
    /// produces a value.
    fn branch(&mut self, b: &'a Block, role: Role, ic: usize, produces_value: bool) {
        let saved = self.tail_return;
        self.tail_return = saved && role == Role::Return && produces_value;
        self.block(b, ic);
        self.tail_return = saved;
    }

    /// The same for a branch written as one expression.
    fn branch_expr(&mut self, e: &'a Expr, role: Role, ic: usize) {
        let own = role == Role::Return && ic == 0 && self.tail_return;
        if own {
            self.frame.returns.push(e);
        }
        self.expr(e, if own { Role::Return } else { Role::Read }, ic);
    }

    fn else_(&mut self, e: &'a Option<ElseBranch>, role: Role, ic: usize) {
        match e {
            Some(ElseBranch::Block(b)) => self.branch(b, role, ic, true),
            Some(ElseBranch::If(x)) => self.expr(x, role, ic),
            None => {}
        }
    }

    /// A fiber boundary is entered: the handlers of every `with` block open
    /// around it are judged, once each.
    fn task_boundary(&self, mode: Option<crate::ast::TaskPlacement>, plain: &'static str) -> &'static str {
        use crate::ast::TaskPlacement::*;
        match mode {
            None => plain,
            Some(Main) => "#thread(main)",
            Some(Same) if self.bd == Some("#thread(main)") || (self.bd.is_none()
                && self.fd.is_some_and(|fd| owner::main_thread(fd)
                    || (fd.name == "main" && fd.receiver.is_none()))) => "#thread(main)",
            Some(Same) => "#thread(same)",
            Some(New) => "#thread(new)",
            Some(Pool) => "#thread(pool)",
        }
    }

    fn placed_boundary(&mut self, span: Span, mode: Option<crate::ast::TaskPlacement>,
                       plain: &'static str) -> &'static str {
        use crate::ast::TaskPlacement::*;
        let target = self.task_boundary(mode, plain);
        if mode == Some(Same) || (mode == Some(Main)
            && self.task_boundary(Some(Same), plain) == "#thread(main)") {
            self.frame.same_owner_edges.insert(span);
        }
        target
    }

    fn enter_boundary(&mut self, span: Span) {
        self.frame.boundaries.push(span);
        self.sites.push(Site::Boundary { span, withs: self.withs_stack.clone() });
    }

    fn expr(&mut self, e: &'a Expr, role: Role, ic: usize) {
        if matches!(e.kind, ExprKind::RecordLit { .. } | ExprKind::Call { .. } | ExprKind::Ident(_)
            | ExprKind::Unary { op: crate::ast::UnOp::AddrOf | crate::ast::UnOp::RawAddrOf, .. }
            | ExprKind::RefArg(_)) {
            self.frame.thread_sites.push((e, self.bd));
        }
        match &e.kind {
            ExprKind::For { .. } | ExprKind::Loop { .. } | ExprKind::While { .. }
            | ExprKind::WhileLet { .. } => self.frame.loops.push(e.span),
            ExprKind::Supervised { body, .. } => self.frame.groups.push(body.span),
            _ => {}
        }
        // `Role::Return` is the frame's own: a `return` written in a nested
        // body hands its value to that body, not out of the frame.
        let role = if role == Role::Return && ic != 0 { Role::Read } else { role };
        if role != Role::Call && matches!(e.kind, ExprKind::Ident(_) | ExprKind::Path(_) | ExprKind::Member { .. }) {
            self.frame.values.push(e);
        }
        match &e.kind {
            ExprKind::Ident(name) => {
                self.frame.uses.push(Use { name: name.clone(), id: e.id, span: e.span, role, depth: ic, boundary: self.bd });
            }
            ExprKind::SelfAccess => self.frame.receiver_uses.push((e.span, self.bd.is_some())),
            ExprKind::ClosureLight { params, body } => {
                self.shadow_storage(e.span, params.iter().map(|p| p.name.as_str()));
                self.note_closure_expr(e, None, None, role);
                match body {
                    ClosureBody::Expr(be) => self.expr(be, Role::Read, ic + 1),
                    ClosureBody::Block(bb) => self.block(bb, ic + 1),
                }
            }
            ExprKind::ClosureFull(sb) => {
                self.note_closure_expr(e, None, None, role);
                self.fn_sig_body(sb, ic);
            }
            ExprKind::Lambda { params, body, .. } => {
                self.shadow_storage(e.span, params.iter().map(|p| p.name.as_str()));
                self.note_closure_expr(e, None, None, role);
                self.expr(body, Role::Read, ic + 1);
            }
            // Owner's decision 2026-12-08, п.3 (plan 279 P13): the captures
            // of a `effect X { .. }` literal are judged by the same table
            // as a closure's — the handler of a `with` around a boundary
            // runs in the fiber of the failing operation (D441 §3). The
            // literal is installed, so it always outlives its creation.
            ExprKind::HandlerLit { methods, .. } => {
                let mut free = HashSet::new();
                for m in methods {
                    let mut shadow: HashSet<String> = m.params.iter().map(|p| p.name.clone()).collect();
                    match &m.body {
                        HandlerMethodBody::Block(bb) => super::capture_scan_block(bb, &mut shadow, &mut free),
                        HandlerMethodBody::Expr(be) => super::capture_scan_expr(be, &mut shadow, &mut free),
                    }
                }
                self.note_closure(e.span, free, None, None, false, role == Role::Return);
                if let Some(closure) = self.frame.closures.last_mut() {
                    closure.handler_operation = true;
                }
                for m in methods {
                    let span = match &m.body {
                        HandlerMethodBody::Expr(be) => be.span,
                        HandlerMethodBody::Block(bb) => bb.span,
                    };
                    self.shadow_storage(span, m.params.iter().map(|p| p.name.as_str()));
                    match &m.body {
                        HandlerMethodBody::Expr(be) => self.expr(be, Role::Read, ic + 1),
                        HandlerMethodBody::Block(bb) => self.block(bb, ic + 1),
                    }
                }
            }
            ExprKind::ProtocolLit { methods, .. } => {
                for m in methods {
                    let span = match &m.body {
                        HandlerMethodBody::Expr(be) => be.span,
                        HandlerMethodBody::Block(bb) => bb.span,
                    };
                    self.shadow_storage(span, m.params.iter().map(|p| p.name.as_str()));
                    match &m.body {
                        HandlerMethodBody::Expr(be) => self.expr(be, Role::Read, ic + 1),
                        HandlerMethodBody::Block(bb) => self.block(bb, ic + 1),
                    }
                }
            }
            ExprKind::Call { func, args, trailing } => {
                let member = match &func.kind {
                    ExprKind::Member { obj, name } => Some((&**obj, name.as_str())),
                    _ => None,
                };
                let trailing_fn = match trailing {
                    Some(Trailing::Fn(fsb)) => Some(fsb.span),
                    _ => None,
                };
                self.sites.push(Site::Call {
                    id: e.id,
                    call: e,
                    withs: self.withs_stack.clone(),
                    func,
                    args: args.iter().map(|a| a.expr()).collect(),
                    trailing_fn,
                    bd: self.bd,
                    member,
                });
                self.expr(func, Role::Call, ic);
                for a in args {
                    let x = a.expr();
                    let arg_role = if matches!(x.kind, ExprKind::Ident(_)) && !a.is_spread() {
                        Role::Arg
                    } else {
                        Role::Read
                    };
                    self.expr(x, arg_role, ic);
                }
                if let Some(t) = trailing {
                    match t {
                        Trailing::Block(b) => self.block(b, ic + 1),
                        Trailing::Fn(fsb) => {
                            let mut free = HashSet::new();
                            super::capture_scan_fn_sig_body(fsb, &mut HashSet::new(), &mut free);
                            self.note_closure(fsb.span, free, None, None, false, false);
                            self.fn_sig_body(fsb, ic);
                        }
                        Trailing::LegacyBlockWithParams(_) => {}
                    }
                }
            }
            ExprKind::Member { obj, .. } => {
                let obj_role = match role {
                    Role::Call => Role::Receiver,
                    Role::Mut => Role::Mut,
                    _ => Role::Read,
                };
                self.expr(obj, obj_role, ic);
            }
            ExprKind::Index { obj, index } => {
                self.expr(obj, if role == Role::Mut { Role::Mut } else { Role::Read }, ic);
                self.expr(index, Role::Read, ic);
            }
            ExprKind::TurboFish { base, .. } => self.expr(base, Role::Read, ic),
            ExprKind::Unary { operand, .. }
            | ExprKind::Try(operand)
            | ExprKind::Bang(operand)
            | ExprKind::RefArg(operand) => self.expr(operand, Role::Read, ic),
            ExprKind::Binary { left, right, .. } | ExprKind::Coalesce(left, right) => {
                self.expr(left, Role::Read, ic);
                self.expr(right, Role::Read, ic);
            }
            ExprKind::As(x, _) | ExprKind::Is(x, _) => self.expr(x, Role::Read, ic),
            // An `if` / `match` that is what the frame returns: the frame
            // returns the value of every branch that produces one (plan 279
            // P15 — the expression itself is not a value of the frame).
            // A then-branch without an `else` produces no value.
            ExprKind::If { cond, then, else_ } => {
                self.expr(cond, Role::Read, ic);
                let as_value = matches!(else_, Some(_));
                self.branch(then, role, ic, as_value);
                self.else_(else_, role, ic);
            }
            ExprKind::IfLet { pattern, scrutinee, guard, then, else_ } => {
                self.frame.scopes.push(Span { end: then.span.end, ..e.span });
                self.note_decls(pattern, None, Some(Src::Recv(scrutinee)), false, ic);
                self.expr(scrutinee, Role::Read, ic);
                if let Some(g) = guard {
                    self.expr(g, Role::Read, ic);
                }
                let as_value = matches!(else_, Some(_));
                self.branch(then, role, ic, as_value);
                self.else_(else_, role, ic);
            }
            ExprKind::Match { scrutinee, arms } => {
                self.expr(scrutinee, Role::Read, ic);
                for arm in arms {
                    self.frame.scopes.push(arm.span);
                    self.note_decls(&arm.pattern, None, Some(Src::Recv(scrutinee)), false, ic);
                    if let Some(g) = &arm.guard {
                        self.expr(g, Role::Read, ic);
                    }
                    match &arm.body {
                        MatchArmBody::Expr(e2) => self.branch_expr(e2, role, ic),
                        MatchArmBody::Block(b) => self.branch(b, role, ic, true),
                    }
                }
            }
            ExprKind::For { pattern, iter, body, .. } => {
                self.note_decls(pattern, None, Some(Src::Iter(iter)), false, ic);
                self.expr(iter, Role::Read, ic);
                self.block(body, ic);
            }
            ExprKind::ParallelFor { pattern, iter, body, .. } => {
                self.note_decls(pattern, None, Some(Src::Iter(iter)), false, ic);
                self.expr(iter, Role::Read, ic);
                self.enter_boundary(e.span);
                let saved = self.bd;
                self.bd = Some("parallel for");
                self.block(body, ic + 1);
                self.bd = saved;
            }
            ExprKind::While { cond, body, .. } => {
                self.expr(cond, Role::Read, ic);
                self.block(body, ic);
            }
            ExprKind::WhileLet { pattern, scrutinee, guard, body, .. } => {
                self.frame.scopes.push(Span { end: body.span.end, ..e.span });
                self.note_decls(pattern, None, Some(Src::Recv(scrutinee)), false, ic);
                self.expr(scrutinee, Role::Read, ic);
                if let Some(g) = guard {
                    self.expr(g, Role::Read, ic);
                }
                self.block(body, ic);
            }
            ExprKind::Loop { body, .. } => self.block(body, ic),
            ExprKind::Select { arms } => {
                for arm in arms {
                    match &arm.op {
                        SelectOp::Recv { binding, chan, .. } => {
                            if let Some(n) = binding {
                                self.frame.decls.push(Decl {
                                    name: n.clone(),
                                    span: arm.span,
                                    mutable: false,
                                    is_param: false,
                                    ty: None,
                                    init: None,
                                    src: Some(Src::Chan(chan)),
                                    depth: ic,
                                    proj: Vec::new(),
                                });
                            }
                            self.expr(chan, Role::Read, ic);
                        }
                        SelectOp::Send { chan, value } => {
                            self.frame.sends.push(value);
                            self.expr(chan, Role::Read, ic);
                            self.expr(value, Role::Read, ic);
                        }
                        SelectOp::Default => {}
                    }
                    if let Some(g) = &arm.guard {
                        self.expr(g, Role::Read, ic);
                    }
                    self.block(&arm.body, ic);
                }
            }
            ExprKind::With { bindings, body } => {
                let open = self.withs_stack.len();
                for b in bindings {
                    if effect_name(&b.effect) == Some("Fail") {
                        owner::note_catch(&mut self.frame, b, body.span, ic);
                    }
                    let id = b.handler.span;
                    self.withs_stack.push(id);
                    self.sites.push(Site::Handler { handler: &b.handler, with: id });
                    self.expr(&b.handler, Role::Read, ic);
                    if is_closure_lit(&b.handler) {
                        if let Some(closure) = self.frame.closures.iter_mut()
                            .find(|closure| closure.span == b.handler.span) {
                            closure.handler_operation = true;
                        }
                    }
                }
                self.block(body, ic);
                self.withs_stack.truncate(open);
            }
            ExprKind::Spawn(inner) => {
                self.enter_boundary(e.span);
                let saved = self.bd;
                let mode = match &inner.kind {
                    ExprKind::Block(b) => b.placement,
                    _ => None,
                };
                self.bd = Some(self.placed_boundary(e.span, mode, "spawn"));
                self.expr(inner, Role::Read, ic + 1);
                self.bd = saved;
            }
            ExprKind::Detach(b) => {
                self.enter_boundary(e.span);
                let saved = self.bd;
                self.bd = Some(self.placed_boundary(e.span, b.placement, "detach"));
                self.block(b, ic + 1);
                self.bd = saved;
            }
            // `blocking` is not a boundary of D493 (plan 279, "Границы").
            ExprKind::Blocking(b) => self.block(b, ic + 1),
            ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
                if let Some(c) = cancel {
                    self.expr(c, Role::Read, ic);
                }
                if let Some(d) = deadline {
                    self.expr(&d.expr, Role::Read, ic);
                }
                if let Some(o) = on_timeout {
                    self.expr(o, Role::Read, ic);
                }
                self.block(body, ic);
            }
            ExprKind::Block(b) => self.branch(b, role, ic, true),
            ExprKind::ArrayLit(elems) => {
                for el in elems {
                    match el {
                        ArrayElem::Item(x) | ArrayElem::Spread(x) => self.expr(x, Role::Read, ic),
                    }
                }
            }
            ExprKind::MapLit { elems, .. } => {
                for el in elems {
                    match el {
                        MapElem::Pair(k, v) => {
                            self.expr(k, Role::Read, ic);
                            self.expr(v, Role::Read, ic);
                        }
                        MapElem::Spread(x) => self.expr(x, Role::Read, ic),
                    }
                }
            }
            ExprKind::TupleLit(items) => {
                for x in items {
                    self.expr(x, Role::Read, ic);
                }
            }
            ExprKind::RecordLit { type_name, fields, .. } => {
                if let Some(t) = type_name.as_ref().and_then(|p| p.last()) {
                    for f in fields {
                        if let Some(v) = &f.value {
                            self.sites.push(Site::RecordField { type_name: t, field: &f.name, value: v });
                        }
                    }
                }
                for f in fields {
                    if let Some(v) = &f.value {
                        self.expr(v, Role::Read, ic);
                    } else {
                        self.frame.uses.push(Use {
                            name: f.name.clone(),
                            id: ExprId::UNSET,
                            span: f.span,
                            role: Role::Read,
                            depth: ic,
                            boundary: self.bd,
                        });
                    }
                }
            }
            ExprKind::InterpolatedStr { parts } => {
                for p in parts {
                    if let InterpStrPart::Expr { expr, .. } = p {
                        self.expr(expr, Role::Read, ic);
                    }
                }
            }
            ExprKind::Throw(x) => self.throw_value(x, ic),
            ExprKind::Interrupt(v) => {
                if let Some(x) = v {
                    self.expr(x, Role::Read, ic);
                }
            }
            ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => self.block(body, ic),
            ExprKind::Range { start, end, .. } => {
                if let Some(s) = start {
                    self.expr(s, Role::Read, ic);
                }
                if let Some(x) = end {
                    self.expr(x, Role::Read, ic);
                }
            }
            ExprKind::Forall { body, .. } | ExprKind::Exists { body, .. } => self.expr(body, Role::Read, ic),
            ExprKind::TaggedTemplate { tag, args, .. } => {
                self.expr(tag, Role::Read, ic);
                for x in args {
                    self.expr(x, Role::Read, ic);
                }
            }
            // Literals, `self`, type paths: nothing to record.
            _ => {}
        }
    }
}

// ============================================================================
// The judge
// ============================================================================

/// Marker requirements of all possible returns of a factory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RetVerdict {
    Known(Marks),
    Bounded(Marks),
    Unknown,
}

impl RetVerdict {
    fn row(self) -> Option<Row> {
        match self {
            Self::Known(marked) => Some(Row::Exact { marked }),
            Self::Bounded(possible) => {
                let missing: Vec<_> = markers().iter().copied().filter(|name| match *name {
                    "Exclusive" => possible.exclusive,
                    "SameThread" => possible.same_thread,
                    "MainThread" => possible.main_thread,
                    _ => true,
                }).collect();
                Some(Row::Slot {
                    proven: missing.is_empty(),
                    missing,
                    what: "the possible returns of a visible factory".to_string(),
                    param: None,
                })
            }
            Self::Unknown => None,
        }
    }
}

/// One item of the module, collected: what a judge reads.
struct Collected<'a> {
    fd: Option<&'a FnDecl>,
    frame: Frame<'a>,
    sites: Vec<Site<'a>>,
}

/// Everything every judge of the module shares.
struct JudgeCtx<'a> {
    operation_markers: &'a HashMap<Span, super::operation_requirements::Effects>,
    type_decls: &'a HashMap<String, &'a TypeDecl>,
    fn_decls: &'a HashMap<String, Vec<&'a FnDecl>>,
    resolved_types: &'a HashMap<ExprId, super::ResolvedType>,
    targets: HashMap<ExprId, &'a FnDecl>,
    resolved: &'a HashMap<ExprId, Span>,
    by_span: HashMap<Span, &'a FnDecl>,
    static_pack_params: &'a HashMap<Span, HashMap<String, Span>>,
    affine: HashSet<Span>,
    /// Calls whose resolved target requires `SameThread` with THESE actuals
    /// (D493 §3: «для вызываемого параметра требование зависит от
    /// фактического значения»). The callee's declaration alone is not marked.
    same_thread_calls: owner::CallMarks,
    /// The named fns requiring `SameThread` with NO actual written — every
    /// call of them is in `same_thread_calls`, and so is their value.
    same_thread_decls: HashSet<Span>,
    isolated: HashSet<ExprId>,
    launches: HashSet<ExprId>,
    all: &'a [Collected<'a>],
    /// A named fn's declaration, by address, to its collected frame.
    frame_of: HashMap<usize, usize>,
    verdicts: std::cell::RefCell<HashMap<(usize, bool), RetVerdict>>,
    judging: std::cell::RefCell<Vec<usize>>,
}

struct Judge<'a> {
    /// Only a synchronous parameter check can inspect a visible factory body.
    /// Boundary checks always read the declared result slot (D493, No. 2719).
    inspect_factory_bodies: bool,
    /// Actual callable arguments indexed by declaration, local to this invocation.
    actuals: HashMap<usize, Row>,
    instance: owner::Instance,
    f: &'a Frame<'a>,
    cx: &'a JudgeCtx<'a>,
    marked: std::cell::RefCell<HashMap<Span, Marks>>,
    marking: std::cell::RefCell<Vec<Span>>,
    judged_handlers: HashSet<WithId>,
    // Sites refused because the value's row carries `Exclusive`.
    row_exclusive: HashSet<Span>,
    errors: Vec<crate::diag::Diagnostic>,
}

/// Any unknown return keeps the result unknown.
fn worst_of(vs: impl IntoIterator<Item = RetVerdict>) -> RetVerdict {
    vs.into_iter().fold(RetVerdict::Known(Marks::default()), |a, b| match (a, b) {
        (RetVerdict::Known(x), RetVerdict::Known(y)) => RetVerdict::Known(x.union(y)),
        (RetVerdict::Bounded(x), RetVerdict::Bounded(y) | RetVerdict::Known(y))
        | (RetVerdict::Known(x), RetVerdict::Bounded(y)) => RetVerdict::Bounded(x.union(y)),
        _ => RetVerdict::Unknown,
    })
}

const CURE: &str = "keep the state out of the fiber — a `#share` type (`Mutex`, `AtomicInt`), `consume`, `spawn consume` — so no marker is inferred";

impl<'a> Judge<'a> {
    // ── names and types ────────────────────────────────────────────────

    fn value_kind(&self, ty: Option<TypeRef>, mutable: bool) -> ValueKind {
        let Some(ty) = ty else {
            return if mutable { ValueKind::Undecided } else { ValueKind::UndecidedRo };
        };
        match peel_ty(&ty) {
            TypeRef::Func { .. } => ValueKind::Fn,
            TypeRef::Named { path, .. } => match path.last().map(|s| s.as_str()) {
                // A `mut` primitive is boxed to be writable from the closure:
                // an alias, not a copy.
                Some(n) if is_primitive_name(n) && !mutable => ValueKind::Primitive,
                Some(n) if is_primitive_name(n) => ValueKind::Managed,
                Some(_) => {
                    // A `mut` binding can write the value whatever its fields
                    // say — `p.n += 1` and a `mut @` method reach a field
                    // declared without `mut` (registry 221.1, plan 279 P9).
                    // D441's memberwise rule reads such a field as a read
                    // view, so for a writable capture it does not apply: the
                    // table's "`#share` type" is the audited vouch alone. A
                    // `ro` binding cannot write through the capture (the
                    // checker refuses it), so it stays on the memberwise rule.
                    let share = if mutable {
                        has_share_vouch(&ty, self.cx.type_decls, 0)
                    } else {
                        crate::protocols::share_check::is_mut_alias_safe(&ShareQ(self.cx.type_decls), &ty)
                    };
                    if share { ValueKind::Share } else { ValueKind::Managed }
                }
                None => ValueKind::Managed,
            },
            _ => ValueKind::Managed,
        }
    }

    fn decl_at(&self, name: &str, pos: usize) -> Option<usize> {
        if self.inspect_factory_bodies {
            return owner::binding(self.f, name, pos);
        }
        let mut best: Option<usize> = None;
        for (i, d) in self.f.decls.iter().enumerate() {
            if d.name == name && d.span.end <= pos {
                match best {
                    None => best = Some(i),
                    Some(b) => {
                        if self.f.decls[i].span.start > self.f.decls[b].span.start {
                            best = Some(i)
                        }
                    }
                }
            }
        }
        best
    }

    /// The type of a declaration: its annotation, else the type its value
    /// was written with, else what it was pattern-bound from.
    fn decl_ty(&self, di: usize, depth: u32) -> Option<TypeRef> {
        let d = &self.f.decls[di];
        if d.proj.is_empty() {
            if let Some(ty) = &d.ty {
                return Some(ty.clone());
            }
        }
        if depth > 16 {
            return None;
        }
        let whole = if let Some(ty) = &d.ty {
            Some(ty.clone())
        } else if let Some(init) = d.init {
            self.expr_type(init, depth + 1)
        } else {
            None
        };
        if let Some(ty) = whole {
            return self.project(&ty, &d.proj, depth);
        }
        let whole = match d.src {
            Some(Src::Recv(e)) => self.elem_of_recv(e, depth + 1),
            Some(Src::Chan(e)) => self.elem_of_seq_like(&self.expr_type(e, depth + 1)?, true),
            Some(Src::Iter(e)) => self.elem_of_seq_like(&self.expr_type(e, depth + 1)?, false),
            None => None,
        };
        self.project(&whole?, &d.proj, depth)
    }

    /// The part of `whole` a destructuring declaration bound a name as; a
    /// step this pass cannot read leaves the name unread (`None`).
    fn project(&self, whole: &TypeRef, proj: &[Proj], depth: u32) -> Option<TypeRef> {
        let mut ty = whole.clone();
        for step in proj {
            if depth > 16 {
                return None;
            }
            let peeled = peel_ty(&ty);
            ty = match (step, peeled) {
                (Proj::Tuple(i), TypeRef::Tuple(items, _)) => items.get(*i)?.clone(),
                (Proj::Tuple(i), TypeRef::Named { path, .. }) => {
                    let td = *self.cx.type_decls.get(path.last()?)?;
                    match &td.kind {
                        TypeDeclKind::NamedTuple(fields) => fields.get(*i)?.ty.clone(),
                        _ => return None,
                    }
                }
                (Proj::Tuple(_), _) => return None,
                (Proj::Payload(v, i), TypeRef::Named { path, generics, .. }) => {
                    let n = path.last()?;
                    // A declared sum: the variant's own payload.
                    if let Some(td) = self.cx.type_decls.get(n.as_str()).copied() {
                        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
                        let var = variants.iter().find(|x| x.name == *v)?;
                        let crate::ast::SumVariantKind::Tuple(ts) = &var.kind else { return None };
                        ts.get(*i)?.clone()
                    } else {
                        // The prelude `Option[T]` / `Result[T, E]`: no
                        // declaration to read, the payload is its argument.
                        match (n.as_str(), v.as_str(), i) {
                            ("Option", "Some", 0) => generics.first()?.clone(),
                            ("Result", "Ok", 0) => generics.first()?.clone(),
                            ("Result", "Err", 1) => generics.get(1)?.clone(),
                            _ => return None,
                        }
                    }
                }
                (Proj::Payload(..), _) => return None,
                (Proj::Field(name), TypeRef::Named { path, .. }) => {
                    let td = *self.cx.type_decls.get(path.last()?)?;
                    td_field_ty(td, name)?
                }
                (Proj::Field(_), _) => return None,
                (Proj::Short(_, i), TypeRef::Tuple(items, _)) => items.get(*i)?.clone(),
                (Proj::Short(name, _), TypeRef::Named { path, .. }) => {
                    let td = *self.cx.type_decls.get(path.last()?)?;
                    td_field_ty(td, name)?
                }
                (Proj::Short(..), _) => return None,
                (Proj::Elem, TypeRef::Array(inner, _)) | (Proj::Elem, TypeRef::FixedArray(_, inner, _)) => {
                    (**inner).clone()
                }
                // The rest of a slice is a slice of the same element.
                (Proj::Rest, _) => peeled.clone(),
                (Proj::Elem, TypeRef::Named { path, generics, .. }) if path.last().map(|s| s.as_str()) == Some("Vec") => {
                    generics.first()?.clone()
                }
                (Proj::Elem, _) => return None,
            };
        }
        Some(ty)
    }

    /// A type written in the source: a literal, `T { .. }`, `T[..](..)`, or
    /// the declared return of a named fn.
    fn expr_type(&self, e: &Expr, depth: u32) -> Option<TypeRef> {
        if depth > 16 {
            return None;
        }
        let span = e.span;
        match &e.kind {
            ExprKind::IntLit(_) => Some(primitive_ty("int", span)),
            ExprKind::FloatLit(_) => Some(primitive_ty("f64", span)),
            ExprKind::BoolLit(_) => Some(primitive_ty("bool", span)),
            ExprKind::StrLit(_) => Some(primitive_ty("str", span)),
            ExprKind::CharLit(_) => Some(primitive_ty("char", span)),
            ExprKind::UnitLit => Some(TypeRef::Unit(span)),
            ExprKind::Ident(name) => match self.decl_at(name, span.start) {
                Some(di) => self.decl_ty(di, depth + 1),
                // A bare name of a named fn (`ro i = clean`): the fn type,
                // its declared row included. Every overload is a fn value;
                // the first stands for the type.
                None => self.cx.fn_decls.get(name).and_then(|c| Self::fn_type(c[0], span)),
            },
            ExprKind::SelfAccess => self.f.receiver_type.clone(),
            ExprKind::Member { obj, name } => {
                let ty = self.expr_type(obj, depth + 1)?;
                // `pair.0`: the element of a pair (`Channel[T].new(cap).0`).
                if let Ok(i) = name.parse::<usize>() {
                    if let TypeRef::Tuple(items, _) = peel_ty(&ty) {
                        return items.get(i).cloned();
                    }
                }
                let td = *self.cx.type_decls.get(named_base(&ty)?)?;
                td_field_ty(td, name)
            }
            ExprKind::TurboFish { base, type_args } => Some(TypeRef::Named {
                path: vec![static_head_name(base)?.to_string()],
                generics: type_args.clone(),
                span,
            }),
            ExprKind::RecordLit { type_name: Some(p), .. } => Some(TypeRef::Named {
                path: vec![p.last()?.clone()],
                generics: vec![],
                span,
            }),
            ExprKind::Call { func, .. } => {
                // `T.new(..)` / `T[int].new(..)`: the type is the receiver.
                let head: Option<(&Expr, Vec<TypeRef>)> = match &func.kind {
                    ExprKind::Member { obj, .. } => match &obj.kind {
                        // `T[int].new(..)`
                        ExprKind::TurboFish { type_args, .. } => Some((&**obj, type_args.clone())),
                        // `T.new(..)`
                        ExprKind::Ident(n)
                            if self.decl_at(n, obj.span.start).is_none()
                                && n.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) =>
                        {
                            Some((&**obj, vec![]))
                        }
                        _ => None,
                    },
                    // `T.new(..)` written as a path
                    ExprKind::Path(p) if p.len() == 2 && p[0].chars().next().map(|c| c.is_uppercase()).unwrap_or(false) => {
                        Some((func, vec![]))
                    }
                    _ => None,
                };
                if let Some((head_expr, generics)) = head {
                    if let Some(n) = static_head_name(head_expr) {
                        // `Channel[T].new(cap)` hands out the two ends, not a
                        // `Channel` (D91): `(ChanWriter[T], ChanReader[T])`.
                        if n == "Channel" {
                            let t = generics.first()?;
                            return Some(TypeRef::Tuple(
                                vec![
                                    TypeRef::Named { path: vec!["ChanWriter".to_string()], generics: vec![t.clone()], span },
                                    TypeRef::Named { path: vec!["ChanReader".to_string()], generics: vec![t.clone()], span },
                                ],
                                span,
                            ));
                        }
                        return Some(TypeRef::Named { path: vec![n.to_string()], generics, span });
                    }
                }
                match self.callee_decl(func, None) {
                    // A method returning `@` (`get(h).post(g)` on a router)
                    // has the type of its receiver.
                    Some(fd) => match (&fd.return_type, &fd.receiver, fd.returns_receiver) {
                        (_, Some(r), true) => Some(TypeRef::Named {
                            path: vec![r.type_name.clone()],
                            generics: Vec::new(),
                            span,
                        }),
                        (Some(rt), _, _) => Some(rt.clone()),
                        _ => None,
                    },
                    None => None,
                }
            }
            ExprKind::Try(inner) | ExprKind::RefArg(inner) => self.expr_type(inner, depth + 1),
            _ => {
                if e.id.is_set() {
                    self.cx.resolved_types.get(&e.id).and_then(|rt| rt_to_typeref(rt))
                } else {
                    None
                }
            }
        }
    }

    /// The fn type a named fn is written with: `fn(clean) -> T`.
    fn fn_type(fd: &FnDecl, span: Span) -> Option<TypeRef> {
        Some(TypeRef::Func {
            param_isolation: crate::ast::ParamIsolation::for_signature(&fd.params),
            return_isolated: fd.return_isolated,
            params: fd.params.iter().map(|p| p.ty.clone()).collect(),
            effects: fd.effects.clone(),
            return_type: fd.return_type.clone().map(Box::new),
            extern_abi: None,
            forbid: Vec::new(),
            span,
        })
    }

    /// `rx.recv()` → the element row of `rx`'s channel.
    fn elem_of_recv(&self, e: &Expr, depth: u32) -> Option<TypeRef> {
        let ExprKind::Call { func, .. } = &e.kind else { return None };
        let ExprKind::Member { obj, name } = &func.kind else { return None };
        if !matches!(name.as_str(), "recv" | "try_recv" | "recv_timeout") {
            return None;
        }
        let ty = self.expr_type(obj, depth)?;
        self.elem_of_seq_like(&ty, true)
    }

    /// The element of `Channel[T]` (or a `Chan*` endpoint) — and of a slice
    /// / `Vec[T]` when `seq` is set.
    fn elem_of_seq_like(&self, ty: &TypeRef, channel: bool) -> Option<TypeRef> {
        match peel_ty(ty) {
            TypeRef::Array(inner, _) if !channel => Some((**inner).clone()),
            TypeRef::Named { path, generics, .. } => {
                let n = path.last()?;
                if (channel && is_channel_name(n)) || (!channel && n == "Vec") {
                    generics.first().cloned()
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// The named fn a call resolves to by name and arity.
    fn callee_decl(&self, func: &Expr, argc: Option<usize>) -> Option<&'a FnDecl> {
        if let Some(fd) = self.cx.targets.get(&func.id) {
            return Some(*fd);
        }
        let (name, recv): (&str, Option<String>) = match &func.kind {
            ExprKind::TurboFish { base, .. } => return self.callee_decl(base, argc),
            ExprKind::Ident(n) => {
                if self.decl_at(n, func.span.start).is_some() {
                    return None;
                }
                (n.as_str(), None)
            }
            ExprKind::Path(p) => {
                // `Type.method(..)` written as a path.
                if p.len() == 2 && p[0].chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
                    (p[1].as_str(), Some(p[0].to_string()))
                } else {
                    (p.last()?.as_str(), None)
                }
            }
            ExprKind::Member { obj, name } => {
                // A static method `Type.name` or a method on the receiver.
                match &obj.kind {
                    ExprKind::SelfAccess => (name.as_str(), self.f.receiver_type.as_ref().and_then(named_base).map(|s| s.to_string())),
                    ExprKind::Ident(_) | ExprKind::Path(_) => {
                        let t = static_head_name(obj)?;
                        // A local receiver (`router.get(h)`) is typed like any
                        // other expression; a type name is a static method.
                        // Unknown type of the local: no method is resolved —
                        // a free fn of the same name must not answer for it.
                        let recv = match self.decl_at(t, obj.span.start) {
                            Some(_) => self.expr_type(obj, 0),
                            None => None,
                        };
                        let recv = match recv.as_ref().and_then(named_base) {
                            Some(rt) => Some(rt.to_string()),
                            None if self.decl_at(t, obj.span.start).is_none() => Some(t.to_string()),
                            None => return None,
                        };
                        (name.as_str(), recv)
                    }
                    // Any other receiver expression (`get(h).post(g)`): the
                    // method is found by the type of the expression; an
                    // unreadable one resolves nothing.
                    _ => {
                        (name.as_str(), Some(self.expr_type(obj, 0).as_ref().and_then(named_base)?.to_string()))
                    }
                }
            }
            _ => return None,
        };
        let candidates = self.cx.fn_decls.get(name)?;
        let recv = recv.as_deref();
        let mut matching = candidates.iter().copied().filter(|fd| match recv {
            Some(t) => fd.receiver.as_ref().is_some_and(|r| r.type_name == t),
            None => fd.receiver.is_none(),
        });
        let Some(n) = argc else { return matching.next() };
        // Without a resolved target, preserve the exact-arity lookup. Only
        // infer a shorter call when defaults identify a unique declaration.
        if let Some(fd) = matching.clone().find(|fd| fd.params.len() == n) {
            return Some(fd);
        }
        let mut optional = matching.filter(|fd| {
            n < fd.params.len() && fd.params[n..].iter().all(|p| p.default.is_some())
        });
        let fd = optional.next()?;
        optional.next().is_none().then_some(fd)
    }

    fn row_of_decl(&self, di: usize, depth: u32) -> Option<Row> {
        if let Some(row) = self.actuals.get(&di) {
            return Some(row.clone());
        }
        let d = &self.f.decls[di];
        // An initializer is no longer an exact description after a write.
        // Fall back to the slot contract, checked on every assignment.
        if d.mutable && self.cx.all[self.instance.frame].sites.iter().any(|site| {
            let Site::LocalAssign { target, .. } = site else { return false };
            matches!(&target.kind, ExprKind::Ident(name) if self.decl_at(name, target.span.start) == Some(di))
        }) {
            return d.ty.as_ref().and_then(|ty| {
                slot_of_type(ty, self.cx.type_decls, &self.f.generics, "a reassigned binding")
            }).or_else(|| d.init.and_then(|e| self.resolved_fn_slot(e, "a reassigned binding")));
        }
        if d.is_param {
            let frame = &self.cx.all[self.instance.frame];
            if let Some(origin) = frame.fd
                .and_then(|fd| self.cx.static_pack_params.get(&fd.span))
                .and_then(|origins| origins.get(&d.name))
                .and_then(|span| self.cx.by_span.get(span))
            {
                return Some(Row::Exact { marked: self.decl_marked(origin) });
            }
        }
        if let Some(ty) = &d.ty {
            let what = if d.is_param {
                format!("parameter `{}`", d.name)
            } else {
                format!("the local `{}`", d.name)
            };
            let row = fn_row_of_type(ty, self.cx.type_decls, &self.f.generics, what, d.is_param.then(|| d.name.clone()));
            // The annotation is a lower bound; where the value is visible in
            // this frame, its own row is the truth about it.
            if !d.is_param {
                if let Some(init) = d.init {
                    if let Some(r @ Row::Exact { .. }) = self.row_of_expr(init, depth + 1) {
                        return Some(r);
                    }
                }
            }
            return row;
        }
        if d.is_param {
            return None;
        }
        if let Some(init) = d.init {
            if let Some(r) = self.row_of_expr(init, depth + 1) {
                return Some(r);
            }
        }
        if let Some(ty) = self.decl_src_ty(di) {
            return slot_of_type(&ty, self.cx.type_decls, &self.f.generics, &format!("a value received through `{}` (a channel or a task list)", d.name));
        }
        // A local whose value this pass cannot read: fn-typed per the checker
        // — an unproven slot. Only a fn type: a local of any other type is
        // not a functional value and has no row (plan 279 П29 — before, any
        // resolved type was taken for a slot).
        let init_id = self.f.decls[di].init.and_then(|i| i.id.is_set().then_some(i.id));
        match init_id.and_then(|id| self.cx.resolved_types.get(&id)) {
            Some(super::ResolvedType::Func { .. }) => Some(Row::Slot {
                proven: false,
                missing: markers().to_vec(),
                what: format!("the local `{}`", d.name),
                param: None,
            }),
            // A name bound by a pattern out of a value built around a
            // closure (`Some(f) => f()` over `ro o = Some(|| { .. })`): the
            // pattern projects a closure this pass cannot type — an unproven
            // slot (plan 279 П29; the old `NOVA_FIBER_INDIRECT` path refused
            // this shape).
            _ if !d.proj.is_empty()
                && d.src
                    .map(|s| match s {
                        Src::Recv(e) | Src::Chan(e) | Src::Iter(e) => e,
                    })
                    .or(d.init)
                    .is_some_and(|e| self.value_holds_closure(e, 0)) =>
            {
                Some(Row::Slot {
                    proven: false,
                    missing: markers().to_vec(),
                    what: format!("the local `{}` (bound by a pattern from a value holding a closure)", d.name),
                    param: None,
                })
            }
            _ => None,
        }
    }

    /// Is `func` a closure factory written here, or a name bound to one?
    fn is_closure_factory_callee(&self, func: &Expr) -> bool {
        match &func.kind {
            ExprKind::Ident(name) => match self.decl_at(name, func.span.start) {
                Some(di) => self.f.decls[di].init.is_some_and(|i| self.is_closure_factory(i, 0)),
                None => false,
            },
            _ => self.is_closure_factory(func, 0),
        }
    }

    /// A closure literal whose body evaluates to a closure literal.
    fn is_closure_factory(&self, e: &Expr, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        match &e.kind {
            ExprKind::Lambda { body, .. } => self.is_closure_literal_or_block(body, depth + 1),
            ExprKind::ClosureLight { body, .. } => match body {
                crate::ast::ClosureBody::Expr(be) => self.is_closure_literal_or_block(be, depth + 1),
                crate::ast::ClosureBody::Block(bb) => self.block_yields_closure(bb, depth + 1),
            },
            ExprKind::ClosureFull(sb) => match &sb.body {
                crate::ast::FnBody::Expr(be) => self.is_closure_literal_or_block(be, depth + 1),
                crate::ast::FnBody::Block(bb) => self.block_yields_closure(bb, depth + 1),
                _ => false,
            },
            _ => false,
        }
    }

    fn is_closure_literal_or_block(&self, e: &Expr, depth: u32) -> bool {
        match &e.kind {
            ExprKind::Block(b) => self.block_yields_closure(b, depth),
            ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_) => true,
            _ => false,
        }
    }

    fn block_yields_closure(&self, b: &crate::ast::Block, depth: u32) -> bool {
        if let Some(t) = &b.trailing {
            return self.is_closure_literal_or_block(t, depth);
        }
        match b.stmts.last() {
            Some(crate::ast::Stmt::Expr(e)) => self.is_closure_literal_or_block(e, depth),
            _ => false,
        }
    }

    /// `holds_closure_literal`, reading through a name to what it was
    /// bound to (`o` of `ro o = Some(|| { .. })`).
    fn value_holds_closure(&self, e: &Expr, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        match &e.kind {
            ExprKind::Ident(name) => match self.decl_at(name, e.span.start) {
                Some(di) => self.f.decls[di]
                    .src
                    .map(|s| match s {
                        Src::Recv(x) | Src::Chan(x) | Src::Iter(x) => x,
                    })
                    .or(self.f.decls[di].init)
                    .is_some_and(|x| self.value_holds_closure(x, depth + 1)),
                None => false,
            },
            _ => self.holds_closure_literal(e, depth),
        }
    }

    /// Does `e` — a value expression: a call's callee and arguments, a
    /// tuple, a record — contain a closure literal? The bodies of the
    /// closures found are not entered.
    fn holds_closure_literal(&self, e: &Expr, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        match &e.kind {
            ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_) => true,
            ExprKind::Call { func, args, .. } => {
                self.holds_closure_literal(func, depth + 1)
                    || args.iter().any(|a| self.holds_closure_literal(a.expr(), depth + 1))
            }
            ExprKind::TupleLit(items) => items.iter().any(|i| self.holds_closure_literal(i, depth + 1)),
            ExprKind::RecordLit { fields, .. } => fields
                .iter()
                .any(|f| f.value.as_ref().is_some_and(|v| self.holds_closure_literal(v, depth + 1))),
            ExprKind::Try(inner) | ExprKind::RefArg(inner) => self.holds_closure_literal(inner, depth + 1),
            _ => false,
        }
    }

    fn decl_src_ty(&self, di: usize) -> Option<TypeRef> {
        let d = &self.f.decls[di];
        match d.src? {
            Src::Recv(e) => self.elem_of_recv(e, 0),
            Src::Chan(e) => {
                let ty = self.expr_type(e, 0)?;
                self.elem_of_seq_like(&ty, true)
            }
            Src::Iter(e) => {
                let ty = self.expr_type(e, 0)?;
                self.elem_of_seq_like(&ty, false)
            }
        }
    }

    fn row_of_expr(&self, e: &Expr, depth: u32) -> Option<Row> {
        if depth > 16 {
            return None;
        }
        if matches!(e.kind, ExprKind::Member { .. } | ExprKind::Ident(_)) {
            if let Some(fd) = self.cx.resolved.get(&e.id).and_then(|span| self.cx.by_span.get(span)) {
                return Some(Row::Exact { marked: self.decl_marked(fd) });
            }
        }
        match &e.kind {
            ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_) | ExprKind::Lambda { .. } => {
                Some(Row::Exact { marked: self.closure_marked(e.span) })
            }
            ExprKind::SelfAccess => slot_of_type(
                self.f.receiver_type.as_ref()?, self.cx.type_decls, &self.f.generics, "the receiver",
            ),
            ExprKind::HandlerLit { .. } => Some(Row::Exact { marked: self.closure_marked(e.span) }),
            // Plan 279 П29 (the old `NOVA_FIBER_INDIRECT` path is gone): a
            // binding this pass reads no row for — a name bound by a
            // PATTERN (`Some(f) => f()`), a param without an annotation —
            // is judged by the checker's own type: a fn type is an unproven
            // slot, anything else has no row (D493 amendment item 2: what is
            // not proven is unsafe).
            ExprKind::Ident(name) => match self.decl_at(name, e.span.start) {
                Some(di) => self.row_of_decl(di, depth)
                    .or_else(|| self.resolved_fn_slot(e, &format!("the local `{name}`"))),
                None => self.cx.fn_decls.get(name).map(|c| Row::Exact { marked: self.decl_marked(c[0]) }),
            },
            ExprKind::Path(p) => {
                let n = p.last()?;
                match self.decl_at(n, e.span.start) {
                    Some(di) => self.row_of_decl(di, depth)
                        .or_else(|| self.resolved_fn_slot(e, &format!("the local `{n}`"))),
                    None => self.cx.fn_decls.get(n).map(|c| Row::Exact { marked: self.decl_marked(c[0]) }),
                }
            }
            ExprKind::Member { obj, name } => {
                let ty = self.expr_type(obj, depth)?;
                let base = named_base(&ty)?;
                let td = *self.cx.type_decls.get(base)?;
                let fty = td_field_ty(td, name)?;
                slot_of_type(&fty, self.cx.type_decls, &self.f.generics, &format!("the field `{name}` of `{base}`"))
            }
            ExprKind::TurboFish { base, .. } => self.row_of_expr(base, depth + 1),
            ExprKind::Try(inner) | ExprKind::RefArg(inner) => self.row_of_expr(inner, depth + 1),
            ExprKind::Call { func, args, trailing } => {
                let picked = self.callee_decl(func, None);
                let declared = picked.and_then(|fd| {
                    let ret = fd.return_type.as_ref()?;
                    slot_of_type(ret, self.cx.type_decls, &fd.generics, "a factory result")
                });
                if let Some(row) = declared {
                    if self.inspect_factory_bodies {
                        if let Some(fd) = self.cx.targets.get(&func.id) {
                            let verdict = self.instantiated_return(fd, args, trailing.is_some(), depth)
                                .unwrap_or_else(|| self.verdict_of(fd));
                            if let Some(inferred) = verdict.row() {
                                return Some(inferred);
                            }
                        }
                    }
                    return Some(row);
                }
                if let Some(fd) = self.cx.targets.get(&func.id) {
                    if let Some(verdict) = self.instantiated_return(fd, args, trailing.is_some(), depth) {
                        if let Some(inferred) = verdict.row() {
                            return Some(inferred);
                        }
                        return self.resolved_fn_slot(e, "an unknown factory result");
                    }
                }
                if let Some(inferred) = self.verdict_of_call(func, picked).row() {
                    return Some(inferred);
                }
                // A callable parameter or field is opaque. Only the result
                // row constrains what comes out, never the factory's own row.
                if picked.is_none() {
                    if let Some(ty) = self.expr_type(func, depth + 1) {
                        if let Some(row) = self.factory_result(&ty, &self.f.generics) {
                            return Some(row);
                        }
                    }
                }
                // A factory of this frame — a closure whose body evaluates
                // to a closure (`ro inner = mk()` with `ro mk = || { || { .. } }`):
                // the value it hands out is a closure whose captures this pass
                // has not judged, an unproven slot (plan 279 П29; the old
                // `NOVA_FIBER_INDIRECT` path refused this shape).
                if picked.is_none() && self.is_closure_factory_callee(func) {
                    return Some(Row::Slot {
                        proven: false,
                        missing: markers().to_vec(),
                        what: "the result of a call to a closure factory".to_string(),
                        param: None,
                    });
                }
                let Some(fd) = picked else {
                    return self.resolved_fn_slot(e, "an indirect call result");
                };
                fd.return_type.as_ref()?;
                self.resolved_fn_slot(e, "a fn value returned by a call")
            }
            // A value the checker typed as a function, read through a shape
            // this pass does not walk: an unproven slot.
            _ => self.resolved_fn_slot(e, "a fn-typed value"),
        }
    }

    /// The checker's own type of `e`: a fn type is an unproven slot named
    /// `what`; anything else — no row.
    fn resolved_fn_slot(&self, e: &Expr, what: &str) -> Option<Row> {
        if !e.id.is_set() {
            return None;
        }
        match self.cx.resolved_types.get(&e.id) {
            Some(super::ResolvedType::Func { .. }) => {
                Some(Row::Slot { proven: false, missing: markers().to_vec(), what: what.to_string(), param: None })
            }
            _ => None,
        }
    }

    fn decl_marked(&self, fd: &FnDecl) -> Marks {
        Marks {
            exclusive: fd.effects.iter().any(|e| effect_name(e).as_deref() == Some("Exclusive")),
            main_thread: owner::main_thread(fd),
            same_thread: !owner::dedicated(fd)
                && (self.cx.affine.contains(&fd.span)
                    || self.cx.same_thread_decls.contains(&fd.span)),
        }
    }


    // ── Э3.б: the marker of a closure literal ──────────────────────────

    fn closure_marked(&self, span: Span) -> Marks {
        if let Some(m) = self.marked.borrow().get(&span) {
            return *m;
        }
        let Some(idx) = self.f.closures.iter().position(|c| c.span == span) else { return Marks::default() };
        if self.marking.borrow().contains(&span) {
            return Marks::default();
        }
        // A closure created earlier cannot capture one created later, so a
        // closure never waits on its own verdict here.
        self.marking.borrow_mut().push(span);
        let m = self.infer_closure(idx, None);
        self.marking.borrow_mut().pop();
        self.marked.borrow_mut().insert(span, m);
        m
    }

    fn infer_closure(&self, idx: usize, internal_boundary: Option<Span>) -> Marks {
        let c = &self.f.closures[idx];
        let mut marks = Marks::default();
        // A handler value carries its captures. Calls in an operation body
        // travel with that operation. For a boundary inside the handler,
        // retain the definition-site check for calls in that boundary.
        if !c.handler_operation || internal_boundary.is_some() {
            for site in &self.cx.all[self.instance.frame].sites {
                let Site::Call { id, func, bd, .. } = site else { continue };
                if !(c.span.start <= func.span.start && func.span.end <= c.span.end) {
                    continue;
                }
                if let Some(boundary) = internal_boundary {
                    if bd.is_none() || !(boundary.start <= func.span.start && func.span.end <= boundary.end) {
                        continue;
                    }
                }
                let main = self.cx.targets.get(&func.id).is_some_and(|fd| owner::main_thread(fd));
                let same = !self.cx.affine.is_empty()
                    && (self.cx.targets.get(&func.id).is_some_and(|fd| self.cx.affine.contains(&fd.span))
                        || self.cx.same_thread_calls.requires_owner(id, &self.instance));
                if internal_boundary.is_some() {
                    let main_placed = *bd == Some("#thread(main)");
                    marks.main_thread |= main && !main_placed;
                    marks.same_thread |= (main && !main_placed)
                        || (same && !matches!(*bd, Some("#thread(main)" | "#thread(same)" | "#thread(new)")));
                } else {
                    marks.main_thread |= main;
                    marks.same_thread |= same;
                }
            }
        }
        for name in &c.free {
            let Some(di) = self.decl_at(name, c.span.start) else { continue };
            // A captured fn value: the marker travels with it (D493 §4).
            if let Some(row) = self.row_of_decl(di, 0) {
                match row {
                    Row::Exact { marked } => marks = marks.union(marked),
                    Row::Slot { missing, .. } => marks = marks.union(Marks::from_names(&missing)),
                }
                continue;
            }
            let mutable = self.f.decls[di].mutable;
            match self.value_kind(self.decl_ty(di, 0), mutable) {
                ValueKind::Managed => {}
                // A binding of a type this pass cannot see, `ro` too.
                ValueKind::Undecided | ValueKind::UndecidedRo => { marks.exclusive = true; continue; }
                _ => continue,
            };
            if self.touched_after(di, c.span) || self.other_closure_captures(idx, di) || self.escapes(idx) {
                marks.exclusive = true;
            }
            // A returned closure leaves its frame — a `mut` parameter of
            // that frame does not: the caller's own binding holds it still,
            // and the closure writes through its capture (plan 279 P12,
            // kept by P15). A `ro` parameter is only read — by the closure,
            // and by a frame that does not touch it after the creation (a
            // touch is marked above): two readers are the table's single
            // holder (plan 279 P15, the boundary of the P12 rule).
            if c.returned && self.f.decls[di].is_param && mutable {
                marks.exclusive = true;
            }
        }
        marks
    }

    /// The frame uses the name again after the closure is created, in a way
    /// other than a read.
    fn touched_after(&self, di: usize, closure: Span) -> bool {
        let name = &self.f.decls[di].name;
        self.f.uses.iter().any(|u| {
            u.span.start >= closure.end
                && &u.name == name
                && self.decl_at(name, u.span.start) == Some(di)
                && matches!(u.role, Role::Mut | Role::Arg | Role::Receiver)
        })
    }

    /// A second closure of the same frame holds the same name.
    fn other_closure_captures(&self, idx: usize, di: usize) -> bool {
        let me = self.f.closures[idx].span;
        let name = &self.f.decls[di].name;
        self.f.closures.iter().enumerate().any(|(j, c)| {
            let inside = |outer: Span, inner: Span| outer.start <= inner.start && inner.end <= outer.end;
            j != idx
                && c.free.iter().any(|n| n == name)
                && self.decl_at(name, c.span.start) == Some(di)
                && !inside(me, c.span)
                && !inside(c.span, me)
        })
    }

    /// Does the closure outlive its creation? `bump()` — bound to a name
    /// whose every later use is a direct call in the frame — does not.
    fn escapes(&self, idx: usize) -> bool {
        let c = &self.f.closures[idx];
        let (Some(let_span), Some(name)) = (&c.bound, &c.bound_name) else {
            return !(c.immediate || c.returned);
        };
        self.f.uses.iter().any(|u| {
            if &u.name != name || u.span.start < c.span.end {
                return false;
            }
            let Some(di) = self.decl_at(name, u.span.start) else { return false };
            if self.f.decls[di].span != *let_span {
                return false;
            }
            // A call is "direct" only in the body that declared the name:
            // `bump()` written inside a `spawn` body is still one holder. The
            // value of the frame's own `return` leaves the frame, which then
            // holds nothing (`let f = || { .. }; return f`).
            let own = u.depth == self.f.decls[di].depth;
            !(own && matches!(u.role, Role::Call | Role::Return))
        })
    }

// ── what a named fn returns ─────────────────────────────────────────

/// for_frame owns fresh actuals and closure marks. Only
/// verdict_of writes the shared cache, from a frame with empty actuals.
/// Regression: spec_tests/conformance/neg/p279_relay/sequence.nv.
/// Substitute only for the resolved declaration. A summary containing actuals
/// must never enter the declaration-only cache, including its closure marks. [INV-PROPERTY]
fn call_frame(&self, fd: &'a FnDecl, args: &'a [crate::ast::CallArg], trailing: bool, depth: u32) -> Option<Judge<'a>> {
    let key = std::ptr::from_ref(fd) as usize;
    let frame = *self.cx.frame_of.get(&key)?;
    let mut callee = self.for_frame(frame);
    callee.instance = self.instance.for_call(self.cx, frame, fd, args, trailing);
    for (pos, arg) in args.iter().enumerate() {
        if arg.is_spread() { break; }
        let Some(index) = Self::parameter_index(fd, pos, arg) else { continue };
        let Some(p) = fd.params.get(index) else { continue };
        if p.is_mut || !matches!(peel_ty(&p.ty), TypeRef::Func { .. }) { continue; }
        if let Some(row) = self.row_of_expr(arg.expr(), depth + 1) {
            callee.actuals.insert(index, row);
        }
    }
    Some(callee)
}

/// D102 permits a default to refer to an earlier parameter. Resolve each
/// omitted value in declaration order, using the actuals of this call only.
/// A mutable parameter cannot be treated as an immutable substitution.
fn bind_default(
    &self, callee: &mut Option<Judge<'a>>, index: usize, p: &Param, value: &'a Expr, depth: u32,
) -> Option<Row> {
    let row = self.default_row(callee.as_ref(), p, value, depth)?;
    if !p.is_mut && matches!(peel_ty(&p.ty), TypeRef::Func { .. }) {
        if let Some(frame) = callee {
            frame.actuals.insert(index, row.clone());
        }
    }
    Some(row)
}

fn instantiated_return(
    &self, fd: &'a FnDecl, args: &'a [crate::ast::CallArg], trailing_fn: bool, depth: u32,
) -> Option<RetVerdict> {
    if !fd.params.iter().any(|p| matches!(peel_ty(&p.ty), TypeRef::Func { .. })) {
        return None;
    }
    let key = std::ptr::from_ref(fd) as usize;
    let mut frame = self.call_frame(fd, args, trailing_fn, depth);
    for (index, p, value) in Self::default_args(fd, args, trailing_fn) {
        if p.is_mut || !matches!(peel_ty(&p.ty), TypeRef::Func { .. }) { continue; }
        self.bind_default(&mut frame, index, p, value, depth + 1);
    }
    let callee = frame?;
    if callee.actuals.is_empty() { return None; }
    if self.cx.judging.borrow().contains(&key) { return Some(RetVerdict::Unknown); }
    self.cx.judging.borrow_mut().push(key);
    let verdict = callee.returned_row();
    self.cx.judging.borrow_mut().pop();
    Some(verdict)
}

fn verdict_of(&self, fd: &'a FnDecl) -> RetVerdict {
    let key = std::ptr::from_ref(fd) as usize;
    if let Some(v) = self.cx.verdicts.borrow().get(&(key, self.inspect_factory_bodies)) {
        return *v;
    }
    let Some(ci) = self.cx.frame_of.get(&key).copied() else { return RetVerdict::Unknown };
    if self.cx.judging.borrow().contains(&key) {
        // A recursive chain: undecidable.
        return RetVerdict::Unknown;
    }
    self.cx.judging.borrow_mut().push(key);
    let v = self.for_frame(ci).returned_row();
    self.cx.judging.borrow_mut().pop();
    self.cx.verdicts.borrow_mut().insert((key, self.inspect_factory_bodies), v);
    v
}

/// Every named fn a call resolves to must answer the same.
fn verdict_of_call(&self, func: &Expr, picked: Option<&'a FnDecl>) -> RetVerdict {
    if let Some(fd) = self.cx.targets.get(&func.id) {
        return self.verdict_of(fd);
    }
    let Some(fd) = picked else { return RetVerdict::Unknown };
    let name = match &func.kind {
        ExprKind::TurboFish { base, .. } => return self.verdict_of_call(base, picked),
        ExprKind::Ident(n) | ExprKind::Member { name: n, .. } => n.clone(),
        ExprKind::Path(p) => p.last().cloned().unwrap_or_default(),
        _ => return RetVerdict::Unknown,
    };
    let Some(group) = self.cx.fn_decls.get(&name) else { return RetVerdict::Unknown };
    worst_of(
        group
            .iter()
            .filter(|c| c.receiver.is_some() == fd.receiver.is_some())
            .map(|c| self.verdict_of(c)),
    )
}

fn for_frame(&self, ci: usize) -> Judge<'a> {
    Judge {
        inspect_factory_bodies: self.inspect_factory_bodies,
        actuals: HashMap::new(),
        instance: owner::Instance::unbound(ci),
        f: &self.cx.all[ci].frame,
        cx: self.cx,
        marked: std::cell::RefCell::new(HashMap::new()),
        marking: std::cell::RefCell::new(Vec::new()),
        judged_handlers: HashSet::new(),
        row_exclusive: HashSet::new(),
        errors: Vec::new(),
    }
}

/// The verdict on this frame: over every value it returns, the worst
/// row. Nothing fn-shaped returned: unknown (the declared return row is
/// a slot, as before).
fn returned_row(&self) -> RetVerdict {
    if self.f.returns.is_empty() {
        return RetVerdict::Unknown;
    }
    // A block, an `if`, a `match` is not a value of its own: its branches
    // are.
    worst_of(self.f.returns.iter().filter(|e| !is_branching(e)).map(|e| match self.row_of_expr(e, 0) {
        Some(Row::Exact { marked }) => RetVerdict::Known(marked),
        Some(Row::Slot { missing, .. }) if self.inspect_factory_bodies => {
            RetVerdict::Bounded(Marks::from_names(&missing))
        }
        _ => RetVerdict::Unknown,
    }))
}

    // ── Э3.в: refusals ─────────────────────────────────────────────────

    fn refuse_boundary(&mut self, row: &Row, site: Span, bd: &str, callee: &str) {
        // The second element says which cause the text reports: only the
        // `Exclusive` one repeats the resource refusal of the same site.
        let (msg, reports_exclusive) = match row {
            Row::Slot { proven: true, .. } => return,
            Row::Exact { marked } if *marked == Marks::default() => return,
            Row::Exact { marked } if marked.same_thread => (
                format!(
                    "[E_FIBER_UNSAFE_CALL] call to `{callee}` inside a `{bd}` body requires `SameThread` (D493). The boundary does not guarantee the owner thread."
                ),
                false,
            ),
            Row::Exact { .. } => (
                format!(
                    "[E_FIBER_UNSAFE_CALL] call to `{callee}` inside a `{bd}` body — the value's row \
                     carries the marker effect `Exclusive` (D493 §4, amendment of 2026-12-08): \
                     it holds an alias that needs exclusive access, and under M:N \
                     scheduling this fiber may run concurrently with the frame that owns it. The author \
                     does not write the marker: it is inferred where a closure is created over such an \
                     alias (D4). Fix: {CURE}, or compute the result BEFORE `{bd}` and capture it `ro`."
                ),
                true,
            ),
            Row::Slot { proven: false, param: Some(p), missing, .. } => (
                format!(
                    "[E_FIBER_UNSAFE_CALL] call to parameter `{p}` inside a `{bd}` body is `Undecided`: the row lacks `forbid {}` (D493). The boundary requires every marker to be forbidden.",
                    forbid_text(missing)
                ),
                false,
            ),
            Row::Slot { proven: false, missing, what, param: None } => (
                format!(
                "[E_FIBER_UNSAFE_CALL] call to `{callee}` inside a `{bd}` body — the value is read \
                 from {what}, and that row has no `forbid {}` (D493 §2, amendment of \
                 2026-12-08): for a marker effect a slot proves the marker absent \
                 only by an explicit prohibition{}, so the value is `Undecided` here — a plain fn slot \
                 may hold a closure whose row carries {}. Fix: add `forbid {}` to \
                 the row of that slot (or a bound forbidding it to its function); marked values \
                 are then refused where they are stored or passed.",
                forbid_text(missing),
                if missing.len() > 1 { " — every marker effect of the table, not one of them" } else { "" },
                missing.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", "),
                forbid_text(missing)
                ),
                false,
            ),
        };
        // `SameThread` and an unproven slot are other causes: their site
        // keeps the resource refusal of the same call (No. 2577).
        if reports_exclusive {
            self.row_exclusive.insert(site);
        }
        // Plan 279 Э3.г, Д4–Д5: the cure is a proposal, not an edit — it
        // changes a foreign signature (the choice between `forbid Exclusive`
        // and a row variable is the author's).
        let advice = match row {
            Row::Exact { marked } if marked.same_thread => "keep the call on its owner thread",
            Row::Exact { .. } => CURE,
            _ => "use `forbid Exclusive SameThread` on the slot or its row variable",
        };
        self.errors.push(
            crate::diag::Diagnostic::new(msg, site).with_suggestion(
                crate::strict_effects::fiber_unsafe_suggestion(advice.to_string(), site),
            ),
        );
    }

    /// Д3: a value stored into a slot whose row forbids the marker. `code` is
    /// `E_FIBER_UNSAFE_ARG` at a contract and `E_FIBER_UNSAFE_CALL` where the
    /// store is itself a boundary (`send`).
    fn refuse_unfit(&mut self, row: &Option<Row>, allowed: &[&str], site: Span, value: &str, target: &str, code: &str) {
        // The target may forbid a strict subset. Compare just that subset,
        // even when a value comes from another partially bounded slot.
        let (msg, advice) = match row {
            Some(Row::Exact { marked }) if marked.violates(allowed) => {
                let (name, advice) = if marked.main_thread && !allowed.contains(&"MainThread") {
                    ("MainThread", "keep the value on the main thread")
                } else if marked.same_thread && !allowed.contains(&"SameThread") {
                    ("SameThread", "keep the value on its owner thread")
                } else {
                    ("Exclusive", CURE)
                };
                (format!(
                    "[{code}] {value} passed to {target} carries the marker effect `{name}`, which that row forbids (`forbid {name}`; D493 §3–§4). Fix: {advice}."
                ), advice.to_string())
            }
            Some(Row::Slot { missing, what, .. }) => {
                let absent: Vec<_> = missing.iter().copied().filter(|m| !allowed.contains(m)).collect();
                if absent.is_empty() { return; }
                (unfit_undecided_msg(code, value, target, what, &absent),
                 format!("add `forbid {}` to the source slot", forbid_text(&absent)))
            }
            _ => return,
        };
        self.errors.push(
            crate::diag::Diagnostic::new(msg, site).with_suggestion(
                crate::strict_effects::fiber_unsafe_suggestion(advice.to_string(), site),
            ),
        );
    }

    fn describe_value(e: &Expr) -> String {
        match &e.kind {
            ExprKind::Ident(n) => format!("argument `{n}`"),
            ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_) | ExprKind::Lambda { .. } => {
                "this closure".to_string()
            }
            ExprKind::Member { name, .. } => format!("the value of field `{name}`"),
            _ => "this value".to_string(),
        }
    }

    /// How a refusal of an ARGUMENT names the value: `h.f` for a field
    /// read, the name of a binding, else the generic wording — the same
    /// forms the arm for a direct call prints.
    fn render_value(e: &Expr) -> String {
        match &e.kind {
            ExprKind::Ident(n) => n.clone(),
            ExprKind::Member { obj, name } => match &obj.kind {
                ExprKind::Ident(o) => format!("{o}.{name}"),
                _ => name.to_string(),
            },
            _ => "a fn value".to_string(),
        }
    }

    fn factory_result(&self, ty: &TypeRef, generics: &[GenericParam]) -> Option<Row> {
        let TypeRef::Func { return_type: Some(ret), .. } = peel_ty(ty) else { return None };
        slot_of_type(ret, self.cx.type_decls, generics, "the result of a callable slot")
    }

    // A closure's inferred function type can lose the result carrier. Use
    // the checked return contract of its resolved tail call. The literal's
    // own annotation alone cannot prove what it actually returns.
    fn forwarded_factory_result(&self, value: &Expr) -> Option<Row> {
        let tail = match &value.kind {
            ExprKind::ClosureFull(sb) => match &sb.body {
                FnBody::Expr(e) => e,
                FnBody::Block(b) if b.stmts.is_empty() => b.trailing.as_deref()?,
                _ => return None,
            },
            ExprKind::ClosureLight { body: ClosureBody::Expr(e), .. }
            | ExprKind::Lambda { body: e, .. } => e,
            _ => return None,
        };
        let ExprKind::Call { func, .. } = &tail.kind else { return None };
        let fd = self.cx.targets.get(&func.id)?;
        slot_of_type(fd.return_type.as_ref()?, self.cx.type_decls, &fd.generics, "the forwarded factory result")
    }

    /// Check the guarantee when writing a factory, before using it on a read.
    fn check_factory_store(&mut self, slot: &TypeRef, generics: &[GenericParam], value: &Expr, code: &str) {
        let Some(Row::Slot { missing, .. }) = self.factory_result(slot, generics) else { return };
        if missing.len() == markers().len() { return; }
        let row = self.expr_type(value, 0)
            .and_then(|ty| self.factory_result(&ty, &self.f.generics))
            .or_else(|| self.forwarded_factory_result(value))
            .unwrap_or_else(|| Row::Slot {
                proven: false, missing: markers().to_vec(),
                what: "an unknown factory result".to_string(), param: None,
            });
        self.refuse_unfit(&Some(row), &missing, value.span, "this result", "the factory result slot", code);
    }

    /// D102: labels select formal parameters independently of argument order.
    /// Both return-row instantiation and the D493 contract use this mapping.
    fn parameter_index(fd: &FnDecl, pos: usize, arg: &crate::ast::CallArg) -> Option<usize> {
        match arg.arg_name() {
            Some(name) => fd.params.iter().position(|p| p.name == name),
            None => Some(pos),
        }
    }

    /// D102: what a call hands its callee beyond what is written —
    /// `(parameter, default expression)` for every formal parameter left to
    /// its default, in the parameters' order. The set of covered parameters
    /// is collected through `parameter_index`, so a reordered labelled
    /// argument covers its own parameter. A spread argument hides how many
    /// positions it fills: past it nothing is inferred.
    fn default_args(
        fd: &'a FnDecl,
        args: &[crate::ast::CallArg],
        trailing_fn: bool,
    ) -> Vec<(usize, &'a Param, &'a Expr)> {
        let mut covered = Vec::new();
        for (pos, arg) in args.iter().enumerate() {
            if arg.is_spread() {
                return Vec::new();
            }
            if let Some(index) = Self::parameter_index(fd, pos, arg) {
                covered.push(index);
            }
        }
        if trailing_fn {
            covered.push(fd.params.len().saturating_sub(1));
        }
        fd.params
            .iter()
            .enumerate()
            .filter_map(|(index, p)| {
                let value = p.default.as_ref()?;
                (!covered.contains(&index)).then_some((index, p, value))
            })
            .collect()
    }

    /// The row of a default expression, read where it is declared (D493 §3:
    /// the requirement follows the value): names in it belong to the frame
    /// of the declaration, never to a binding of the caller that happens to
    /// carry the same name. The expression is not evaluated here.
    fn default_row(&self, callee: Option<&Judge<'a>>, p: &Param, value: &'a Expr, depth: u32) -> Option<Row> {
        // A default written as a name the checker resolved — `leaf.pinned`,
        // a path of another module — is the declaration it resolved to, read
        // by the expression's own id. A call is not a name: its row is the
        // row of what it returns, judged below.
        if !matches!(value.kind, ExprKind::Call { .. }) && value.id.is_set() {
            if let Some(decl) = self.cx.resolved.get(&value.id).and_then(|span| self.cx.by_span.get(span)) {
                return Some(Row::Exact { marked: self.decl_marked(decl) });
            }
        }
        match callee {
            Some(frame) => frame.row_of_expr(value, depth),
            // No frame of its own: the expression cannot be read where it
            // was declared, and reading it here would answer with the
            // caller's names. A fn-typed default is then an unproven slot.
            None if matches!(peel_ty(&p.ty), TypeRef::Func { .. }) => Some(Row::Slot {
                proven: false,
                missing: markers().to_vec(),
                what: "a default read outside its declaration".to_string(),
                param: None,
            }),
            None => None,
        }
    }

    /// An actual may be inspected when the receiving parameter is only used
    /// as a direct, synchronous callee. Escaping or forwarding the parameter
    /// can let another frame use its declared contract at a fiber boundary.
    fn synchronous_parameter(&self, fd: &'a FnDecl, index: usize) -> bool {
        if fd.is_external || fd.blocking_attr || owner::dedicated(fd) || fd.params[index].is_mut {
            return false;
        }
        let Some(&frame) = self.cx.frame_of.get(&(std::ptr::from_ref(fd) as usize)) else {
            return false;
        };
        let frame = &self.cx.all[frame].frame;
        let name = &fd.params[index].name;
        frame.uses.iter().filter(|u| {
            &u.name == name && owner::binding(frame, name, u.span.start) == Some(index)
        }).all(|u| u.role == Role::Call && u.depth == 0 && u.boundary.is_none())
    }

    /// Check each written argument against its parameter's marker contract.
    fn check_contract(&mut self, func: &Expr, args: &[crate::ast::CallArg], trailing_fn: Option<Span>, crosses_boundary: bool) {
        let argc = args.len() + usize::from(trailing_fn.is_some());
        let Some(fd) = self.callee_decl(func, Some(argc)) else { return };
        let synchronous_call = !crosses_boundary && self.cx.targets.contains_key(&func.id);
        for (pos, arg) in args.iter().enumerate() {
            let Some(index) = Self::parameter_index(fd, pos, arg) else { continue };
            let Some(p) = fd.params.get(index) else { continue };
            let a = arg.expr();
            self.check_factory_store(&p.ty, &fd.generics, a, "E_FIBER_UNSAFE_ARG");
            if let Some(Row::Slot { missing, .. }) =
                fn_row_of_type(&p.ty, self.cx.type_decls, &fd.generics, String::new(), None)
            {
                if missing.len() == markers().len() { continue; }
                let row = if synchronous_call && self.synchronous_parameter(fd, index) {
                    let mut synchronous = self.for_frame(self.instance.frame);
                    synchronous.inspect_factory_bodies = true;
                    synchronous.instance = self.instance.clone();
                    synchronous.actuals = self.actuals.clone();
                    synchronous.row_of_expr(a, 0)
                } else {
                    self.row_of_expr(a, 0)
                };
                let target = format!(
                    "`{}`'s parameter `{}` (row `{}`)",
                    fd.name,
                    p.name,
                    render_fn_row(&carrier_fn_type(&p.ty, self.cx.type_decls, 0).map(|(t, _)| t).unwrap_or_else(|| p.ty.clone()))
                );
                let value = Self::describe_value(a);
                self.refuse_unfit(&row, &missing, a.span, &value, &target, "E_FIBER_UNSAFE_ARG");
            }
        }
        if let (Some(span), Some(p)) = (trailing_fn, fd.params.last()) {
            if let Some(Row::Slot { missing, .. }) =
                fn_row_of_type(&p.ty, self.cx.type_decls, &fd.generics, String::new(), None)
            {
                let row = Some(Row::Exact { marked: self.closure_marked(span) });
                let target = format!("`{}`'s parameter `{}`", fd.name, p.name);
                self.refuse_unfit(&row, &missing, span, "this closure", &target, "E_FIBER_UNSAFE_ARG");
            }
        }
    }

    /// Д3 at a declaration: a default is stored into its parameter's slot
    /// by every call that omits the argument (D493 §4), so it meets that
    /// slot's forbidden markers where it is declared — once, for every
    /// caller, including the ones in other modules.
    fn check_default_contracts(&mut self, fd: &'a FnDecl) {
        for p in fd.params.iter() {
            let Some(value) = p.default.as_ref() else { continue };
            if p.is_mut || p.is_variadic {
                continue;
            }
            self.check_factory_store(&p.ty, &fd.generics, value, "E_FIBER_UNSAFE_ARG");
            let Some(Row::Slot { missing, .. }) =
                fn_row_of_type(&p.ty, self.cx.type_decls, &fd.generics, String::new(), None)
            else {
                continue;
            };
            if missing.len() == markers().len() {
                continue;
            }
            let row = self.default_row(Some(self), p, value, 0);
            let target = format!(
                "`{}`'s parameter `{}` (row `{}`)",
                fd.name,
                p.name,
                render_fn_row(&carrier_fn_type(&p.ty, self.cx.type_decls, 0).map(|(t, _)| t).unwrap_or_else(|| p.ty.clone()))
            );
            let what = format!("the default of parameter `{}`", p.name);
            self.refuse_unfit(&row, &missing, value.span, &what, &target, "E_FIBER_UNSAFE_ARG");
        }
    }

    /// Д3 at a field of a record, a slice / `Vec` element, a channel.
    fn check_slot_store(&mut self, slot: &TypeRef, generics: &[GenericParam], value: &Expr, target: &str) {
        self.check_slot_store_as(slot, generics, value, target, "E_FIBER_UNSAFE_ARG")
    }

    fn check_slot_store_as(
        &mut self,
        slot: &TypeRef,
        generics: &[GenericParam],
        value: &Expr,
        target: &str,
        code: &str,
    ) {
        self.check_factory_store(slot, generics, value, code);
        let Some(Row::Slot { missing, .. }) = fn_row_of_type(slot, self.cx.type_decls, generics, String::new(), None) else {
            return;
        };
        if missing.len() == markers().len() { return; }
        let row = self.row_of_expr(value, 0);
        let what = Self::describe_value(value);
        self.refuse_unfit(&row, &missing, value.span, &what, target, code);
    }

    /// Entry point (b): `tx.send(g)` — the channel's element row must forbid
    /// the marker, and `g` must then be free of it.
    fn check_send(&mut self, obj: &Expr, value: &Expr) {
        let Some(ty) = self.expr_type(obj, 0) else { return };
        let Some(elem) = self.elem_of_seq_like(&ty, true) else { return };
        let Some(Row::Slot { proven, missing, .. }) = fn_row_of_type(&elem, self.cx.type_decls, &self.f.generics, String::new(), None) else {
            return;
        };
        if !proven {
            // A named carrier is rendered as the fn type it stands for.
            let row = carrier_fn_type(&elem, self.cx.type_decls, 0).map(|(t, _)| t).unwrap_or_else(|| elem.clone());
            let msg = format!(
                "[E_FIBER_UNSAFE_CALL] `send` at a fiber boundary — the channel's element row `{}` \
                 has no `forbid {}` (D493 §2, amendment of 2026-12-08): \
                 a fn value sent to another fiber is `Undecided` unless the slot it leaves through \
                 forbids the marker{}. Fix: declare the channel's element as a fn type with that \
                 prohibition in its row, or as a carrier whose row variable is bound `[E forbid {}]`."
                , render_fn_row(&row),
                forbid_text(&missing),
                if missing.len() > 1 { " — every marker effect of the table" } else { "" },
                forbid_text(&missing)
            );
            self.errors.push(crate::diag::Diagnostic::new(msg, value.span));
            return;
        }
        // The store IS the boundary here (entry point (b)): the boundary code.
        self.check_slot_store_as(&elem, &self.f.generics, value, "the channel's element slot", "E_FIBER_UNSAFE_CALL");
    }

    /// `tasks.push(g)` on a slice / `Vec` of fn values with a contract.
    fn check_push(&mut self, obj: &Expr, name: &str, args: &[&Expr]) {
        let idx = match name {
            "push" | "add" | "enqueue" | "append" | "offer" => 0,
            "insert" => 1,
            _ => return,
        };
        let Some(ty) = self.expr_type(obj, 0) else { return };
        let Some(elem) = self.elem_of_seq_like(&ty, false) else { return };
        let Some(value) = args.get(idx) else { return };
        self.check_slot_store(&elem, &self.f.generics, value, "the element slot of the container");
    }

    fn judge_handler(&mut self, handler: &Expr, with: WithId, boundary: Option<Span>) {
        if !self.judged_handlers.insert(with) {
            return;
        }
        let mut row = self.row_of_expr(handler, 0);
        if let Some(boundary) = boundary.filter(|span| handler.span.file_id == span.file_id
            && handler.span.start <= span.start && span.end <= handler.span.end)
        {
            if let Some(index) = self.f.closures.iter().position(|c| c.span == handler.span) {
                row = Some(Row::Exact { marked: self.infer_closure(index, Some(boundary)) });
            }
        }
        if let Some(row) = row {
            self.refuse_boundary(&row, handler.span, "with", "the handler installed by `with`");
        }
    }

    /// D441 §5 №168, with D523: a handler is passed to a function as an
    /// `Effect[..]` parameter, and the callee installs that parameter around
    /// a fiber boundary. The parameter has no row of its own, so the install
    /// is judged at every call: a written argument with the row of its
    /// actual, judged here; a parameter left to its default with the row of
    /// the default's expression, the callee's own. A handler literal that
    /// holds a `mut` capture without `#share` is marked `Exclusive`, exactly
    /// as at a direct install (`judge_handler`). A callee without a frame
    /// here (another module) and an actual without a known row are not
    /// judged -- the same under-approximation as a direct install. Only the
    /// callee's own `with` sites are judged, never its calls: no recursion.
    fn check_handler_arguments(&mut self, func: &Expr, call: &Expr) {
        let Some(fd) = self.cx.targets.get(&func.id).copied() else { return };
        let ExprKind::Call { args, trailing, .. } = &call.kind else { return };
        let key = std::ptr::from_ref(fd) as usize;
        let Some(frame) = self.cx.frame_of.get(&key).copied() else { return };
        let sites = &self.cx.all[frame].sites;
        let mut callee = self.for_frame(frame);
        // The `Effect[..]` parameters the callee installs around a boundary.
        let mut installs: Vec<(usize, &'a Expr, WithId)> = Vec::new();
        for site in sites {
            let Site::Handler { handler, with } = site else { continue };
            let ExprKind::Ident(name) = &handler.kind else { continue };
            let Some(di) = callee.decl_at(name, handler.span.start) else { continue };
            let Some(param) = fd.params.get(di) else { continue };
            if effect_name(&param.ty) != Some("Effect") { continue; }
            if !sites.iter().any(|s| matches!(s, Site::Boundary { withs, .. } if withs.contains(with))) {
                continue;
            }
            installs.push((di, handler, *with));
        }
        if installs.is_empty() {
            return;
        }
        let is_install = |index: usize| installs.iter().any(|(di, _, _)| *di == index);
        // Where each written handler argument stands: the refusal is
        // reported at the callee's install, the argument is its note.
        let mut written: HashMap<usize, Span> = HashMap::new();
        for (pos, arg) in args.iter().enumerate() {
            if arg.is_spread() {
                break;
            }
            let Some(index) = Self::parameter_index(fd, pos, arg) else { continue };
            if !is_install(index) { continue; }
            let Some(row) = self.row_of_expr(arg.expr(), 1) else { continue };
            callee.actuals.insert(index, row);
            written.insert(index, arg.expr().span);
        }
        for (index, _, value) in Self::default_args(fd, args, trailing.is_some()) {
            if !is_install(index) { continue; }
            if let Some(row) = callee.row_of_expr(value, 1) {
                callee.actuals.insert(index, row);
            }
        }
        for (index, handler, with) in installs {
            if !callee.actuals.contains_key(&index) {
                continue;
            }
            callee.judge_handler(handler, with, None);
            for mut d in std::mem::take(&mut callee.errors) {
                if let Some(at) = written.get(&index) {
                    let name = fd.params.get(index).map(|p| p.name.as_str()).unwrap_or("?");
                    d = d.with_note_at(format!("the handler this call passes as `{name}`"), *at);
                }
                // Two calls of one install with the same argument text are
                // one finding, reported once.
                let same = |e: &crate::diag::Diagnostic, d: &crate::diag::Diagnostic| {
                    e.span == d.span
                        && e.message == d.message
                        && e.notes.iter().map(|n| (n.span, n.message.as_str()))
                            .eq(d.notes.iter().map(|n| (n.span, n.message.as_str())))
                };
                if self.errors.iter().any(|e| same(e, &d)) {
                    continue;
                }
                self.errors.push(d);
            }
        }
    }

    fn check_installed(&mut self, sites: &[Site<'a>], withs: &[WithId], boundary: Span) {
        for w in withs {
            if let Some(Site::Handler { handler, with }) =
                sites.iter().find(|s| matches!(s, Site::Handler { with, .. } if with == w))
            {
                self.judge_handler(handler, *with, Some(boundary));
            }
        }
    }

    fn run(&mut self, sites: &[Site<'a>]) {
        // A local annotation and a return type are contracts too. The
        // incoming value must be checked before its visible row changes.
        let frame = self.f;
        for value in &frame.values {
            let target = self.cx.resolved.get(&value.id).and_then(|k| self.cx.by_span.get(k)).copied()
                .or_else(|| self.callee_decl(value, None));
            if target.is_some_and(owner::dedicated) {
                self.errors.push(crate::diag::Diagnostic::new(
                    "[E_OWNER_PROOF] direct calls only for a `#thread(new)` entry (D441)", value.span));
            }
        }
        for decl in &frame.decls {
            if let (Some(ty), Some(init)) = (&decl.ty, decl.init) {
                self.check_slot_store(ty, &frame.generics, init, "the local slot");
            }
        }
        if let Some(fd) = self.cx.all[self.instance.frame].fd {
            self.check_default_contracts(fd);
            if fd.blocking_attr && owner::marked(fd) {
                self.errors.push(crate::diag::Diagnostic::new(
                    "[E_FIBER_UNSAFE_CALL] a `#thread(pool)` function cannot require `SameThread` (D441). The blocking pool does not guarantee its owner thread.",
                    fd.span,
                ));
            }
            if let Some(ret) = &fd.return_type {
                for value in &frame.returns {
                    if !is_branching(value) {
                        self.check_slot_store(ret, &fd.generics, value, "the return slot");
                    }
                }
            }
        }
        for site in sites {
            match site {
                Site::Boundary { span, withs } => self.check_installed(sites, withs, *span),
                Site::Handler { .. } => {}
                Site::LocalAssign { target, value } => {
                    if let Some(ty) = self.expr_type(target, 0) {
                        self.check_slot_store(&ty, &frame.generics, value, "the assignment target");
                    }
                }
                Site::RecordField { type_name, field, value } => {
                    let Some(td) = self.cx.type_decls.get(*type_name).copied() else { continue };
                    let Some(fty) = td_field_ty(td, field) else { continue };
                    let target = format!("field `{field}` of `{type_name}`");
                    self.check_slot_store(&fty, &self.f.generics, value, &target);
                }
                Site::FieldAssign { obj, field, value } => {
                    let Some(ty) = self.expr_type(obj, 0) else { continue };
                    let Some(base) = named_base(&ty) else { continue };
                    let Some(td) = self.cx.type_decls.get(base).copied() else { continue };
                    let Some(fty) = td_field_ty(td, field) else { continue };
                    let target = format!("field `{field}` of `{base}`");
                    self.check_slot_store(&fty, &self.f.generics, value, &target);
                }
                Site::Call { id, call, withs, func, args, trailing_fn, bd, member } => {
                    if self.cx.launches.contains(id) {
                        self.check_installed(sites, withs, call.span);
                    }
                    if let Some((obj, name)) = member {
                        if *name == "send" {
                            if let Some(v) = args.first() {
                                self.check_send(obj, v);
                            }
                        } else {
                            self.check_push(obj, name, args);
                        }
                    }
                    if let Some(bd) = bd {
                        let row = self.cx.targets.get(&func.id)
                            // The declaration includes transitively invoked callbacks.
                            // Arguments of this call (also omitted ones) are checked
                            // at their own sites below, once per crossing.
                            .map(|fd| Row::Exact { marked: self.decl_marked(fd) })
                            .or_else(|| self.row_of_expr(func, 0));
                        if let Some(operation) = self.cx.operation_markers.get(&call.span) {
                            use super::operation_requirements::Effect;
                            let main = operation.contains(Effect::MainThread);
                            let mut marked = Marks {
                                exclusive: operation.contains(Effect::Exclusive),
                                main_thread: main,
                                same_thread: main || operation.contains(Effect::SameThread),
                            };
                            // Placement can prove an owner. The resource proof
                            // for a direct target does not cover a selected operation.
                            if *bd == "#thread(main)" {
                                marked.main_thread = false;
                                marked.same_thread = false;
                            } else if !main && matches!(*bd, "#thread(same)" | "#thread(new)") {
                                marked.same_thread = false;
                            }
                            if marked.main_thread {
                                self.errors.push(crate::diag::Diagnostic::new(
                                    format!("[E_FIBER_UNSAFE_CALL] the selected handler operation requires `MainThread` inside a `{bd}` body (D493, D517)."),
                                    func.span,
                                ));
                                marked.main_thread = false;
                                marked.same_thread = false;
                            }
                            if marked != Marks::default() {
                                self.refuse_boundary(&Row::Exact { marked }, func.span, bd, "the selected handler operation");
                            }
                        }
                        if let Some(row) = row {
                            let callee = self.cx.targets.get(&func.id)
                                .map(|fd| fd.name.clone())
                                .unwrap_or_else(|| Self::render_value(func));
                            let mut row = row;
                            // Resource isolation discharges only the exact Exclusive marker.
                            if self.cx.isolated.contains(id) {
                                if let Row::Exact { marked } = &mut row {
                                    marked.exclusive = false;
                                }
                            }
                            if let Row::Exact { marked } = &mut row {
                                if !marked.main_thread && (matches!(*bd, "#thread(new)" | "#thread(same)")
                                    || self.cx.same_thread_calls.pinned(*id, &self.instance)) {
                                    marked.same_thread = false;
                                }
                                if *bd == "#thread(main)" {
                                    marked.same_thread = false;
                                    marked.main_thread = false;
                                }
                            }
                            self.refuse_boundary(&row, func.span, bd, &callee);
                        }
                    }
                    // Arguments cross into the pool even when the caller
                    // itself runs on main. The body is judged at definition.
                    let offload = self.cx.targets.get(&func.id).and_then(|fd| {
                        if owner::dedicated(fd) { Some("#thread(new)") }
                        else { fd.blocking_attr.then_some("#thread(pool)") }
                    });
                    if let Some(bd) = bd.or(offload) {
                        // Plan 279 П29 (the old S1a field-sink check is gone,
                        // D493 amendment item 4): the row of a slot is judged
                        // where it is READ in the body of a boundary, whatever
                        // the body then does with the value. A direct call is
                        // the arm above; an argument is this one —
                        // `spawn { call_it(h.f) }` hands the value read from
                        // the unproven field `f` to a fn that calls its own
                        // parameter, in the fiber of the body.
                        for a in args {
                            let Some(row) = self.row_of_expr(a, 0) else { continue };
                            self.refuse_boundary(&row, a.span, bd, &Self::render_value(a));
                        }
                        // A formal parameter left to its default receives
                        // the declaration's value in this body, by the same
                        // road as a written argument. Only a resolved
                        // target has a declaration to read the default from.
                        if let (Some(fd), ExprKind::Call { args: written, trailing, .. }) =
                            (self.cx.targets.get(&func.id), &call.kind)
                        {
                            let defaults = Self::default_args(fd, written, trailing.is_some());
                            if !defaults.is_empty() {
                                let mut frame = self.call_frame(fd, written, trailing.is_some(), 0);
                                for (index, p, value) in defaults {
                                    let Some(row) = self.bind_default(&mut frame, index, p, value, 1) else { continue };
                                    let callee = format!("the default of `{}`'s parameter `{}`", fd.name, p.name);
                                    self.refuse_boundary(&row, func.span, bd, &callee);
                                }
                            }
                        }
                    }
                    if let ExprKind::Call { args, .. } = &call.kind {
                        self.check_contract(func, args, *trailing_fn, bd.or(offload).is_some());
                    }
                    self.check_handler_arguments(func, call);
                }
            }
        }
    }
}

// ============================================================================
// Entry points
// ============================================================================

fn build_fn_name_index(module: &Module) -> HashMap<String, Vec<&FnDecl>> {
    let mut idx: HashMap<String, Vec<&FnDecl>> = HashMap::new();
    for item in &module.items {
        if let Item::Fn(fd) = item {
            idx.entry(fd.name.clone()).or_default().push(fd);
        }
    }
    idx
}

/// Every `forbid` name is resolved by the effect class table
/// (`strict_effects::classify`): a marker, `Fail`, a built-in capability or
/// an effect declared with `effect`. A name that is none of these would
/// forbid nothing, silently — refused (registry: the same is not checked for
/// a row's own effects, #971).
fn check_forbid_names(
    fd: Option<&FnDecl>,
    forbids: &[(&TypeRef, &TypeRef)],
    known: &HashSet<String>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    let generics: Vec<&str> = fd.map(|f| f.generics.iter().map(|g| g.name.as_str()).collect()).unwrap_or_default();
    let check = |ty: &TypeRef, errors: &mut Vec<crate::diag::Diagnostic>| {
        let TypeRef::Named { path, span, .. } = peel_ty(ty) else { return };
        let Some(name) = path.last() else { return };
        if known.contains(name) || generics.contains(&name.as_str()) {
            return;
        }
        errors.push(crate::diag::Diagnostic::new(
            format!(
                "[E_FORBID_UNKNOWN_EFFECT] `forbid {name}`: `{name}` is not an effect this module \
                 knows (D493 §3). The names after `forbid` are resolved by the \
                 effect class table — a marker (`Exclusive`), `Fail`, a built-in capability, or an \
                 effect declared with `effect` — and a name outside the table forbids nothing, \
                 silently. Fix: check the spelling, or declare the effect."
            ),
            *span,
        ));
    };
    for (_, name) in forbids {
        check(name, errors);
    }
}

fn thread_type(td: &TypeDecl) -> Option<bool> {
    use crate::ast::TypeAttr;
    if td.attrs.contains(&TypeAttr::ThreadMain) { Some(true) }
    else if td.attrs.contains(&TypeAttr::ThreadSame) { Some(false) }
    else { None }
}

fn thread_policy(ty: &TypeRef, types: &HashMap<String, &TypeDecl>) -> Option<bool> {
    thread_type(types.get(named_base(ty)?)?)
}

// A D326 in-out argument implicitly takes the address of its place.
// Follow resolved callees rather than spellings (overloads and imports).
fn slot_borrow_conflicts(cx: &JudgeCtx<'_>, fd: &FnDecl, slot: &str,
                         visiting: &mut HashSet<Span>) -> bool {
    if !visiting.insert(fd.span) { return false; }
    if fd.is_external || owner::dedicated(fd) || fd.blocking_attr
        || super::direct_suspend_call_in_fn(fd).is_some() { return true; }
    let Some(&index) = cx.frame_of.get(&(std::ptr::from_ref(fd) as usize)) else {
        return true;
    };
    let body = &cx.all[index];
    let frame = &body.frame;
    if !frame.boundaries.is_empty() || frame.uses.iter().any(|u|
        u.name == slot && owner::binding(frame, slot, u.span.start).is_none()) {
        return true;
    }
    for &(expr, _) in &frame.thread_sites {
        if let ExprKind::Unary { op: crate::ast::UnOp::AddrOf | crate::ast::UnOp::RawAddrOf, operand } = &expr.kind {
            if let ExprKind::Ident(name) = &operand.kind {
                if fd.params.iter().any(|p| p.is_mut && p.name == *name) { return true; }
            }
        }
    }
    body.sites.iter().any(|site| {
        let Site::Call { func, .. } = site else { return false };
        cx.targets.get(&func.id).is_none_or(|callee|
            slot_borrow_conflicts(cx, callee, slot, visiting))
    })
}

fn check_slot_arguments(cx: &JudgeCtx<'_>, slots: &HashSet<&str>,
                        errors: &mut Vec<crate::diag::Diagnostic>) {
    if slots.is_empty() { return; }
    for body in cx.all {
        for site in &body.sites {
            let Site::Call { func, call, .. } = site else { continue };
            let Some(fd) = cx.targets.get(&func.id) else { continue };
            let ExprKind::Call { args, .. } = &call.kind else { continue };
            let mut borrowed = HashSet::new();
            for (i, arg) in args.iter().enumerate() {
                let Some(param) = Judge::parameter_index(fd, i, arg).and_then(|i| fd.params.get(i))
                    else { continue };
                if !param.is_mut { continue; }
                let mut root = arg.expr();
                while let ExprKind::Member { obj, .. } | ExprKind::Index { obj, .. } = &root.kind {
                    root = obj;
                }
                let ExprKind::Ident(name) = &root.kind else { continue };
                if !slots.contains(name.as_str()) ||
                    owner::binding(&body.frame, name, root.span.start).is_some() { continue; }
                if !borrowed.insert(name) ||
                    slot_borrow_conflicts(cx, fd, name, &mut HashSet::new()) {
                    errors.push(crate::diag::Diagnostic::new(
                        "[E_THREAD_STORAGE] mutable thread slot borrow may overlap re-entry, escape or suspension (D518)",
                        arg.expr().span));
                }
            }
        }
    }
}

/// Plan 279: the independent D493 markers of one module. Unconditional
/// (plan 279 П29: the rollout switch is gone).
pub fn check_exclusive(
    module: &Module,
    resolved: &HashMap<ExprId, Span>,
    resolved_types: &HashMap<ExprId, super::ResolvedType>,
    operation_markers: &HashMap<Span, super::operation_requirements::Effects>,
    errors: &mut Vec<crate::diag::Diagnostic>,
) {
    let type_decls = build_type_decls(module);
    let fn_decls = build_fn_name_index(module);
    let mut known: HashSet<String> = crate::lints::collect_effect_names(module);
    known.extend(crate::strict_effects::MARKER_EFFECTS.iter().map(|s| s.to_string()));
    known.extend(type_decls.keys().cloned());

    let mut collected: Vec<Collected<'_>> = Vec::new();
    let mut forbids_of: Vec<(Option<&FnDecl>, Vec<(&TypeRef, &TypeRef)>)> = Vec::new();
    let has_thread_types = type_decls.values().any(|td| thread_type(td).is_some());
    let mut main_slots = HashSet::new();
    let mut thread_slots = HashSet::new();
    for item in &module.items {
        let Item::Let(binding) = item else { continue };
        let Some(storage) = &binding.thread_storage else { continue };
        let inferred = resolved_type_named_ref(resolved_types.get(&binding.value.id));
        let policy = binding.ty.as_ref().or(inferred.as_ref())
            .and_then(|ty| thread_policy(ty, &type_decls))
            .or_else(|| match &binding.value.kind {
                ExprKind::RecordLit { type_name: Some(path), .. } =>
                    thread_type(type_decls.get(path.last()?)?),
                _ => None,
            });
        if !matches!(binding.pattern, Pattern::Ident { .. }) ||
            (matches!(storage, crate::ast::ThreadStorage::FromType) && policy != Some(true)) {
            errors.push(crate::diag::Diagnostic::new(
                    "[E_MUT_AT_MODULE_LEVEL] `mut X = expr` is not allowed at \
                     module level — module-level mutable globals are an \
                     anti-pattern. Use `ro X = …` for runtime constants, \
                     `const X = …` for compile-time, or wrap mutable state in \
                     a record type (Plan 114 D184).".to_string(),
                    binding.span,
            ));
            continue;
        }
        let Pattern::Ident { name, .. } = &binding.pattern else { unreachable!() };
        thread_slots.insert(name.as_str());
        match storage {
            crate::ast::ThreadStorage::Main | crate::ast::ThreadStorage::FromType => {
                main_slots.insert(name.as_str());
            }
            crate::ast::ThreadStorage::Local => {
                if policy == Some(true) {
                    errors.push(crate::diag::Diagnostic::new(
                        "[E_THREAD_STORAGE] a main-thread resource cannot be replicated in thread-local storage (D518)",
                        binding.span));
                }
            }
        }
    }
    // The values the row refused in this module, by the site of the refusal.
    let mut refused_sites: HashSet<Span> = HashSet::new();
    let mut row_exclusive_sites: HashSet<Span> = HashSet::new();
    for item in &module.items {
        let mut col = match item {
            Item::Fn(fd) => {
                let mut col = Collector::new(Some(fd));
                // A default is part of its declaration: its closures and
                // calls are collected here, so the row of a default read at
                // a call (`default_row`) is judged where it is written.
                for p in &fd.params {
                    if let Some(value) = &p.default {
                        col.expr(value, Role::Read, 0);
                    }
                }
                match &fd.body {
                    FnBody::Block(b) => col.block(b, 0),
                    // `fn f(..) => expr`
                    FnBody::Expr(e) => {
                        col.frame.returns.push(e);
                        col.expr(e, Role::Return, 0);
                    }
                    FnBody::External if owner::marked(fd) => {}
                    FnBody::External => continue,
                }
                col
            }
            Item::Test(td) => {
                let mut col = Collector::new(None);
                col.block(&td.body, 0);
                col
            }
            Item::Bench(bd) => {
                let mut col = Collector::new(None);
                col.block(&bd.measure_body, 0);
                col
            }
            _ => continue,
        };
        if has_thread_types {
            let fd = col.fd;
            let main = fd.is_some_and(|f| !owner::dedicated(f) && !f.blocking_attr &&
                (owner::main_thread(f) || (f.name == "main" && f.receiver.is_none())));
            let stable = main || fd.is_some_and(|f| owner::dedicated(f) || owner::marked(f));
            let check = |requires_main: bool, bd: Option<&str>, span, errors: &mut Vec<crate::diag::Diagnostic>| {
                let valid = match bd {
                    Some("#thread(main)") => true,
                    Some("#thread(same)" | "#thread(new)" | "spawn" | "detach") => !requires_main,
                    Some(_) => false,
                    None => if requires_main { main } else { stable },
                };
                if !valid {
                    errors.push(crate::diag::Diagnostic::new(if requires_main {
                        "[E_MAIN_THREAD_REQUIRED] this resource type requires MainThread (D517)"
                    } else {
                        "[E_OWNER_PROOF] this resource type requires SameThread or a stable placement (D517)"
                    }, span));
                }
            };
            if let Some(fd) = fd {
                for ty in fd.params.iter().map(|p| &p.ty).chain(fd.return_type.iter()) {
                    if let Some(policy) = thread_policy(ty, &type_decls) {
                        check(policy, None, fd.span, errors);
                    }
                }
            }
            for &(e, bd) in &col.frame.thread_sites {
                let ty = resolved_type_named_ref(resolved_types.get(&e.id));
                let policy = ty.as_ref().and_then(|ty| thread_policy(ty, &type_decls))
                    .or_else(|| match &e.kind {
                        ExprKind::RecordLit { type_name: Some(path), .. } =>
                            thread_type(type_decls.get(path.last()?)?),
                        _ => None,
                    });
                if let Some(policy) = policy {
                    check(policy, bd, e.span, errors);
                }
            }
        }
        if !thread_slots.is_empty() {
            for &(e, _) in &col.frame.thread_sites {
                let mut place = match &e.kind {
                    ExprKind::Unary { operand, .. } | ExprKind::RefArg(operand) => operand.as_ref(),
                    _ => continue,
                };
                while let ExprKind::Member { obj, .. } | ExprKind::Index { obj, .. } = &place.kind {
                    place = obj;
                }
                if let ExprKind::Ident(name) = &place.kind {
                    if thread_slots.contains(name.as_str())
                        && owner::binding(&col.frame, name, place.span.start).is_none() {
                        errors.push(crate::diag::Diagnostic::new(
                            "[E_THREAD_STORAGE] cannot export the address of a thread slot (D518)", e.span));
                    }
                }
            }
        }
        if !main_slots.is_empty() {
            let main = col.fd.is_some_and(|fd| !owner::dedicated(fd) &&
                (owner::main_thread(fd) || (fd.name == "main" && fd.receiver.is_none())));
            for u in &col.frame.uses {
                if !main_slots.contains(u.name.as_str()) { continue; }
                if owner::binding(&col.frame, &u.name, u.span.start).is_some() { continue; }
                if (u.boundary == Some("#thread(main)") || (main && u.boundary.is_none())) && !col.frame.closures.iter().any(|c|
                    c.span.start <= u.span.start && u.span.end <= c.span.end) {
                    continue;
                }
                errors.push(crate::diag::Diagnostic::new(
                    format!("[E_MAIN_THREAD_REQUIRED] module slot `{}` requires MainThread (D518)", u.name),
                    u.span));
            }
        }
        forbids_of.push((col.fd, std::mem::take(&mut col.forbids)));
        collected.push(Collected { fd: col.fd, frame: col.frame, sites: col.sites });
    }
    let mut frame_of: HashMap<usize, usize> = HashMap::new();
    for (ci, c) in collected.iter().enumerate() {
        if let Some(fd) = c.fd {
            frame_of.insert(std::ptr::from_ref(fd) as usize, ci);
        }
    }
    // Resolve the callee expression through its parent Call node. The
    // declaration span identifies the overload even across module aliases.
    let by_span: HashMap<_, _> = fn_decls.values().flatten().map(|fd| (fd.span, *fd)).collect();
    let mut targets = HashMap::new();
    for frame in &collected {
        for site in &frame.sites {
            if let Site::Call { id, func, .. } = site {
                if !func.id.is_set() { continue; }
                if let Some(fd) = resolved.get(id).and_then(|key| by_span.get(key)) {
                    targets.insert(func.id, *fd);
                }
            }
        }
    }
    let mut affine: HashSet<_> = by_span.values()
        .filter(|fd| owner::marked(fd))
        .map(|fd| fd.span).collect();
    if !affine.is_empty() {
        let mut callers = HashMap::<Span, Vec<Span>>::new();
        for fd in by_span.values() {
            super::own_fiber_calls(fd, &mut |e| {
                if let Some(&callee) = resolved.get(&e.id) {
                    if !by_span.get(&callee).is_some_and(|fd| owner::dedicated(fd)) {
                        callers.entry(callee).or_default().push(fd.span);
                    }
                }
            });
        }
        let mut pending: Vec<_> = affine.iter().copied().collect();
        while let Some(next) = pending.pop() {
            for &caller in callers.get(&next).into_iter().flatten() {
                if affine.insert(caller) { pending.push(caller); }
            }
        }
    }
    let mut cx = JudgeCtx {
        operation_markers,
        isolated: HashSet::new(),
        launches: HashSet::new(),
        same_thread_calls: owner::CallMarks::default(),
        same_thread_decls: HashSet::new(),
        resolved,
        by_span,
        static_pack_params: &module.static_pack_params,
        targets,
        affine,
        type_decls: &type_decls,
        fn_decls: &fn_decls,
        resolved_types,
        all: &collected,
        frame_of,
        verdicts: std::cell::RefCell::new(HashMap::new()),
        judging: std::cell::RefCell::new(Vec::new()),
    };
    check_slot_arguments(&cx, &thread_slots, errors);
    (cx.launches, cx.same_thread_calls, cx.same_thread_decls) = owner::check(&cx, errors);
    let mut contexts = HashMap::new();
    let inherited = callbacks::inherited(&cx, &mut contexts);
    let (isolated, pending) = resources::check(&cx, &contexts);
    cx.isolated = isolated;
    // Type fields are module-level: their `forbid` is checked once below.
    for (ci, (fd, forbids)) in forbids_of.iter().enumerate() {
        check_forbid_names(*fd, forbids, &known, errors);
        let mut judge = Judge {
            inspect_factory_bodies: false,
            actuals: HashMap::new(),
            instance: owner::Instance::unbound(ci),
            f: &collected[ci].frame,
            cx: &cx,
            marked: std::cell::RefCell::new(HashMap::new()),
            marking: std::cell::RefCell::new(Vec::new()),
            judged_handlers: HashSet::new(),
            row_exclusive: HashSet::new(),
            errors: Vec::new(),
        };
        judge.run(&collected[ci].sites);
        row_exclusive_sites.extend(judge.row_exclusive.iter().copied());
        // D441 §3(c): the invoked callback can share an installed handler
        // even when the callback's own captures satisfy every forbid.
        for site in &collected[ci].sites {
            let Site::Handler { handler, with } = site else { continue };
            if inherited.contains(with) && !judge.judged_handlers.contains(with)
                && matches!(judge.row_of_expr(handler, 0), Some(Row::Exact { marked }) if marked.exclusive)
            {
                let row = Row::Exact { marked: Marks::from_names(&["Exclusive"]) };
                judge.refuse_boundary(&row, handler.span, "with", "the handler installed by `with`");
            }
        }
        refused_sites.extend(judge.errors.iter().map(|d| d.span));
        errors.extend(judge.errors);
    }
    for item in &module.items {
        if let Item::Type(td) = item {
            if let TypeDeclKind::Record(fields) = &td.kind {
                let mut forbids = Vec::new();
                for f in fields {
                    forbid_refs(&f.ty, &mut forbids);
                }
                check_forbid_names(None, &forbids, &known, errors);
            }
        }
    }

    // Owner's decision 2026-12-08, п.4 (plan 279 P13, part of E4): one
    // cause — one refusal. D441's direct checks report a `mut` capture of
    // the SAME value the row has just refused at the same site (a `with`
    // handler over a boundary, a closure handed to a contract or a
    // channel); there the old code is dropped and the row's one stays.
    // Only that: without a refusal of the row on the value the old code is
    // the only report (a direct capture of data in a boundary body, a
    // closure passed where no contract forbids the marker), and
    // `E_LINEAR_CAPTURE_IN_FIBER` is linearity, not a marker — both stay.
    // D493 (#2577): a resource refusal of a site the row judge has refused
    // for the same cause (the value's row carries `Exclusive`) is that cause
    // reported twice; the row's exact one stays. A refusal for another cause
    // (`SameThread`, an unproven slot) is independent and keeps its neighbour.
    if !refused_sites.is_empty() {
        errors.retain(|d| {
            !(matches!(
                d.message.as_str(),
                m if m.starts_with("[E_CONCURRENT_MUT_CAPTURE]")
                    || m.starts_with("[E_HANDLER_MUT_CAPTURE_IN_FIBER]")
                    || m.starts_with("[E_OWNER_PROOF] transfer across owners")
            ) && refused_sites.contains(&d.span))
        });
    }
    errors.extend(pending.into_iter().filter(|d| !row_exclusive_sites.contains(&d.span)));
}

#[cfg(test)]
mod exclusive_tests {
    use super::*;

    fn named(n: &str) -> TypeRef {
        TypeRef::Named { path: vec![n.to_string()], generics: vec![], span: Span::new(0, 0) }
    }

    fn func(effects: &[&str], forbid: &[&str]) -> TypeRef {
        TypeRef::Func {
            param_isolation: Vec::new(),
            return_isolated: false,
            params: vec![],
            effects: effects.iter().map(|n| named(n)).collect(),
            return_type: None,
            extern_abi: None,
            forbid: forbid.iter().map(|n| named(n)).collect(),
            span: Span::new(0, 0),
        }
    }

    fn proven(ty: &TypeRef, generics: &[GenericParam]) -> Option<bool> {
        fn_row_of_type(ty, &HashMap::new(), generics, String::new(), None)
            .map(|r| matches!(r, Row::Slot { proven: true, .. }))
    }

    // `type Handler[E forbid Exclusive] fn(int) E -> int`, with the row
    // variable spelled on the carrier's own bound.
    fn handler_decls(bound: &[&str]) -> HashMap<String, &'static TypeDecl> {
        let mut g = GenericParam::unbounded("E".to_string(), Span::new(0, 0));
        g.forbid = bound.iter().map(|n| named(n)).collect();
        let td = TypeDecl {
            name: "Handler".to_string(),
            generics: vec![g],
            kind: TypeDeclKind::Newtype(TypeRef::Func {
                param_isolation: Vec::new(),
                return_isolated: false,
                params: vec![named("int")],
                effects: vec![named("E")],
                return_type: Some(Box::new(named("int"))),
                extern_abi: None,
                forbid: Vec::new(),
                span: Span::new(0, 0),
            }),
            ..TypeDecl::default()
        };
        // The map the pass reads: names to borrowed declarations.
        HashMap::from([("Handler".to_string(), &*Box::leak(Box::new(td)))])
    }

    fn carrier(args: &[TypeRef]) -> TypeRef {
        TypeRef::Named { path: vec!["Handler".to_string()], generics: args.to_vec(), span: Span::new(0, 0) }
    }

    // Plan 279 E3.d (P9): a named carrier is judged in every entry point as
    // the fn type it stands for — before, it was not judged in any of them.
    #[test]
    fn named_carrier_is_the_fn_type_it_stands_for() {
        let none: Vec<GenericParam> = Vec::new();
        let own = handler_decls(markers());
        let row = |t: &TypeRef, g: &[GenericParam]| {
            fn_row_of_type(t, &own, g, String::new(), None).map(|r| (r.clone(), matches!(r, Row::Slot { proven: true, .. })))
        };
        // The bound is written on the carrier: proven with and without the
        // written argument.
        assert_eq!(row(&carrier(&[]), &none).map(|(_, p)| p), Some(true));
        assert_eq!(row(&carrier(&[named("Io")]), &none).map(|(_, p)| p), Some(true));
        // A carrier whose variable is unbounded is proven only by the frame's
        // row variable, when that one forbids the marker.
        let open = handler_decls(&[]);
        let open_row = |g: &[GenericParam]| {
            fn_row_of_type(&carrier(&[named("E")]), &open, g, String::new(), None)
                .map(|r| matches!(r, Row::Slot { proven: true, .. }))
        };
        assert_eq!(open_row(&[row_var("E", markers(), false)]), Some(true));
        assert_eq!(open_row(&[row_var("E", &[], true)]), Some(false));
        assert_eq!(open_row(&none), Some(false));
        // The carrier's bound does not forbid the marker: `Undecided`.
        let open = handler_decls(&["Db"]);
        assert!(!(fn_row_of_type(&carrier(&[]), &open, &none, String::new(), None)
            .map(|r| matches!(r, Row::Slot { proven: true, .. }))
            .unwrap_or(false)));
        // Not a fn-shaped name: nothing to judge.
        assert!(carrier_fn_type(&named("int"), &own, 0).is_none());
    }

    #[test]
    fn carrier_row_is_rendered_expanded() {
        let own = handler_decls(&["Exclusive"]);
        let row = slot_of_type(&carrier(&[named("Io")]), &own, &[], "the field `h`").unwrap();
        let Row::Slot { what, .. } = row else { panic!("a slot") };
        assert_eq!(what, "the field `h` (row `fn(..) Io -> ..`)");
    }

    fn row_var(name: &str, forbid: &[&str], effects_bound: bool) -> GenericParam {
        let mut g = GenericParam::unbounded(name.to_string(), Span::new(0, 0));
        g.effects_bound = effects_bound;
        g.forbid = forbid.iter().map(|n| named(n)).collect();
        g
    }

    // One sequential test on purpose (the classifier's own precedent): a
    // wrong rule fails at its first line.
    #[test]
    fn slot_is_proven_only_by_an_explicit_forbid() {
        let none: Vec<GenericParam> = Vec::new();
        // D493 §2 amendment: a row without the prohibition proves nothing.
        assert_eq!(proven(&func(&[], &[]), &none), Some(false));
        assert_eq!(proven(&func(&["Io"], &[]), &none), Some(false));
        // `forbid Db` forbids a capability, not the marker.
        assert_eq!(proven(&func(&["Io"], &["Db"]), &none), Some(false));
        assert_eq!(proven(&func(&[], &["Exclusive"]), &none), Some(false));
        assert_eq!(proven(&func(&[], markers()), &none), Some(true));
        assert_eq!(proven(&func(&["Io"], &["Exclusive", "SameThread", "Db"]), &none), Some(true));
        // A marker NAMED in the effects half is no prohibition (D493,
        // amendment of 2026-12-08 item 5: a plain slot takes a marked value).
        assert_eq!(proven(&func(&["Exclusive"], &[]), &none), Some(false));
        assert_eq!(proven(&func(&["Io", "Exclusive"], &["Db"]), &none), Some(false));
        // A row variable is proven by its bound only.
        assert_eq!(proven(&func(&["E"], &[]), &[row_var("E", &[], true)]), Some(false));
        assert_eq!(proven(&func(&["E"], &[]), &[row_var("E", &["Db"], false)]), Some(false));
        assert_eq!(proven(&func(&["E"], &[]), &[row_var("E", markers(), false)]), Some(true));
        // A name that is not a row variable of this fn is an ordinary effect.
        assert_eq!(proven(&func(&["E"], &[]), &none), Some(false));
        // Not a fn type: nothing to judge.
        assert_eq!(proven(&named("int"), &none), None);
    }

    // Owner's decision 2026-12-08, «Правило полного запрета»: a slot passes a
    // value only when it forbids EVERY marker of the table. Proven on a table
    // of two markers; also test a synthetic second name.
    #[test]
    fn slot_must_forbid_every_marker_of_the_table() {
        let two: &[&'static str] = &["Exclusive", "Second"];
        let none: Vec<GenericParam> = Vec::new();
        let judged = |t: &TypeRef, g: &[GenericParam]| {
            fn_row_of_type_in(t, &HashMap::new(), g, String::new(), None, two)
                .map(|r| match r {
                    Row::Slot { proven, missing, .. } => (proven, missing),
                    _ => panic!("a slot"),
                })
        };
        // Forbidding the first marker only: the second is named.
        assert_eq!(judged(&func(&[], &[]), &none), Some((false, vec!["Exclusive", "Second"])));
        assert_eq!(judged(&func(&[], &["Exclusive"]), &none), Some((false, vec!["Second"])));
        assert_eq!(judged(&func(&[], &["Second"]), &none), Some((false, vec!["Exclusive"])));
        assert_eq!(judged(&func(&["Io"], &["Exclusive", "Db"]), &none), Some((false, vec!["Second"])));
        // Both forbidden — in any order, beside other names.
        assert_eq!(judged(&func(&["Io"], &["Second", "Exclusive"]), &none), Some((true, vec![])));
        // Through the bound of a row variable.
        assert_eq!(judged(&func(&["E"], &[]), &[row_var("E", &["Exclusive"], false)]), Some((false, vec!["Second"])));
        assert_eq!(judged(&func(&["E"], &[]), &[row_var("E", &["Second", "Exclusive"], true)]), Some((true, vec![])));
        // On a carrier: its bound must forbid both.
        let g = GenericParam {
            forbid: vec![named("Exclusive")],
            ..row_var("E", &[], false)
        };
        let td = TypeDecl {
            name: "Handler".to_string(),
            generics: vec![g],
            kind: TypeDeclKind::Newtype(func(&["E"], &[])),
            ..TypeDecl::default()
        };
        let own = HashMap::from([("Handler".to_string(), &*Box::leak(Box::new(td)))]);
        let row = fn_row_of_type_in(&carrier(&[]), &own, &none, String::new(), None, two).unwrap();
        assert!(matches!(&row, Row::Slot { proven: false, missing, .. } if missing == &["Second"]));
        // An unbounded carrier, a carrier over a plain fn type and a
        // non-carrier name all leave every marker unforbidden.
        let open = handler_decls(&[]);
        assert_eq!(
            fn_row_of_type_in(&carrier(&[]), &open, &none, String::new(), None, two).unwrap(),
            Row::Slot { proven: false, missing: vec!["Exclusive", "Second"], what: String::new(), param: None }
        );
        assert_eq!(carrier_unforbidden(&carrier(&[]), &own, 0, two), vec!["Second"]);
        assert_eq!(carrier_unforbidden(&func(&[], &[]), &own, 0, two), vec!["Exclusive", "Second"]);
        assert_eq!(carrier_unforbidden(&named("int"), &own, 0, two), vec!["Exclusive", "Second"]);
        // Against today's one-marker table the same carrier is proven: the
        // rule changes nothing while the table has one member.
        assert!(!carrier_row_variable_forbids(&carrier(&[]), &own, 0, two));
        assert!(carrier_row_variable_forbids(&carrier(&[]), &own, 0, &["Exclusive"]));

        // The refusal names the marker left unforbidden.
        assert_eq!(
            unfit_undecided_msg("E_FIBER_UNSAFE_ARG", "argument `h`", "the slot", "parameter `h`", &["Second"]),
            "[E_FIBER_UNSAFE_ARG] argument `h` passed to the slot is not proven free of `Second` \
             (`Undecided`): it is read from parameter `h`, whose row has no `forbid Second` (D493 \
             §2, amendment of 2026-12-08). Fix: add `forbid Second` to \
             the row of that slot."
        );
        // Both missing: the whole row of them, and the rule said in the text.
        let both = unfit_undecided_msg("E_FIBER_UNSAFE_ARG", "argument `h`", "the slot", "parameter `h`", &["Exclusive", "Second"]);
        assert!(both.contains("not proven free of the marker effects"), "{both}");
        assert!(both.contains("has no `forbid Exclusive Second`"), "{both}");
        assert!(both.contains("must forbid every marker effect of the table"), "{both}");
        // Today's one-marker table: the wording a carrier has always had.
        assert_eq!(
            unfit_undecided_msg("E_FIBER_UNSAFE_ARG", "argument `h`", "the slot", "parameter `h`", &["Exclusive"]),
            "[E_FIBER_UNSAFE_ARG] argument `h` passed to the slot is not proven free of `Exclusive` \
             (`Undecided`): it is read from parameter `h`, whose row has no `forbid Exclusive` (D493 \
             §2, amendment of 2026-12-08). Fix: add `forbid Exclusive` to \
             the row of that slot."
        );
    }

    // Plan 279 P12: what a frame returns is the worst row over every value
    // it returns; nothing returned is not a proof (the declared return row
    // stays an unproven slot).
    #[test]
    fn returned_verdict_is_the_worst_row() {
        let clean = RetVerdict::Known(Marks::default());
        let exclusive = RetVerdict::Known(Marks::from_names(&["Exclusive"]));
        let owner = RetVerdict::Known(Marks::from_names(&["SameThread"]));
        let both = RetVerdict::Known(Marks::from_names(&["Exclusive", "SameThread"]));
        assert_eq!(worst_of([]), clean);
        assert_eq!(worst_of([clean, clean]), clean);
        assert_eq!(worst_of([clean, exclusive]), exclusive);
        assert_eq!(worst_of([exclusive, clean]), exclusive);
        assert_eq!(worst_of([clean, RetVerdict::Unknown]), RetVerdict::Unknown);
        assert_eq!(worst_of([RetVerdict::Unknown, exclusive]), RetVerdict::Unknown);
        assert_eq!(worst_of([owner, exclusive]), both);
        assert_eq!(worst_of([exclusive, owner]), both);
    }

    #[test]
    fn partial_contracts_check_only_the_prohibited_markers() {
        assert!(Marks::from_names(&["MainThread"]).violates(&["SameThread"]));
        assert!(!Marks::from_names(&["SameThread"]).violates(&["SameThread"]));
        let cases: &[&[&str]] = &[&[], &["Exclusive"], &["SameThread"], &["Exclusive", "SameThread"]];
        for (value, names) in cases.iter().enumerate() {
            for (allowed, open) in cases.iter().enumerate() {
                assert_eq!(Marks::from_names(names).violates(open), value & !allowed != 0,
                           "value={names:?}, permitted={open:?}");
            }
        }
    }

    #[test]
    fn rendered_row_names_the_prohibition() {
        assert_eq!(render_fn_row(&func(&[], &[])), "fn(..) -> ..");
        assert_eq!(render_fn_row(&func(&["Job", "Io"], &["Db"])), "fn(..) Job Io, forbid Db -> ..");
        assert_eq!(render_fn_row(&func(&[], &["Exclusive"])), "fn(..) forbid Exclusive -> ..");
    }

    #[test]
    fn record_shorthand_fields_bind_their_own_name() {
        let pat = Pattern::Record {
            type_path: None,
            fields: vec![crate::ast::RecordPatternField {
                name: "tx".to_string(),
                pattern: None,
                span: Span::new(5, 7),
            }],
            rest: false,
            span: Span::new(0, 9),
        };
        let mut out = Vec::new();
        pattern_names(&pat, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, "tx");
        assert_eq!((out[0].1.start, out[0].1.end), (5, 7));
    }

    #[test]
    fn forbid_refs_reach_every_fn_type_of_a_tree() {
        // `([]fn() Exclusive, forbid Exclusive -> (), fn() forbid Db -> int)`
        let ty = TypeRef::Tuple(
            vec![
                TypeRef::Array(Box::new(func(&["Exclusive"], &["Exclusive"])), Span::new(0, 0)),
                func(&[], &["Db"]),
            ],
            Span::new(0, 0),
        );
        let mut out = Vec::new();
        forbid_refs(&ty, &mut out);
        let names: Vec<&str> = out.iter().filter_map(|(_, f)| effect_name(f)).collect();
        assert_eq!(names, vec!["Exclusive", "Db"]);
    }
}
/// #2577, D493: the resource pass and the row judge refuse one call site.
/// Only a row that carries `Exclusive` repeats the resource cause; the row
/// that answers `SameThread` (or is an unproven slot) is another cause, and
/// the resource refusal of the same site stays.
#[cfg(test)]
mod boundary_cause_tests {
    use super::*;
    use crate::lexer::lex;
    use crate::parser::Parser;

    const STACK: usize = 16 * 1024 * 1024;

    // The judge walks a module without the resolution maps the type checker
    // fills in (an empty map answers "unknown", and the walk goes deep); a
    // test thread's default stack is too small for it.
    fn refusals(src: &'static str) -> (usize, usize, usize) {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(move || {
                let mut p = Parser::new(lex(src).unwrap());
                let module = p.parse_module().unwrap();
                let mut errors = Vec::new();
                check_exclusive(&module, &HashMap::new(), &HashMap::new(), &HashMap::new(), &mut errors);
                let fiber: Vec<_> = errors
                    .iter()
                    .filter(|d| d.message.starts_with("[E_FIBER_UNSAFE_CALL]"))
                    .map(|d| d.message.as_str())
                    .collect();
                let count = |needle: &str| fiber.iter().filter(|m| m.contains(needle)).count();
                (
                    count("requires `SameThread`"),
                    count("carries the marker effect `Exclusive`"),
                    count("cannot prove exclusive access"),
                )
            })
            .unwrap()
            .join()
            .unwrap()
    }

    // `SameThread` + `Exclusive`: the judge says `SameThread`, the resource
    // refusal of the same site is kept.
    #[test]
    fn same_thread_and_exclusive_keeps_the_resource_refusal() {
        let (same, exclusive, resource) = refusals(
            "
            fn both() SameThread Exclusive -> () {}
            fn main() {
                ro task2 = both
                supervised { spawn { task2() } }
            }
            ",
        );
        assert_eq!(
            (same, exclusive, resource),
            (1, 0, 1),
            "one refusal per cause"
        );
    }

    // One `Exclusive`: the row's exact refusal is the one, no double.
    #[test]
    fn exclusive_alone_is_reported_once() {
        let (same, exclusive, resource) = refusals(
            "
            fn task() Exclusive -> () {}
            fn main() {
                ro f = task
                supervised { spawn { f() } }
            }
            ",
        );
        assert_eq!(
            (same, exclusive, resource),
            (0, 1, 0),
            "no double of one cause"
        );
    }
}
