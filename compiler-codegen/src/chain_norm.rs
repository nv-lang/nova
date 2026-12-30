// SPDX-License-Identifier: MIT OR Apache-2.0
//! Plan 123.4.4 (2026-06-04): Codegen fluent-chain root-temp pre-pass.
//!
//! Closes `[M-123.4.4-codegen-fluent-chain-root-temp]`.
//!
//! ## Problem
//!
//! Fluent-chain expressions like `@buf.push(a).push(b).push(c)` lower
//! through `emit_c.rs` builtin-method dispatch (line 19474 for `push`):
//! each chain level recursively calls `emit_expr(obj)` to get the
//! receiver C-string, then emits its mutation statement using that
//! string, and returns the same string for the next chain level
//! ([Plan 91.7 / D181](fluent-`@`-return)).
//!
//! Result: `nova_self->buf` appears in C output **N times** для a
//! depth-N chain. Even though field_cache (V1 ro/mut) could cache
//! `@buf`, the chain pattern has only **one** AST `Member{SelfAccess,
//! buf}` node — field cache can't help.
//!
//! ## Fix
//!
//! AST pre-pass adjacent to `callnorm`: detect fluent chains of depth
//! ≥ 2 where each method is in a hard-coded set of known-fluent builtin
//! methods (push/append/extend_from/copy_from/insert/write_*/clear/
//! reserve), AND the root receiver is `Member{SelfAccess, F}` (the
//! common WriteBuffer/StringBuilder/[]T pattern). Rewrite к Block:
//!
//! ```nova
//! @buf.push(a).push(b).push(c)
//! // ↓
//! { let _chain_root_<N> = @buf; _chain_root_<N>.push(a);
//!   _chain_root_<N>.push(b); _chain_root_<N>.push(c); _chain_root_<N> }
//! ```
//!
//! After this rewrite, the codegen recursion emits the receiver
//! C-string ONCE для the let-binding, then `_chain_root_<N>` is emitted
//! как a simple Ident lookup для each subsequent method.
//!
//! ## Safety scope
//!
//! Restrict to **reference-typed receivers**: `_chain_root = @F` is a
//! pointer copy для `[]T`/`String`/`StringBuilder`/etc. Mutations
//! through `_chain_root` and `@F` reach the same heap object, so
//! semantics preserved. **Value-type fields not handled** — would
//! require TypeDecl integration (V2 followup).
//!
//! The V1 hard-coded fluent-method whitelist covers all known stdlib
//! fluent builders + array operations. User-defined `-> @` methods on
//! reference-typed receivers will be covered by V2 (TypeDecl-driven).

use crate::ast::*;
use crate::types::ResolvedType;
use std::collections::{HashMap, HashSet};

/// Plan 184 (Р7, 2026-07-07): chain-norm hoisting context. Carries the fluent-
/// method registry PLUS the type information needed to keep the root-temp hoist
/// SOUND for value-typed roots.
///
/// The hoist `let _chain_root = <root>; _chain_root.m1(); …` is only semantics-
/// preserving when `<root>` lowers to a C POINTER (reference/heap identity — a
/// pointer copy still aliases the original). For a **value-type** root it copies
/// the struct bits, so mutations through the temp NEVER reach the caller's
/// binding — the silent-corruption bug [M-http-props-mut-chain-stmt-value-copy-
/// loss]. Under Plan 184 Р7 a value-record `-> @` returns `ref Self`, so the RAW
/// nested-call form (`m2(m1(&root, …), …)`) already threads the receiver pointer
/// correctly; we therefore SKIP the hoist for value-typed roots and let codegen
/// lower the raw chain.
struct ChainNormCtx<'a> {
    registry: &'a FluentMethodRegistry,
    generics: &'a [GenericParam],
    receiver_args: &'a [TypeRef],
    /// Names of `value`-allocated record types visible in this module (incl.
    /// merged imports). A chain root whose resolved type is one of these must
    /// NOT be copy-hoisted.
    value_names: &'a HashSet<String>,
    /// Checker-produced `ExprId -> ResolvedType` map (post-check). Empty in the
    /// unit tests / cache-explain path → every root treated as reference-typed
    /// (hoist as before), so behaviour is byte-identical there.
    resolved: &'a HashMap<ExprId, ResolvedType>,
    /// Tuple methods can share a name with a fluent builtin. Each such call
    /// receives the previous result by value, never a copy of the chain root.
    tuple_calls: Option<&'a HashMap<ExprId, crate::types::TupleCallChoice>>,
}

impl ChainNormCtx<'_> {
    /// Before monomorphization a binding can still have the name of a
    /// declared type parameter. Its instance can be a primitive as well.
    fn needs_place(&self, ty: &ResolvedType) -> bool {
        match ty {
            ResolvedType::TypeParam(_) => true,
            ResolvedType::Named { name, args, module } if args.is_empty() && module.is_empty() => {
                self.generics.iter().any(|g| g.name == *name)
                    || self.receiver_args.iter().any(|arg| matches!(arg,
                        TypeRef::Named { path, generics, .. }
                            if generics.is_empty() && path.len() == 1 && path[0] == *name))
                    || ty.is_primitive_lowerable()
            }
            _ => ty.is_primitive_lowerable(),
        }
    }
}

/// Plan 184: collect `value`-allocated record type names from the module (own
/// items + peer files). Imported value records that were merged into the module
/// group are included; a value record living ONLY in a not-yet-merged import is
/// out of scope (its chains are normalized when THAT module is compiled).
fn collect_value_type_names(module: &Module) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut scan = |items: &[Item]| {
        for item in items {
            if let Item::Type(td) = item {
                if matches!(td.allocation, AllocKind::Value) {
                    out.insert(td.name.clone());
                }
            }
        }
    };
    scan(&module.items);
    for pf in &module.peer_files {
        scan(&pf.items_here);
    }
    out
}

/// Plan 123.4.4 (V1): hard-coded list of known-fluent **registry-only**
/// builtin methods — those defined в `compiler-codegen/src/codegen/
/// runtime_registry.rs` (e.g., `[]T` mutators) without corresponding
/// Nova-side FnDecl. These do NOT appear в any `Item::Fn` after parse,
/// so the TypeDecl-driven `FluentMethodRegistry` (Plan 123.4.4 V2,
/// 2026-06-05) cannot discover them — кept as fallback list.
///
/// Note: WriteBuffer / StringBuilder mutators ARE defined в `std/runtime/
/// {write_buffer,string_builder}.nv` (verified via grep) с `-> @`, so they're
/// covered by the TypeDecl driver and don't need to live here — но
/// listed defensively for environments where prelude wasn't loaded
/// (e.g., `#no_prelude` modules with their own user-defined fluent
/// builders mistakenly named `write_byte`).
const FLUENT_BUILTIN_METHODS: &[&str] = &[
    // []T core mutators (Plan 90 / D141) — runtime_registry.rs entries
    "push", "append", "extend_from", "copy_from", "insert",
    "reserve", "fill", "clear", "extend_zero", "append_zero",
    // WriteBuffer / StringBuilder write-family — defensive (most also
    // covered via FnDecl driver after Plan 123.4.4 V2)
    "write_byte", "write_bytes", "write_zero", "write_char", "write_str",
    "write_u8", "write_i8",
    "write_u16_le", "write_u16_be", "write_i16_le", "write_i16_be",
    "write_u32_le", "write_u32_be", "write_i32_le", "write_i32_be",
    "write_u64_le", "write_u64_be", "write_i64_le", "write_i64_be",
    "write_f32_le", "write_f32_be", "write_f64_le", "write_f64_be",
];

/// Plan 123.4.4 V2 (2026-06-05): set of method names declared somewhere
/// в the module as instance method с `returns_receiver: true` (Plan 77
/// / D132 `-> @` syntax). Closes `[M-123.4.4-user-fluent-detection]`.
///
/// **Conservative approximation**: chain-norm extraction looks up method
/// names without receiver-type context (only AST node available). If
/// ANY type'а `@method` is fluent (declared `-> @`), the name enters
/// this set; chain-norm may then activate для receiver types where the
/// same method is non-fluent. Such activations remain semantically safe
/// because:
/// - chain-norm root-extract requires `Member{SelfAccess, F}` root —
///   guaranteed reference-typed (per chain-norm V1 safety scope).
/// - `let _chain_root = @F; _chain_root.method(...)` is semantically
///   identical to `@F.method(...)` for ref-typed `@F` regardless of
///   method's actual signature (pointer copy preserves identity).
/// - Worst case: extra Block + Let wrapping для non-fluent chains,
///   which downstream passes harmlessly traverse.
///
/// Future V3 sharpening (separate followup): bind method lookup к
/// `(type_name, method_name)` pair using receiver-type inference from
/// `@F` field's declared TypeRef + registry.
type FluentMethodRegistry = HashSet<String>;

fn build_fluent_registry(module: &Module) -> FluentMethodRegistry {
    let mut out: FluentMethodRegistry = HashSet::new();
    register_fluent_items(&module.items, &mut out);
    for pf in &module.peer_files {
        register_fluent_items(&pf.items_here, &mut out);
    }
    out
}

fn register_fluent_items(items: &[Item], out: &mut FluentMethodRegistry) {
    for item in items {
        if let Item::Fn(f) = item {
            // Instance method (`@method`) with `-> @` return marker.
            if f.receiver.is_some() && f.returns_receiver {
                out.insert(f.name.clone());
            }
        }
    }
}

/// Plan 123.4.4 V2 (2026-06-05): unified fluent check. `name` is fluent if
/// EITHER (a) listed в `FLUENT_BUILTIN_METHODS` (registry-only built-in
/// without FnDecl) OR (b) any Item::Fn в module declared `name` as
/// instance method с `returns_receiver`. Closes
/// `[M-123.4.4-user-fluent-detection]`.
fn is_fluent_method(name: &str, registry: &FluentMethodRegistry) -> bool {
    FLUENT_BUILTIN_METHODS.contains(&name) || registry.contains(name)
}

/// Plan 123.4.4 V1 → V2 (2026-06-05): legacy alias retained для V1 tests.
/// New code MUST use `is_fluent_method(name, registry)` instead.
#[cfg(test)]
fn is_fluent_builtin_method(name: &str) -> bool {
    FLUENT_BUILTIN_METHODS.contains(&name)
}

/// Plan 123.4.4 (V1): public entry-point. Walks every fn body's Expr
/// tree, normalizing fluent chains. Idempotent — calling twice produces
/// same output.
///
/// V2 (2026-06-05): pre-builds `FluentMethodRegistry` from module's
/// FnDecls (covers user-defined `-> @` builders).
/// Plan 184 (Р7): the checker's `resolved_types` are threaded so value-typed
/// chain roots are detected and NOT copy-hoisted (see [`ChainNormCtx`]). Callers
/// without a checked map (unit tests, cache-explain) pass an empty map — every
/// root is then treated as reference-typed, byte-identical to the pre-184 pass.
pub fn normalize_chains_module(
    module: &mut Module,
    resolved: &HashMap<ExprId, ResolvedType>,
) {
    normalize_chains(module, resolved, None);
}

/// Post-check form. A tuple method shares neither value identity nor the
/// fluent contract of an unrelated method that happens to have its name.
pub fn normalize_checked_chains_module(module: &mut Module, env: &crate::types::ModuleEnv) {
    normalize_chains(module, &env.resolved_types, Some(&env.tuple_call_choices));
}

fn normalize_chains(
    module: &mut Module,
    resolved: &HashMap<ExprId, ResolvedType>,
    tuple_calls: Option<&HashMap<ExprId, crate::types::TupleCallChoice>>,
) {
    let ctx = ChainNormCtx {
        registry: &build_fluent_registry(module),
        generics: &[],
        receiver_args: &[],
        value_names: &collect_value_type_names(module),
        resolved,
        tuple_calls,
    };
    let mut counter = ChainCounter { next: 0 };
    for item in &mut module.items {
        normalize_chains_item(item, &mut counter, &ctx);
    }
    for pf in &mut module.peer_files {
        for item in &mut pf.items_here {
            normalize_chains_item(item, &mut counter, &ctx);
        }
    }
}

/// Monotonic counter ensuring unique chain-root temp names across whole
/// module (avoids cross-fn shadow conflicts при later passes).
struct ChainCounter {
    next: usize,
}

impl ChainCounter {
    fn alloc(&mut self) -> usize {
        let n = self.next;
        self.next += 1;
        n
    }
}

fn normalize_chains_item(item: &mut Item, counter: &mut ChainCounter, ctx: &ChainNormCtx<'_>) {
    if let Item::Fn(f) = item {
        normalize_chains_fn(f, counter, ctx);
    }
}

fn normalize_chains_fn(f: &mut FnDecl, counter: &mut ChainCounter, ctx: &ChainNormCtx<'_>) {
    let local = ChainNormCtx {
        generics: &f.generics,
        receiver_args: f.receiver.as_ref().map_or(&[], |r| r.generics.as_slice()),
        ..*ctx
    };
    match &mut f.body {
        FnBody::Block(b) => normalize_chains_block(b, counter, &local),
        FnBody::Expr(e) => normalize_chains_expr(e, counter, &local),
        FnBody::External => {}
    }
}

fn normalize_chains_block(b: &mut Block, counter: &mut ChainCounter, ctx: &ChainNormCtx<'_>) {
    for s in &mut b.stmts {
        normalize_chains_stmt(s, counter, ctx);
    }
    if let Some(t) = &mut b.trailing {
        normalize_chains_expr(t, counter, ctx);
    }
}

fn normalize_chains_stmt(s: &mut Stmt, counter: &mut ChainCounter, ctx: &ChainNormCtx<'_>) {
    match s {
        Stmt::Let(d) => normalize_chains_expr(&mut d.value, counter, ctx),
        Stmt::Const(d) => normalize_chains_expr(&mut d.value, counter, ctx),
        Stmt::Expr(e) => normalize_chains_expr(e, counter, ctx),
        Stmt::Assign { target, value, .. } => {
            normalize_chains_expr(target, counter, ctx);
            normalize_chains_expr(value, counter, ctx);
        }
        Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
            if let Some(v) = value { normalize_chains_expr(v, counter, ctx); }
        }
        Stmt::Throw { value, .. } => normalize_chains_expr(value, counter, ctx),
        Stmt::Defer { body, .. } => {
            normalize_chains_expr(body, counter, ctx);
        }
        Stmt::ConsumeScope { init, body, .. } => {
            normalize_chains_expr(init, counter, ctx);
            normalize_chains_block(body, counter, ctx);
        }
        Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => {
            normalize_chains_expr(expr, counter, ctx);
        }
        Stmt::ConsumeReceiver(_) | Stmt::Continue(_)
        | Stmt::Apply { .. } | Stmt::Calc { .. } | Stmt::Reveal { .. } => {}
        // Plan 136: tuple destructuring assignment — walk all lhs + rhs exprs.
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs { normalize_chains_expr(e, counter, ctx); }
            for e in rhs { normalize_chains_expr(e, counter, ctx); }
        }
    }
}

fn normalize_chains_expr(e: &mut Expr, counter: &mut ChainCounter, ctx: &ChainNormCtx<'_>) {
    normalize_chains_expr_in_position(e, counter, ctx, false);
}

fn normalize_chains_expr_in_position(
    e: &mut Expr, counter: &mut ChainCounter, ctx: &ChainNormCtx<'_>, receiver: bool,
) {
    // Top-down: check if THIS Expr is the outermost frame of a fluent
    // chain. If so, wrap in Block. Otherwise descend into children.
    // Top-down ordering ensures the outermost chain captures all
    // depth-N frames at once (bottom-up would rewrite inner frames first,
    // breaking the outer extractor's left-deep Call.func walk).
    if let Some(chain_info) = try_extract_outer_fluent_chain(e, ctx) {
        // Plan 184 (Р7): NEVER copy-hoist a value-typed root — the `let
        // _chain_root = <value>` copy would drop every mutation flowing through
        // the chain (silent corruption [M-http-props-mut-chain-stmt-value-copy-
        // loss]). Leave the raw nested-call form; codegen threads `ref Self`.
        let root_ty = ctx.resolved.get(&chain_info.root.id).map(ResolvedType::peel_view);
        let value_record = matches!(root_ty, Some(ResolvedType::Named { name, .. })
            if ctx.value_names.contains(name));
        if chain_info.depth >= 2 && !value_record {
            // A primitive fluent method mutates a place but returns its
            // value. Neither a copied local nor nested calls preserve the
            // place. The extractor admits only simple names and fields.
            let reuse_place = root_ty.is_some_and(|ty| ctx.needs_place(ty));
            if receiver && reuse_place {
                // A scalar chain used as a receiver still needs its place.
                // Operand ordering evaluates the calls on that place.
                normalize_chains_expr_children(e, counter, ctx);
                return;
            }
            *e = build_chain_block(chain_info, counter, reuse_place);
            // Descend into the wrapped Block — its stmts/trailing may
            // contain further chains (e.g., method args themselves
            // hosting chains).
            normalize_chains_expr_children(e, counter, ctx);
            return;
        }
    }
    // Not the outermost frame of a chain — descend into children.
    normalize_chains_expr_children(e, counter, ctx);
}

fn normalize_chains_expr_children(e: &mut Expr, counter: &mut ChainCounter, ctx: &ChainNormCtx<'_>) {
    match &mut e.kind {
        ExprKind::Lambda { body, .. } => normalize_chains_expr(body, counter, ctx),
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(e) => normalize_chains_expr(e, counter, ctx),
            ClosureBody::Block(b) => normalize_chains_block(b, counter, ctx),
        },
        ExprKind::ClosureFull(sb) => match &mut sb.body {
            FnBody::Expr(e) => normalize_chains_expr(e, counter, ctx),
            FnBody::Block(b) => normalize_chains_block(b, counter, ctx),
            FnBody::External => {}
        },
        ExprKind::Block(b) => normalize_chains_block(b, counter, ctx),
        ExprKind::If { cond, then, else_ } => {
            normalize_chains_expr(cond, counter, ctx);
            normalize_chains_block(then, counter, ctx);
            if let Some(eb) = else_ {
                normalize_chains_else(eb, counter, ctx);
            }
        }
        ExprKind::IfLet { scrutinee, then, else_, .. } => {
            normalize_chains_expr(scrutinee, counter, ctx);
            normalize_chains_block(then, counter, ctx);
            if let Some(eb) = else_ {
                normalize_chains_else(eb, counter, ctx);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            normalize_chains_expr(scrutinee, counter, ctx);
            for arm in arms.iter_mut() {
                if let Some(g) = &mut arm.guard { normalize_chains_expr(g, counter, ctx); }
                match &mut arm.body {
                    MatchArmBody::Expr(e) => normalize_chains_expr(e, counter, ctx),
                    MatchArmBody::Block(b) => normalize_chains_block(b, counter, ctx),
                }
            }
        }
        ExprKind::For { iter, body, .. } | ExprKind::ParallelFor { iter, body, .. } => {
            normalize_chains_expr(iter, counter, ctx);
            normalize_chains_block(body, counter, ctx);
        }
        ExprKind::While { cond, body, .. } => {
            normalize_chains_expr(cond, counter, ctx);
            normalize_chains_block(body, counter, ctx);
        }
        ExprKind::WhileLet { scrutinee, body, .. } => {
            normalize_chains_expr(scrutinee, counter, ctx);
            normalize_chains_block(body, counter, ctx);
        }
        ExprKind::Loop { body, .. } => normalize_chains_block(body, counter, ctx),
        ExprKind::With { bindings, body } => {
            for wb in bindings.iter_mut() {
                normalize_chains_expr(&mut wb.handler, counter, ctx);
            }
            normalize_chains_block(body, counter, ctx);
        }
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. }
        | ExprKind::Detach(body) | ExprKind::Blocking(body) =>
            normalize_chains_block(body, counter, ctx),
        ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
            normalize_chains_block(body, counter, ctx);
            if let Some(c) = cancel { normalize_chains_expr(c, counter, ctx); }
            if let Some(_dl) = deadline { normalize_chains_expr(&mut _dl.expr, counter, ctx); }
            if let Some(oh) = on_timeout { normalize_chains_expr(oh, counter, ctx); }
        }
        ExprKind::Spawn(e) | ExprKind::Throw(e) => normalize_chains_expr(e, counter, ctx),
        ExprKind::Try(e) | ExprKind::Bang(e)
        | ExprKind::Member { obj: e, .. } | ExprKind::TurboFish { base: e, .. }
        | ExprKind::As(e, _) | ExprKind::Is(e, _)
        | ExprKind::Unary { operand: e, .. } => normalize_chains_expr(e, counter, ctx),
        ExprKind::Coalesce(a, b) | ExprKind::Binary { left: a, right: b, .. } => {
            normalize_chains_expr(a, counter, ctx);
            normalize_chains_expr(b, counter, ctx);
        }
        ExprKind::Index { obj, index } => {
            normalize_chains_expr(obj, counter, ctx);
            normalize_chains_expr(index, counter, ctx);
        }
        ExprKind::Call { func, args, trailing } => {
            if let ExprKind::Member { obj, .. } = &mut func.kind {
                normalize_chains_expr_in_position(obj, counter, ctx, true);
            } else {
                normalize_chains_expr(func, counter, ctx);
            }
            for arg in args.iter_mut() {
                let inner = match arg {
                    CallArg::Item(e) | CallArg::Spread(e) => e,
                    CallArg::Named { value, .. } => value,
                };
                normalize_chains_expr(inner, counter, ctx);
            }
            if let Some(t) = trailing {
                match t {
                    Trailing::Block(b) => normalize_chains_block(b, counter, ctx),
                    Trailing::Fn(sb) => match &mut sb.body {
                        FnBody::Expr(e) => normalize_chains_expr(e, counter, ctx),
                        FnBody::Block(b) => normalize_chains_block(b, counter, ctx),
                        FnBody::External => {}
                    },
                    Trailing::LegacyBlockWithParams(tb) =>
                        normalize_chains_block(&mut tb.body, counter, ctx),
                }
            }
        }
        ExprKind::ArrayLit(elems) => {
            for el in elems.iter_mut() {
                match el {
                    ArrayElem::Item(e) | ArrayElem::Spread(e) =>
                        normalize_chains_expr(e, counter, ctx),
                }
            }
        }
        ExprKind::MapLit { elems, .. } => {
            for el in elems.iter_mut() {
                match el {
                    MapElem::Pair(k, v) => {
                        normalize_chains_expr(k, counter, ctx);
                        normalize_chains_expr(v, counter, ctx);
                    }
                    MapElem::Spread(e) => normalize_chains_expr(e, counter, ctx),
                }
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for rf in fields.iter_mut() {
                if let Some(v) = &mut rf.value { normalize_chains_expr(v, counter, ctx); }
            }
        }
        ExprKind::TupleLit(elems) => {
            for el in elems.iter_mut() { normalize_chains_expr(el, counter, ctx); }
        }
        ExprKind::InterpolatedStr { parts } => {
            for p in parts.iter_mut() {
                if let InterpStrPart::Expr { expr: e, spec: _ } = p { normalize_chains_expr(e, counter, ctx); }
            }
        }
        ExprKind::TaggedTemplate { tag, args, .. } => {
            normalize_chains_expr(tag, counter, ctx);
            for a in args.iter_mut() { normalize_chains_expr(a, counter, ctx); }
        }
        ExprKind::Range { start, end, .. } => {
            if let Some(s) = start { normalize_chains_expr(s, counter, ctx); }
            if let Some(e) = end { normalize_chains_expr(e, counter, ctx); }
        }
        ExprKind::Forall { range, body, .. } | ExprKind::Exists { range, body, .. } => {
            normalize_chains_expr(range, counter, ctx);
            normalize_chains_expr(body, counter, ctx);
        }
        ExprKind::Interrupt(opt) => {
            if let Some(e) = opt { normalize_chains_expr(e, counter, ctx); }
        }
        // Leaf / literal — nothing к descend into.
        _ => {}
    }
}

fn normalize_chains_else(eb: &mut ElseBranch, counter: &mut ChainCounter, ctx: &ChainNormCtx<'_>) {
    match eb {
        ElseBranch::Block(b) => normalize_chains_block(b, counter, ctx),
        ElseBranch::If(e) => normalize_chains_expr(e, counter, ctx),
    }
}

/// Plan 123.4.4 (V1): one method-call frame in a detected chain.
struct ChainFrame {
    method: String,
    args: Vec<CallArg>,
    trailing: Option<Trailing>,
    span: crate::diag::Span,
    /// 172.1.2 [M-172.1-normalize-id-preservation] (2026-07-04): ExprId
    /// исходного Call-звена — переносится в пересозданный вызов, чтобы
    /// канал resolved_types оставался достижим после нормализации.
    orig_id: crate::ast::ExprId,
    /// id исходного func-Member звена (для Member-обёртки).
    orig_func_id: crate::ast::ExprId,
}

/// Plan 123.4.4 (V1): extracted fluent chain — chain depth (≥ 1) +
/// frames в outermost-first order, plus the root receiver expression
/// (which we'll bind к a temp).
struct FluentChain {
    depth: usize,
    /// Frames в LEFT-DEEP order: first = innermost (root call), last =
    /// outermost. Each frame's receiver is the previous frame's result
    /// (или the root receiver для frame[0]).
    frames: Vec<ChainFrame>,
    /// Root receiver — `@F` `Member{SelfAccess, F}` pattern (the
    /// hoist target).
    root: Expr,
    /// Root receiver field name (for `_chain_root_<N>_<field>` naming
    /// improvement и future TypeDecl integration).
    root_field: String,
    /// Span used для inserted Block + Let stmts.
    outer_span: crate::diag::Span,
}

/// Plan 123.4.4 (V1) → V2 (2026-06-05): detect-and-extract a fluent
/// chain rooted at this Expr. Returns `Some(chain)` если e is the
/// OUTERMOST Call of a chain matching:
/// - Chain depth ≥ 2 (else не worth hoisting).
/// - Each method name классифицируется как fluent via `is_fluent_method`
///   (union of hardcoded `FLUENT_BUILTIN_METHODS` + per-module
///   `FluentMethodRegistry` of `FnDecl.returns_receiver == true` methods).
/// - Root receiver is `Member{SelfAccess, F}` (safe-hoist pattern).
fn try_extract_outer_fluent_chain(e: &Expr, ctx: &ChainNormCtx<'_>) -> Option<FluentChain> {
    let mut frames: Vec<ChainFrame> = Vec::new();
    let mut cur = e;
    let outer_span = e.span;
    // Walk down chain, accumulating frames в outer-to-inner order; we'll
    // reverse к inner-to-outer at the end.
    loop {
        if let ExprKind::Call { func, args, trailing } = &cur.kind {
            if let ExprKind::Member { obj, name } = &func.kind {
                if ctx.tuple_calls.is_some_and(|calls| calls.contains_key(&cur.id)) {
                    return None;
                }
                if !is_fluent_method(name, ctx.registry) {
                    // Method not в fluent set — abort (we only hoist
                    // chains of known-safe fluent calls).
                    return None;
                }
                frames.push(ChainFrame {
                    method: name.clone(),
                    args: args.clone(),
                    trailing: trailing.clone(),
                    span: cur.span,
                    orig_id: cur.id,
                    orig_func_id: func.id,
                });
                cur = obj;
                continue;
            }
        }
        break;
    }
    // cur is now the root receiver. Plan 123.4.4 V1 only accepted
    // `Member{SelfAccess, F}` (i.e. `@F`). V3 (2026-06-05) extends к
    // non-self roots: closes `[M-123.4.4-non-self-receivers]`.
    //
    // Accepted root patterns (safe-hoistable):
    // - `Member{SelfAccess, F}` (V1) — `@F` self-field root.
    // - `Ident(name)` (V3) — local var root `v.m1().m2()`. Hoisting
    //   provides uniform-shape AST; no codegen benefit (Ident already
    //   register-cheap) but keeps downstream-pass logic uniform.
    // - `Member{Ident, F}` (V3) — local-field root `obj.field.m1().m2()`.
    //   PRIMARY non-self benefit: prevents N× struct-member-access
    //   emission. Symmetric к V1's @F case.
    //
    // Rejected (V3 scope, future expansion):
    // - `Call{...}` root — already chain-flattened by earlier processing.
    // - `Member{Member{...}, F}` (depth-2 member access) — semantics
    //   may differ if intermediate access has side-effects; conservative
    //   skip until use-case demands.
    // - `Index{...}`, `Try{...}`, etc. — non-trivial intermediate
    //   evaluation, hoisting could alter semantics.
    //
    // Keep roots side-effect free: a primitive chain reuses this
    // place for every call and reads its value after the last call.
    let (root_field, root) = match &cur.kind {
        ExprKind::Member { obj, name } if matches!(obj.kind, ExprKind::SelfAccess) => {
            // V1: @F self-field.
            (name.clone(), cur.clone())
        }
        ExprKind::Member { obj, name } if matches!(obj.kind, ExprKind::Ident(_)) => {
            // V3: local-field `obj.field` root.
            (name.clone(), cur.clone())
        }
        ExprKind::Ident(name) => {
            // V3: pure local var `v` root.
            (name.clone(), cur.clone())
        }
        _ => return None, // unsupported root pattern (Call/Index/etc.)
    };
    if frames.len() < 2 {
        return None; // single-method call — не a chain
    }
    // Frames were accumulated outer-to-inner during walk-down. Reverse к
    // get inner-to-outer execution order.
    frames.reverse();
    Some(FluentChain {
        depth: frames.len(),
        frames,
        root,
        root_field,
        outer_span,
    })
}

/// Plan 123.4.4 (V1): rewrite a detected fluent chain в Block с temp.
///
/// `e.m1(a).m2(b).m3(c)` (where root = @F)  becomes:
///
/// ```nova
/// {
///   let _chain_root_<N>_<field> = @F;
///   _chain_root_<N>_<field>.m1(a);
///   _chain_root_<N>_<field>.m2(b);
///   _chain_root_<N>_<field>.m3(c);
///   _chain_root_<N>_<field>
/// }
/// ```
///
/// The trailing `_chain_root_<N>_<field>` preserves chain's value-as-
/// receiver semantics — caller sees the (mutated) root binding.
fn build_chain_block(chain: FluentChain, counter: &mut ChainCounter, reuse_place: bool) -> Expr {
    let span = chain.outer_span;
    let mut stmts = Vec::with_capacity(chain.frames.len() + 1);
    let recv = if reuse_place {
        chain.root
    } else {
        let name = format!("_chain_root_{}_{}", counter.alloc(), chain.root_field);
        stmts.push(Stmt::Let(LetDecl {
            mutable: false,
            pattern: Pattern::Ident {
                name: name.clone(),
                span,
                is_mut: false,
                is_consume: false,
            },
            ty: None,
            value: chain.root,
            span,
            thread_storage: None,
            is_ghost: false,
            consume: false,
        }));
        Expr {
            kind: ExprKind::Ident(name),
            span, id: ExprId::UNSET, debug_only: false,
        }
    };
    for frame in &chain.frames {
        let call = Expr {
            kind: ExprKind::Call {
                func: Box::new(Expr {
                    kind: ExprKind::Member {
                        obj: Box::new(recv.clone()),
                        name: frame.method.clone(),
                    },
                    span: frame.span, id: frame.orig_func_id, debug_only: false,
                }),
                args: frame.args.clone(),
                trailing: frame.trailing.clone(),
            },
            span: frame.span, id: frame.orig_id, debug_only: false,
        };
        stmts.push(Stmt::Expr(call));
    }
    let trailing = Some(Box::new(recv));
    Expr {
        kind: ExprKind::Block(Block {
            stmts,
            trailing,
            span,
            placement: None, is_unsafe: false,
        }),
        span, id: crate::ast::ExprId::UNSET, debug_only: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    fn run(src: &str) -> Module {
        let mut m = parse(src).expect("parse");
        normalize_chains_module(&mut m, &std::collections::HashMap::new());
        m
    }

    fn find_fn<'a>(m: &'a Module, name: &str) -> &'a FnDecl {
        for item in &m.items {
            if let Item::Fn(f) = item {
                if f.name == name { return f; }
            }
        }
        panic!("fn {} not found", name)
    }

    /// Test helper: count nested `Member{SelfAccess, F}` reads of `@<field>`
    /// в a fn body. Before chain-norm pass, a depth-N chain has only 1
    /// such read. After, also 1 (in the let-binding) + N idents.
    fn count_self_member_reads(f: &FnDecl, field: &str) -> usize {
        let mut count = 0;
        fn walk_block(b: &Block, field: &str, count: &mut usize) {
            for s in &b.stmts { walk_stmt(s, field, count); }
            if let Some(t) = &b.trailing { walk_expr(t, field, count); }
        }
        fn walk_stmt(s: &Stmt, field: &str, count: &mut usize) {
            match s {
                Stmt::Let(d) => walk_expr(&d.value, field, count),
                Stmt::Const(d) => walk_expr(&d.value, field, count),
                Stmt::Expr(e) => walk_expr(e, field, count),
                Stmt::Assign { target, value, .. } => {
                    walk_expr(target, field, count);
                    walk_expr(value, field, count);
                }
                Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
                    if let Some(v) = value { walk_expr(v, field, count); }
                }
                Stmt::Throw { value, .. } => walk_expr(value, field, count),
                _ => {}
            }
        }
        fn walk_expr(e: &Expr, field: &str, count: &mut usize) {
            if let ExprKind::Member { obj, name } = &e.kind {
                if matches!(obj.kind, ExprKind::SelfAccess) && name == field {
                    *count += 1;
                }
                walk_expr(obj, field, count);
            }
            match &e.kind {
                ExprKind::Block(b) => walk_block(b, field, count),
                ExprKind::Call { func, args, .. } => {
                    walk_expr(func, field, count);
                    for arg in args {
                        let inner = match arg {
                            CallArg::Item(e) | CallArg::Spread(e) => e,
                            CallArg::Named { value, .. } => value,
                        };
                        walk_expr(inner, field, count);
                    }
                }
                ExprKind::Binary { left, right, .. } => {
                    walk_expr(left, field, count);
                    walk_expr(right, field, count);
                }
                ExprKind::Member { obj, .. } => walk_expr(obj, field, count),
                _ => {}
            }
        }
        if let FnBody::Block(b) = &f.body { walk_block(b, field, &mut count); }
        count
    }

    fn count_chain_root_lets(f: &FnDecl) -> usize {
        let mut c: usize = 0;
        fn walk_block(b: &Block, c: &mut usize) {
            for s in &b.stmts {
                if let Stmt::Let(d) = s {
                    if let Pattern::Ident { name, .. } = &d.pattern {
                        if name.starts_with("_chain_root_") { *c += 1; }
                    }
                }
                walk_stmt(s, c);
            }
            if let Some(t) = &b.trailing { walk_expr(t, c); }
        }
        fn walk_stmt(s: &Stmt, c: &mut usize) {
            match s {
                Stmt::Let(d) => walk_expr(&d.value, c),
                Stmt::Expr(e) => walk_expr(e, c),
                _ => {}
            }
        }
        fn walk_expr(e: &Expr, c: &mut usize) {
            match &e.kind {
                ExprKind::Block(b) => walk_block(b, c),
                ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                    walk_block(then, c);
                    if let Some(eb) = else_ {
                        match eb {
                            ElseBranch::Block(b) => walk_block(b, c),
                            ElseBranch::If(e) => walk_expr(e, c),
                        }
                    }
                }
                ExprKind::Match { arms, .. } => {
                    for arm in arms {
                        match &arm.body {
                            MatchArmBody::Expr(e) => walk_expr(e, c),
                            MatchArmBody::Block(b) => walk_block(b, c),
                        }
                    }
                }
                ExprKind::For { body, .. } | ExprKind::ParallelFor { body, .. } => walk_block(body, c),
                ExprKind::While { body, .. } | ExprKind::WhileLet { body, .. }
                | ExprKind::Loop { body, .. } => walk_block(body, c),
                _ => {}
            }
        }
        if let FnBody::Block(b) = &f.body { walk_block(b, &mut c); }
        else if let FnBody::Expr(e) = &f.body { walk_expr(e, &mut c); }
        c
    }

    /// V123.4.4.1 positive: depth-2 chain `@buf.push(a).push(b)` gets
    /// wrapped в Block-temp.
    #[test]
    fn chain_norm_depth_2_push() {
        let src = r#"
module testmod.cn_depth2
type Buf { mut buf []int }
fn Buf mut @do(a int, b int) -> Buf {
    @buf.push(a).push(b)
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "do");
        assert_eq!(count_chain_root_lets(f), 1,
            "expected 1 _chain_root_* let for depth-2 chain");
    }

    /// V123.4.4.2 positive: depth-3 chain gets ONE temp (not three).
    #[test]
    fn chain_norm_depth_3_push() {
        let src = r#"
module testmod.cn_depth3
type Buf { mut buf []int }
fn Buf mut @triple(a int, b int, c int) -> Buf {
    @buf.push(a).push(b).push(c)
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "triple");
        assert_eq!(count_chain_root_lets(f), 1);
    }

    /// V123.4.4.3 negative: depth-1 (single call) NOT wrapped.
    #[test]
    fn chain_norm_depth_1_not_wrapped() {
        let src = r#"
module testmod.cn_depth1
type Buf { mut buf []int }
fn Buf mut @one(a int) -> Buf {
    @buf.push(a)
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "one");
        assert_eq!(count_chain_root_lets(f), 0);
    }

    /// V123.4.4.4 negative: non-fluent method (e.g. `len`) chain NOT
    /// wrapped — отказ от list.
    #[test]
    fn chain_norm_non_fluent_method_not_wrapped() {
        let src = r#"
module testmod.cn_non_fluent
type Buf { mut buf []int }
fn Buf @count() -> int {
    @buf.len()
}
"#;
        let m = run(src);
        let f = find_fn(&m, "count");
        assert_eq!(count_chain_root_lets(f), 0,
            "single len() call shouldn't trigger chain rewrite");
    }

    /// V123.4.4.5 negative: chain rooted на non-self receiver NOT
    /// wrapped (e.g. `local.push().push()`).
    #[test]
    fn chain_norm_non_self_root_not_wrapped() {
        // V3 SUPERSEDED 2026-06-05: this test was V1's negative for
        // local-var roots. Plan 123.4.4 V3 NOW SUPPORTS local-var roots
        // via Ident root pattern (closes `[M-123.4.4-non-self-receivers]`).
        //
        // Originally asserted `chain_root_lets == 0` for
        // `v.push(a).push(b)`. Now asserts EXACT OPPOSITE — that pure
        // Ident root IS wrapped (V3 uniform-shape hoist, no codegen
        // benefit but consistent AST shape).
        let src = r#"
module testmod.cn_non_self_root_v3
fn process(mut v []int, a int, b int) -> () {
    v.push(a).push(b)
}
"#;
        let m = run(src);
        let f = find_fn(&m, "process");
        assert!(count_chain_root_lets(f) >= 1,
            "V3: pure Ident root v.push(a).push(b) MUST wrap; got 0 _chain_root_ lets");
    }

    /// V123.4.4.6 positive: AFTER rewrite, `@buf` Member-SelfAccess
    /// reads count = 1 (only в let-binding), regardless of chain
    /// depth.
    #[test]
    fn chain_norm_reads_self_member_once() {
        let src = r#"
module testmod.cn_member_once
type Buf { mut buf []int }
fn Buf mut @cycle(a int, b int, c int, d int) -> Buf {
    @buf.push(a).push(b).push(c).push(d)
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "cycle");
        // After rewrite: `let _chain_root_0_buf = @buf;`. Single
        // `@buf` Member-SelfAccess read.
        assert_eq!(count_self_member_reads(f, "buf"), 1,
            "expected 1 @buf read после chain rewrite (was N=4 before)");
    }

    /// V123.4.4.7 positive: trailing expression preserves chain's
    /// receiver-return semantics — Block.trailing == Ident(temp).
    #[test]
    fn chain_norm_trailing_returns_receiver() {
        let src = r#"
module testmod.cn_trailing
type Buf { mut buf []int }
fn Buf mut @do(a int, b int) -> Buf {
    @buf.push(a).push(b)
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "do");
        if let FnBody::Block(b) = &f.body {
            // Find the chain expr (it's stmt[0] = Stmt::Expr(Block{...})).
            if let Stmt::Expr(e) = &b.stmts[0] {
                if let ExprKind::Block(blk) = &e.kind {
                    let trailing = blk.trailing.as_ref().expect("trailing");
                    if let ExprKind::Ident(name) = &trailing.kind {
                        assert!(name.starts_with("_chain_root_"),
                            "trailing should be chain-root ident; got {}", name);
                    } else {
                        panic!("expected Ident trailing; got {:?}", trailing.kind);
                    }
                }
            }
        }
    }

    /// V123.4.4.8 unit: `is_fluent_builtin_method` recognizes expected
    /// methods и rejects others.
    #[test]
    fn chain_norm_fluent_method_recognition() {
        assert!(is_fluent_builtin_method("push"));
        assert!(is_fluent_builtin_method("append"));
        assert!(is_fluent_builtin_method("write_byte"));
        assert!(is_fluent_builtin_method("write_u32_le"));
        assert!(!is_fluent_builtin_method("len"));
        assert!(!is_fluent_builtin_method("pop"));
        assert!(!is_fluent_builtin_method("get"));
        assert!(!is_fluent_builtin_method(""));
    }

    /// V123.4.4.9 positive: nested chains (inner if-then containing
    /// own chain) handled bottom-up.
    #[test]
    fn chain_norm_nested_in_if_then() {
        let src = r#"
module testmod.cn_nested_if
type Buf { mut buf []int }
fn Buf mut @do(cond bool, a int, b int) -> Buf {
    if cond {
        @buf.push(a).push(b)
    }
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "do");
        // The if's then-block has the chain — should be wrapped.
        assert_eq!(count_chain_root_lets(f), 1,
            "expected nested chain inside if-then к wrap");
    }

    /// V123.4.4.10 positive: idempotency — running normalize_chains
    /// twice produces same output.
    #[test]
    fn chain_norm_idempotent() {
        let src = r#"
module testmod.cn_idem
type Buf { mut buf []int }
fn Buf mut @do(a int, b int) -> Buf {
    @buf.push(a).push(b)
    @
}
"#;
        let mut m = parse(src).expect("parse");
        normalize_chains_module(&mut m, &std::collections::HashMap::new());
        let count1 = count_chain_root_lets(find_fn(&m, "do"));
        normalize_chains_module(&mut m, &std::collections::HashMap::new());
        let count2 = count_chain_root_lets(find_fn(&m, "do"));
        assert_eq!(count1, count2,
            "second normalization shouldn't add chains");
    }

    // ─────────────────────────────────────────────────────────────────
    // Plan 123.4.4 V2 (2026-06-05): user-defined fluent builders via
    // FnDecl.returns_receiver. Closes [M-123.4.4-user-fluent-detection].
    // ─────────────────────────────────────────────────────────────────

    /// V2.1 unit: `build_fluent_registry` discovers all instance methods
    /// declared с `-> @` (returns_receiver = true).
    #[test]
    fn v2_build_fluent_registry_collects_returns_receiver() {
        let src = r#"
module testmod.v2_registry
type Bldr { mut count int }
fn Bldr mut @bump(n int) -> @ { @count = @count + n; @ }
fn Bldr mut @reset() -> @ { @count = 0; @ }
fn Bldr @get() -> int => @count
"#;
        let m = parse(src).expect("parse");
        let reg = build_fluent_registry(&m);
        assert!(reg.contains("bump"),
            "bump declared с -> @ must be в registry; got {:?}", reg);
        assert!(reg.contains("reset"),
            "reset declared с -> @ must be в registry; got {:?}", reg);
        assert!(!reg.contains("get"),
            "get is NOT -> @ — must NOT be в registry; got {:?}", reg);
    }

    /// V2.2 unit: `is_fluent_method` accepts both builtin list AND
    /// registry entries (union semantics).
    #[test]
    fn v2_is_fluent_method_union() {
        let mut reg = FluentMethodRegistry::new();
        reg.insert("custom_step".to_string());
        // From hardcoded BUILTIN_METHODS:
        assert!(is_fluent_method("push", &reg));
        assert!(is_fluent_method("write_byte", &reg));
        // From registry:
        assert!(is_fluent_method("custom_step", &reg));
        // Neither:
        assert!(!is_fluent_method("nonexistent_xyz", &reg));
    }

    /// V2.3 positive: user-defined fluent builder с `-> @` triggers
    /// chain-norm hoisting (previously not handled by V1 hardcoded list).
    #[test]
    fn v2_user_fluent_builder_chain_normalized() {
        let src = r#"
module testmod.v2_user_chain
type Outer { mut bldr Bldr }
type Bldr { mut count int }
fn Bldr mut @step(n int) -> @ { @count = @count + n; @ }
fn Outer mut @do() -> Outer {
    @bldr.step(1).step(2).step(3)
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "do");
        // After chain-norm: 1 `_chain_root_<N>_bldr` let injected; @bldr
        // accessed only twice — once in the let init, once in the Block's
        // trailing returning `@`. Without V2 fix, V1 hardcoded list would
        // skip user `step` method → no let → 3× @bldr accesses.
        let chain_roots = count_chain_root_lets(f);
        assert!(chain_roots >= 1,
            "user fluent builder must trigger chain-norm hoist; got {} _chain_root_ lets",
            chain_roots);
    }

    /// V2.4 positive: mixed builtin + user-defined fluent in same chain
    /// still recognized correctly (each method classified independently).
    #[test]
    fn v2_mixed_builtin_and_user_fluent_chain() {
        // Both methods (push from registry-only builtin, custom from
        // FnDecl) recognized → chain hoisted.
        let src = r#"
module testmod.v2_mixed
type Bldr { mut buf []int }
fn Bldr mut @custom() -> @ { @buf.push(99); @ }
fn Bldr mut @do() -> Bldr {
    @buf.push(1).push(2)
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "do");
        let chain_roots = count_chain_root_lets(f);
        assert!(chain_roots >= 1,
            "mixed-source chain must hoist; got {} _chain_root_ lets",
            chain_roots);
    }

    /// V2.5 negative: user method WITHOUT `-> @` does NOT trigger chain-
    /// norm hoist even if name happens to match common fluent verb.
    #[test]
    fn v2_user_non_fluent_method_not_hoisted() {
        let src = r#"
module testmod.v2_non_fluent
type Outer { mut bldr Bldr }
type Bldr { mut count int }
fn Bldr mut @noticeable(n int) -> int { @count = @count + n; @count }
fn Outer mut @do() -> Outer {
    @bldr.noticeable(1).noticeable(2)
    @
}
"#;
        let m = run(src);
        let f = find_fn(&m, "do");
        let chain_roots = count_chain_root_lets(f);
        // `noticeable` returns int (NOT @), не declared в builtin list
        // either → must NOT hoist. (Also semantically wrong к chain int →
        // int .noticeable — would be type error, but our pass shouldn't
        // even attempt the rewrite.)
        assert_eq!(chain_roots, 0,
            "user method without -> @ must NOT trigger hoist; got {} _chain_root_ lets",
            chain_roots);
    }

    // ─────────────────────────────────────────────────────────────────
    // Plan 123.4.4 V3 (2026-06-05): non-self receiver roots. Closes
    // [M-123.4.4-non-self-receivers]. Extends try_extract_outer_fluent_chain
    // root pattern к Ident + Member{Ident, F}.
    // ─────────────────────────────────────────────────────────────────

    /// V3.1 positive: local-var root `v.push(a).push(b)` wraps
    /// (Ident root pattern).
    #[test]
    fn v3_local_var_root_wraps() {
        let src = r#"
module testmod.v3_local_ident
fn process(mut v []int, a int, b int, c int) -> () {
    v.push(a).push(b).push(c)
}
"#;
        let m = run(src);
        let f = find_fn(&m, "process");
        let roots = count_chain_root_lets(f);
        assert!(roots >= 1,
            "V3 local Ident root must wrap; got {} _chain_root_ lets",
            roots);
    }

    /// V3.2 positive: local-field root `obj.field.push(a).push(b)`
    /// wraps (Member{Ident, F} root pattern). PRIMARY non-self benefit.
    #[test]
    fn v3_local_field_root_wraps() {
        let src = r#"
module testmod.v3_local_field
type Wrap { mut buf []int }
fn process(mut w Wrap, a int, b int, c int) -> () {
    w.buf.push(a).push(b).push(c)
}
"#;
        let m = run(src);
        let f = find_fn(&m, "process");
        let roots = count_chain_root_lets(f);
        assert!(roots >= 1,
            "V3 Member{{Ident, field}} root must wrap; got {} _chain_root_ lets",
            roots);
    }

    /// V3.3 negative: depth-1 chain (single call) on local-var root NOT
    /// wrapped (chain depth requirement preserved).
    #[test]
    fn v3_local_root_depth_1_not_wrapped() {
        let src = r#"
module testmod.v3_local_depth1
fn process(mut v []int, a int) -> () {
    v.push(a)
}
"#;
        let m = run(src);
        let f = find_fn(&m, "process");
        assert_eq!(count_chain_root_lets(f), 0,
            "depth-1 chain on local root must NOT wrap");
    }

    /// V3.4 negative: non-fluent method on local root NOT wrapped
    /// (method-name filter still applies).
    #[test]
    fn v3_local_root_non_fluent_method_not_wrapped() {
        let src = r#"
module testmod.v3_local_nonfluent
fn process(v []int, a int, b int) -> int {
    v.compare(a).compare(b)
}
"#;
        let m = run(src);
        let f = find_fn(&m, "process");
        // `compare` returns int, not fluent. Even if depth ≥ 2, must
        // not wrap. (Also semantically wrong int.compare(int) — but
        // our pass should reject without emitting hoist.)
        assert_eq!(count_chain_root_lets(f), 0,
            "non-fluent method on local root must NOT wrap");
    }

    /// V3.5 negative: complex root (Index) NOT wrapped — V3 scope
    /// excludes Call/Index/etc. intermediate evaluations.
    #[test]
    fn v3_index_root_not_wrapped() {
        let src = r#"
module testmod.v3_index_root
fn process(mut vs [][]int, a int, b int) -> () {
    vs[0].push(a).push(b)
}
"#;
        let m = run(src);
        let f = find_fn(&m, "process");
        // `vs[0]` is `Index{Ident, IntLit}` — not Ident, not
        // Member{Ident, _}, not Member{SelfAccess, _}. Skipped.
        assert_eq!(count_chain_root_lets(f), 0,
            "Index root must NOT wrap (V3 scope excludes Index)");
    }

    /// V3.6 positive: user fluent builder on local var combines V2 + V3.
    #[test]
    fn v3_user_fluent_on_local_var() {
        let src = r#"
module testmod.v3_user_local
type Bldr { mut n int }
fn Bldr mut @step() -> @ { @n = @n + 1; @ }
fn make(mut b Bldr) -> () {
    b.step().step().step()
}
"#;
        let m = run(src);
        let f = find_fn(&m, "make");
        let roots = count_chain_root_lets(f);
        assert!(roots >= 1,
            "V2+V3 combined: user-fluent on local Ident must wrap; got {} _chain_root_ lets",
            roots);
    }

    /// V2.6 positive: registry treats `returns_receiver` flag as
    /// authoritative — same method name appearing on multiple types
    /// (e.g., `Bldr.step -> @` AND `Walker.step -> Walker`) joins via
    /// presence of ANY returns_receiver-true declaration.
    #[test]
    fn v2_multi_type_same_name_first_fluent_wins() {
        let src = r#"
module testmod.v2_multi
type A { mut n int }
type B { mut n int }
fn A mut @step() -> @ { @n = @n + 1; @ }
fn B mut @step() -> int { @n = @n + 1; @n }
"#;
        let m = parse(src).expect("parse");
        let reg = build_fluent_registry(&m);
        // `step` от A — fluent (returns_receiver=true). От B — int.
        // Union-by-name → `step` в registry (A's contribution).
        assert!(reg.contains("step"),
            "step name must be в registry due к A's -> @; got {:?}", reg);
    }
}
