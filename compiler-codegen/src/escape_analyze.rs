//! Plan 127 Ф.2 — value-record escape analysis + auto-promote.
//!
//! Detects local bindings whose underlying type is a value-record
//! (`type X value { ... }`, `AllocKind::Value`) AND whose address escapes
//! the local scope via `&v` reaching a sink (return, closure capture,
//! heap-field store, global binding, fn-arg pass).
//!
//! V1 OVER-promote: any uncertainty → promote (sound under-approximation
//! of stack-safety; matches Plan 118 V1 OVER-promote stance). Path-
//! sensitive / precise mode = `[M-127-precise-escape]` /
//! `[M-127-path-sensitive-escape]` followup.
//!
//! Output: `EscapeResult` — per-fn set of promoted local names. Consumed
//! by codegen (Plan 127 Ф.3 — `emit_record_lit` switches `Value` →
//! `ValueHeapPromoted` for promoted bindings; `prepare_method_recv` uses
//! pointer-ABI directly for promoted receivers).
//!
//! Spec: D228 amend §«escape & auto-promote» (Plan 127). Cross-ref
//! Plan 118 D216 §4 (escape machinery reuse contract).

use std::collections::{HashMap, HashSet};

use crate::ast::{
    AllocKind, Block, CallArg, ClosureBody, ElseBranch, Expr, ExprKind, FnBody, FnDecl,
    InterpStrPart, Item, MatchArmBody, Module, Pattern, Stmt, TypeDecl,
    TypeDeclKind, TypeRef, UnOp, ArrayElem,
};

/// Per-module result of value-record escape analysis.
///
/// Key: function id (`fn_name` or `recv_type::method_name`). Value: set of
/// local binding names that must be promoted to heap allocation
/// (`AllocKind::ValueHeapPromoted`).
///
/// V1 simplification: fn-name keying. Methods keyed as
/// `<recv_type>::<method_name>` to avoid collisions across types. Cross-
/// peer collision resolution (same fn name in different peers) — handled
/// by caller via fn_id construction; analyzer treats each FnDecl
/// independently.
#[derive(Debug, Clone, Default)]
pub struct EscapeResult {
    /// `fn_id` → set of escaped local names (must be heap-promoted).
    promoted_per_fn: HashMap<String, HashSet<String>>,
    /// Plan 172.14 (sret/_out, дизайн 172.14 §3): `fn_id` → имена локалов,
    /// чьё ЗНАЧЕНИЕ-идентификатор достигает эскейп-синка. НЕЗАВИСИМЫЙ от
    /// value-record анализа walker ПО ИМЕНИ — placement-предикат стек-слота
    /// видов. V1 OVER-эскейп (промах = heap = сегодняшнее поведение).
    /// Синки: return/tail/throw; тело замыкания (любое упоминание);
    /// arg-позиция вызова (НЕ receiver-позиция метод-вызова); голый Ident
    /// как RHS Let/Assign (алиас); элементы RecordLit/TupleLit/ArrayLit;
    /// значение store в Member/Index.
    ident_escapes_per_fn: HashMap<String, HashSet<String>>,
    /// D488: `fn_id` -> names of locals whose VALUE a callee may keep past the
    /// call, or that reach a sink of the V1 set. Same walker as
    /// `ident_escapes_per_fn`, but an argument is a sink only when the callee
    /// the `resolved_callees` channel names for that call site retains that
    /// parameter (`RetentionSummary`). Read through `value_retained`:
    /// without a summary that falls back to the V1 set.
    value_retained_per_fn: HashMap<String, HashSet<String>>,
    /// D488: callee summary behind `value_retained_per_fn`; `None` = V1.
    retention: Option<RetentionSummary>,
    /// D488: `fn_id` -> the names the function declares (parameters, `let`s).
    bindings_per_fn: HashMap<String, HashSet<String>>,
}

/// D488: one declaration's parameters as the summary sees them: the names,
/// the type each one spells, and the names of those the declaration may keep
/// past the call.
pub type KeptParams = (Vec<String>, Vec<Option<String>>, HashSet<String>);

/// The type name a `TypeRef` spells; only named types and `[]T` have one.
fn type_name_of(ty: &TypeRef) -> Option<String> {
    match ty {
        TypeRef::Named { path, .. } => path.last().map(|n| n.to_string()),
        TypeRef::Array(inner, _) => type_name_of(inner).map(|_| "Vec".to_string()),
        _ => None,
    }
}

/// D488: what each callee keeps, keyed by the span of its declaration -- the
/// callee identity the checker's `resolved_callees` channel hands out for a
/// call site. Only a declaration with a readable Nova body is here: a call
/// whose site the channel does not name (an external body, a constructor, a
/// callable VALUE -- a closure, a function parameter, a local shadowing a
/// function by name) finds nothing and keeps everything.
///
/// Least fixed point over the Nova bodies of the module set: a parameter is
/// retained when its value reaches a sink (return/throw, closure or task
/// capture, store into a field or element, collection/record/tuple element,
/// alias) or an argument of a call whose resolved callee retains the
/// parameter it lands in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RetentionSummary {
    readable: HashMap<crate::diag::Span, KeptParams>,
}

impl RetentionSummary {
    /// Does the declaration at `callee` keep the argument `arg` (positional
    /// index `pos` in the argument list)? A declaration the summary does not
    /// hold, or one without that parameter, keeps everything: `true`. A named
    /// argument is matched by its name.
    pub fn arg_retained(&self, callee: &crate::diag::Span, arg: &CallArg, pos: usize) -> bool {
        self.keeps_arg(callee, arg.arg_name(), pos)
    }

    /// The same by parameter name (`named`) or by positional index.
    pub fn keeps_arg(&self, callee: &crate::diag::Span, named: Option<&str>, pos: usize) -> bool {
        let Some((names, _, retained)) = self.readable.get(callee) else { return true };
        match named {
            Some(wanted) => match names.iter().position(|p| p == wanted) {
                None => true,
                Some(_) => retained.contains(wanted),
            },
            None => match names.get(pos) {
                None => true,
                Some(p) => retained.contains(p),
            },
        }
    }

    /// D488: may the declaration at `callee` keep its parameter `param`?
    /// `None` when the declaration has no readable body here or no such
    /// parameter: then it keeps everything.
    pub fn keeps(&self, callee: &crate::diag::Span, param: &str) -> Option<bool> {
        let (names, _, retained) = self.readable.get(callee)?;
        names.iter().any(|p| p == param).then(|| retained.contains(param))
    }
}

/// D488: the least fixed point of «a parameter is retained when its value
/// reaches a sink or an argument of a call whose resolved callee retains the
/// parameter it lands in». Starts from «no callee retains anything» and
/// grows; the result is the least solution, so an unknown sink anywhere would
/// UNDER-approximate -- which is why a call site the `resolved_callees`
/// channel does not name keeps everything, and a run that does not settle
/// keeps everything everywhere (`None`).
fn retention_summary(
    decls: &[&FnDecl],
    resolved_callees: &HashMap<crate::ast::ExprId, crate::diag::Span>,
) -> Option<RetentionSummary> {
    let readable = |fd: &FnDecl| matches!(fd.body, FnBody::Block(_) | FnBody::Expr(_));
    // Per readable declaration: the parameters it keeps.
    let mut kept: HashMap<crate::diag::Span, HashSet<String>> = HashMap::new();
    for _ in 0..64 {
        let summarize = |kept: &HashMap<crate::diag::Span, HashSet<String>>| RetentionSummary {
            readable: decls
                .iter()
                .filter(|fd| readable(fd))
                .map(|fd| {
                    let params = fd.params.iter().map(|p| p.name.clone()).collect();
                    let types = fd.params.iter().map(|p| type_name_of(&p.ty)).collect();
                    (fd.span, (params, types, kept.get(&fd.span).cloned().unwrap_or_default()))
                })
                .collect(),
        };
        let sm = summarize(&kept);
        let mut next: HashMap<crate::diag::Span, HashSet<String>> = HashMap::new();
        for fd in decls.iter().filter(|fd| readable(fd)) {
            let mut out = HashSet::new();
            let sink = |call: &Expr, a: &CallArg, pos: usize| match resolved_callees.get(&call.id) {
                Some(callee) => sm.arg_retained(callee, a, pos),
                None => true,
            };
            match &fd.body {
                FnBody::Block(b) => ie_block(b, /*tail_esc=*/ true, &mut out, &sink),
                FnBody::Expr(e) => ie_expr(e, /*esc=*/ true, &mut out, &sink),
                FnBody::External => {}
            }
            let params: HashSet<String> = out.into_iter()
                .filter(|n| fd.params.iter().any(|p| &p.name == n))
                .collect();
            if !params.is_empty() {
                next.insert(fd.span, params);
            }
        }
        if next == kept {
            return Some(summarize(&kept));
        }
        kept = next;
    }
    None
}

impl EscapeResult {
    /// True if local `local_name` in function `fn_id` was detected as
    /// escaping and must be allocated on the heap.
    pub fn is_promoted(&self, fn_id: &str, local_name: &str) -> bool {
        self.promoted_per_fn
            .get(fn_id)
            .map(|s| s.contains(local_name))
            .unwrap_or(false)
    }

    /// Returns true if any locals в любой fn were promoted (diagnostics +
    /// performance: skip downstream emit checks for fully-stack modules).
    pub fn has_any_promoted(&self) -> bool {
        self.promoted_per_fn.values().any(|s| !s.is_empty())
    }

    /// Number of bindings promoted (across all functions). Useful for
    /// diagnostics + unit-test assertion granularity.
    pub fn total_promoted_count(&self) -> usize {
        self.promoted_per_fn.values().map(|s| s.len()).sum()
    }

    /// Plan 127 Ф.4: iterate over `(fn_id, promoted_locals_set)` entries.
    /// Used by `lint_value_record_unnecessary_promote` to enumerate fns
    /// with promoted locals для emitting per-fn warnings.
    pub fn iter_promoted(&self) -> impl Iterator<Item = (&String, &HashSet<String>)> {
        self.promoted_per_fn.iter()
    }

    /// Plan 172.14 (sret/_out §3): true, если значение-идентификатор локала
    /// `local_name` в `fn_id` достигает эскейп-синка (V1 OVER). Consumer:
    /// placement-предикат стек-слота в emit_let — эскейп → GC-куча.
    pub fn ident_escapes(&self, fn_id: &str, local_name: &str) -> bool {
        self.ident_escapes_per_fn
            .get(fn_id)
            .map(|s| s.contains(local_name))
            .unwrap_or(false)
    }

    /// D488: may the VALUE of local `local_name` in `fn_id` outlive its frame?
    /// Placement predicate of the stack slot a caller lends to a non-escaping
    /// result (a `ro` binding, a direct argument). Reads the retention
    /// analysis; without one (a shape-only caller) it is `ident_escapes`.
    pub fn value_retained(&self, fn_id: &str, local_name: &str) -> bool {
        match self.retention.as_ref() {
            // A binding the walker never saw (not declared in the function's
            // own AST) has no verdict: it is kept, and gets no slot.
            Some(_) => !self.is_declared(fn_id, local_name)
                || self
                    .value_retained_per_fn
                    .get(fn_id)
                    .map_or(false, |s| s.contains(local_name)),
            None => self.ident_escapes(fn_id, local_name),
        }
    }

    /// D488: is `local_name` a binding the function `fn_id` declares -- a
    /// parameter or a `let` of its body?
    fn is_declared(&self, fn_id: &str, local_name: &str) -> bool {
        self.bindings_per_fn
            .get(fn_id)
            .map_or(false, |s| s.contains(local_name))
    }

    /// D488: the retention summary for call-site queries (`arg_retained`);
    /// `None` when the analysis fell back to V1 (every argument is a sink).
    pub fn retention(&self) -> Option<&RetentionSummary> {
        self.retention.as_ref()
    }
}

/// Compute escape analysis for the entire module.
///
/// Algorithm:
/// 1. Collect set of value-record type names (TypeDecl.allocation == Value).
/// 2. For each FnDecl: walk body, track value-record locals (Let bindings
///    where RHS type or annotation resolves to a value-record).
/// 3. Detect escape conditions per §2.1 of Plan 127:
///    - `&v` in Return position (last expr or Stmt::Return).
///    - `&v` in Assign target = Member { obj, .. } (heap-field store).
///    - `&v` captured by closure (closure body references `&v`).
///    - `&v` passed as fn arg (conservative — caller may store).
///    - `&v` assigned to module-level binding (conservative — global).
/// 4. Promote any local whose `&v` was observed in any escape sink.
///
/// Conservative V1: if a value-record local is bound to a Pattern other
/// than `Ident { .. }`, we do NOT track it (destructure binding). If `&v`
/// is in a context we cannot prove safe — promote.
/// Escape analysis WITHOUT the checker channel: shape rules only. Kept for
/// callers that have no `resolved_types` to hand -- the `nova lint` pass and
/// this module's own unit tests. Codegen must use
/// `analyze_module_with_types`: see #450 for what the shape rules miss.
pub fn analyze_module(module: &Module) -> EscapeResult {
    analyze_module_with_types(
        module,
        &std::collections::HashMap::new(),
        &std::collections::HashMap::new(),
    )
}

/// Escape analysis WITH channel 196. A binding's source type comes from the
/// checker (`resolved_types[expr.id]`), not from the syntactic shape of the
/// right-hand side -- #450: five of six RHS forms were invisible to the
/// shape rules and produced dangling stack pointers. `resolved_callees` is
/// the checker's channel of the callee per call site (D488): without an
/// entry every argument is a sink.
pub fn analyze_module_with_types(
    module: &Module,
    resolved_types: &std::collections::HashMap<
        crate::ast::ExprId,
        crate::types::ResolvedType,
    >,
    resolved_callees: &std::collections::HashMap<crate::ast::ExprId, crate::diag::Span>,
) -> EscapeResult {
    let value_records = collect_value_record_types(module);
    let mut result = EscapeResult::default();

    // Walk entry peer_files items (mirror Plan 118 check_unsafe_context_in_module).
    let entry_items: Vec<&Item> = if module.peer_files.is_empty() {
        module.items.iter().collect()
    } else {
        module.peer_files.iter()
            .filter(|pf| pf.is_entry_module)
            .flat_map(|pf| pf.items_here.iter())
            .collect()
    };

    for item in entry_items {
        match item {
            Item::Fn(fd) => analyze_fn(fd, &value_records, resolved_types, &mut result),
            // Plan 172.14 (sret/_out §3): тест-тела — ident-эскейп walker с
            // ключом `test::<имя>` (зеркало emit_test's current_fn_id).
            Item::Test(t) => analyze_test_idents(t, &mut result),
            _ => {}
        }
    }
    // Also walk non-entry peer fns (per-file emission still needs their
    // promotion data).
    for pf in &module.peer_files {
        if pf.is_entry_module { continue; }
        for item in &pf.items_here {
            match item {
                Item::Fn(fd) => analyze_fn(fd, &value_records, resolved_types, &mut result),
                Item::Test(t) => analyze_test_idents(t, &mut result),
                _ => {}
            }
        }
    }
    // D488: per-callee retention over every Nova body of the module set, then
    // the same walker with that summary for every function's own locals.
    let decls: Vec<&FnDecl> = all_fndecls(module);
    let summary = retention_summary(&decls, resolved_callees);
    if let Some(sm) = &summary {
        for fd in &decls {
            if !matches!(fd.body, FnBody::Block(_) | FnBody::Expr(_)) {
                continue;
            }
            let mut retained = HashSet::new();
            let sink = |call: &Expr, a: &CallArg, pos: usize| match resolved_callees.get(&call.id) {
                Some(callee) => sm.arg_retained(callee, a, pos),
                None => true,
            };
            match &fd.body {
                FnBody::Block(b) => ie_block(b, /*tail_esc=*/ true, &mut retained, &sink),
                FnBody::Expr(e) => ie_expr(e, /*esc=*/ true, &mut retained, &sink),
                FnBody::External => {}
            }
            if !retained.is_empty() {
                result.value_retained_per_fn.insert(fn_id(fd), retained);
            }
            let mut declared: HashSet<String> = fd.params.iter().map(|p| p.name.clone()).collect();
            match &fd.body {
                FnBody::Block(b) => declared_bindings_block(b, &mut declared),
                FnBody::Expr(e) => declared_bindings_expr(e, &mut declared),
                FnBody::External => {}
            }
            result.bindings_per_fn.insert(fn_id(fd), declared);
        }
    }
    result.retention = summary;
    result
}

/// D488: every name a block binds with `let` (an `Ident` pattern), through
/// the blocks nested in its statements and expressions.
fn declared_bindings_block(b: &Block, out: &mut HashSet<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Let(d) => {
                if let Pattern::Ident { name, .. } = &d.pattern {
                    out.insert(name.clone());
                }
                declared_bindings_expr(&d.value, out);
            }
            Stmt::Expr(e) => declared_bindings_expr(e, out),
            Stmt::Assign { target, value, .. } => {
                declared_bindings_expr(target, out);
                declared_bindings_expr(value, out);
            }
            Stmt::Return { value: Some(e), .. } | Stmt::Break { value: Some(e), .. } | Stmt::Throw { value: e, .. } => {
                declared_bindings_expr(e, out);
            }
            Stmt::Defer { body, .. } => declared_bindings_expr(body, out),
            Stmt::ConsumeScope { init, body, .. } => {
                declared_bindings_expr(init, out);
                declared_bindings_block(body, out);
            }
            _ => {}
        }
    }
    if let Some(t) = &b.trailing {
        declared_bindings_expr(t, out);
    }
}

/// D488: the `let`s inside an expression's nested blocks. A form not listed
/// here contributes nothing -- which only withholds a slot, never lends one.
fn declared_bindings_expr(e: &Expr, out: &mut HashSet<String>) {
    fn either(eb: &ElseBranch, out: &mut HashSet<String>) {
        match eb {
            ElseBranch::Block(b) => declared_bindings_block(b, out),
            ElseBranch::If(e2) => declared_bindings_expr(e2, out),
        }
    }
    match &e.kind {
        ExprKind::Block(b) => declared_bindings_block(b, out),
        ExprKind::If { cond, then, else_ } | ExprKind::IfLet { scrutinee: cond, then, else_, .. } => {
            declared_bindings_expr(cond, out);
            declared_bindings_block(then, out);
            if let Some(eb) = else_ {
                either(eb, out);
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            declared_bindings_expr(scrutinee, out);
            for arm in arms {
                match &arm.body {
                    MatchArmBody::Expr(e2) => declared_bindings_expr(e2, out),
                    MatchArmBody::Block(b) => declared_bindings_block(b, out),
                }
            }
        }
        ExprKind::While { cond, body, .. } | ExprKind::WhileLet { scrutinee: cond, body, .. } => {
            declared_bindings_expr(cond, out);
            declared_bindings_block(body, out);
        }
        ExprKind::Loop { body, .. } => declared_bindings_block(body, out),
        ExprKind::For { iter, body, .. } | ExprKind::ParallelFor { iter, body, .. } => {
            declared_bindings_expr(iter, out);
            declared_bindings_block(body, out);
        }
        ExprKind::Call { func, args, .. } => {
            declared_bindings_expr(func, out);
            for a in args {
                declared_bindings_expr(a.expr(), out);
            }
        }
        ExprKind::Member { obj, .. } | ExprKind::Unary { operand: obj, .. } => {
            declared_bindings_expr(obj, out)
        }
        ExprKind::Index { obj, index } => {
            declared_bindings_expr(obj, out);
            declared_bindings_expr(index, out);
        }
        ExprKind::Binary { left, right, .. } => {
            declared_bindings_expr(left, out);
            declared_bindings_expr(right, out);
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) => declared_bindings_expr(inner, out),
        ExprKind::Coalesce(a, b) => {
            declared_bindings_expr(a, out);
            declared_bindings_expr(b, out);
        }
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => declared_bindings_expr(inner, out),
        _ => {}
    }
}

/// D488: every `FnDecl` of the module set in the walk order of
/// `analyze_module_with_types` (entry items, then the other peers).
fn all_fndecls(module: &Module) -> Vec<&FnDecl> {
    let mut out: Vec<&FnDecl> = Vec::new();
    fn take<'m>(items: &'m [Item], out: &mut Vec<&'m FnDecl>) {
        for item in items {
            if let Item::Fn(fd) = item {
                out.push(fd);
            }
        }
    }
    if module.peer_files.is_empty() {
        take(&module.items, &mut out);
    } else {
        for pf in &module.peer_files {
            if pf.is_entry_module {
                take(&pf.items_here, &mut out);
            }
        }
    }
    for pf in &module.peer_files {
        if !pf.is_entry_module {
            take(&pf.items_here, &mut out);
        }
    }
    out
}

/// Plan 172.14 (sret/_out §3): ident-эскейп для test-блока — ключ
/// `test::<имя>` (конвенция emit_test). Value-record promote-анализ на
/// тест-тела НЕ распространяется (поведение Plan 127 не меняется).
fn analyze_test_idents(t: &crate::ast::TestDecl, result: &mut EscapeResult) {
    let mut escaped = HashSet::new();
    ie_block(&t.body, /*tail_esc=*/ false, &mut escaped, &|_, _, _| true);
    if !escaped.is_empty() {
        result.ident_escapes_per_fn.insert(format!("test::{}", t.name), escaped);
    }
}

/// D326 R8 tracks the lifetime of an in-out PLACE separately from retention
/// of its value. Copying a value in a callee does not retain the caller's slot.
#[derive(Default)]
pub(crate) struct InoutPlaces {
    pub(crate) boxed: HashSet<crate::diag::Span>,
    pub(crate) errors: Vec<crate::diag::Diagnostic>,
}

#[derive(Default)]
struct InoutBody {
    locals: HashSet<crate::diag::Span>,
    params: HashSet<crate::diag::Span>,
    captures: HashSet<crate::diag::Span>,
    receiver_captures: Vec<crate::diag::Span>,
    calls: Vec<InoutCall>,
}

struct InoutCall {
    callee: Option<(crate::diag::Span, crate::diag::Span)>,
    span: crate::diag::Span,
    root: Option<crate::diag::Span>,
    stable: bool,
}

fn inout_place<'a>(expr: &'a Expr, inline: &impl Fn(&Expr) -> bool) -> (Option<&'a Expr>, bool) {
    match &expr.kind {
        ExprKind::Ident(_) => (Some(expr), true),
        ExprKind::Member { obj, .. } => {
            let (root, stable) = inout_place(obj, inline);
            // The address of an inline field or a field of a named object is
            // an interior pointer. A chain through further projections needs
            // a separate proof that its intermediate storage is stable.
            (root, stable && (matches!(obj.kind, ExprKind::Ident(_)) || inline(obj)))
        }
        ExprKind::RefArg(inner) => inout_place(inner, inline),
        _ => (None, false),
    }
}

pub(crate) fn capture_names(expr: &Expr, names: &mut HashSet<String>) {
    use crate::free_idents::{collect_truly_free_idents, collect_truly_free_idents_block};
    match &expr.kind {
        ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_) | ExprKind::Lambda { .. }
        | ExprKind::HandlerLit { .. } | ExprKind::ProtocolLit { .. } | ExprKind::Detach(_) => {
            collect_truly_free_idents(expr, &mut HashSet::new(), names);
        }
        ExprKind::Call { trailing: Some(trailing), .. } => {
            use crate::ast::Trailing;
            match trailing {
                Trailing::Block(block) => collect_truly_free_idents_block(block, &mut HashSet::new(), names),
                Trailing::LegacyBlockWithParams(block) => {
                    let mut bound = block.params.iter().map(|p| p.name.clone()).collect();
                    collect_truly_free_idents_block(&block.body, &mut bound, names);
                }
                Trailing::Fn(sig) => {
                    let mut bound = sig.params.iter().map(|p| p.name.clone()).collect();
                    match &sig.body {
                        FnBody::Expr(e) => collect_truly_free_idents(e, &mut bound, names),
                        FnBody::Block(b) => collect_truly_free_idents_block(b, &mut bound, names),
                        FnBody::External => {}
                    }
                }
            }
        }
        _ => {}
    }
}

// A direct callback invocation finishes in this frame. Returning, forwarding
// or capturing the callback invalidates that proof, even if it is also called.
fn callback_called_here(fd: &FnDecl, name: &str) -> bool {
    if collect_escaped_idents(fd).contains(name) {
        return false;
    }
    let mut reads = 0;
    let mut calls = 0;
    let mut captured = false;
    crate::lints::conv_walk_fn(fd, &mut |_, _| {}, &mut |e, _| {
        let mut names = HashSet::new();
        capture_names(e, &mut names);
        captured |= names.contains(name);
        match &e.kind {
            ExprKind::Ident(n) if n == name => reads += 1,
            ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Ident(n) if n == name) => calls += 1,
            ExprKind::RecordLit { fields, .. } => {
                captured |= fields.iter().any(|f| f.value.is_none() && f.name == name);
            }
            _ => {}
        }
    });
    !captured && calls > 0 && reads == calls
}

pub(crate) fn analyze_inout_places(
    module: &Module,
    resolved_types: &HashMap<crate::ast::ExprId, crate::types::ResolvedType>,
    resolved_callees: &HashMap<crate::ast::ExprId, crate::diag::Span>,
) -> InoutPlaces {
    use crate::argbind::ArgBinding;
    use crate::types::ResolvedType;

    let decls: HashMap<_, _> = all_fndecls(module).into_iter().map(|f| (f.span, f)).collect();
    let mut heap_types = HashSet::new();
    let mut value_types = HashSet::new();
    for item in module.items.iter().chain(module.peer_files.iter().flat_map(|f| f.items_here.iter())) {
        if let Item::Type(ty) = item {
            match &ty.kind {
                TypeDeclKind::Record(_) if ty.allocation == AllocKind::Value => {
                    value_types.insert(ty.name.as_str());
                }
                TypeDeclKind::Record(_) | TypeDeclKind::Protocol { .. } | TypeDeclKind::Opaque => {
                    heap_types.insert(ty.name.as_str());
                }
                _ => {}
            }
        }
    }
    let is_value = |ty: &ResolvedType| match ty {
        // An alias, a name shared by multiple declarations, and an unknown
        // specialization cannot establish the heap-handle calling convention.
        ResolvedType::Named { name, .. } => !heap_types.contains(name.as_str())
            || value_types.contains(name.as_str())
            || crate::codegen::emit_c::RUNTIME_VALUE_RECORD_CTOR_TYPES.contains(&name.as_str()),
        ResolvedType::Scalar { .. } | ResolvedType::Float { .. } | ResolvedType::Str
        | ResolvedType::Bool | ResolvedType::Tuple(_) | ResolvedType::FixedArray(..)
        | ResolvedType::TypeParam(_) => true,
        _ => false,
    };

    let inline_projection = |expr: &Expr| match resolved_types.get(&expr.id) {
        Some(ResolvedType::Named { name, .. }) =>
            value_types.contains(name.as_str()) && !heap_types.contains(name.as_str()),
        Some(ResolvedType::Tuple(_)) => true,
        _ => false,
    };

    let scan = |walk: &mut dyn FnMut(
        &mut dyn FnMut(&Stmt, bool), &mut dyn FnMut(&Expr, bool),
    ), params: &[crate::ast::Param], sites: HashMap<_, _>| {
        let bound_at = |site, name: &str| sites.get(&(site, name.to_owned())).copied();
        let mut body = InoutBody::default();
        for p in params {
            if p.is_mut && !p.consume {
                body.params.insert(p.span);
            }
        }
        let mut closure_params = HashSet::new();
        let mut capture_sites: HashMap<_, HashSet<_>> = HashMap::new();
        let mut inline_sites = HashSet::new();
        let mut local_closures = HashMap::new();
        let mut uses: HashMap<crate::diag::Span, Vec<crate::diag::Span>> = HashMap::new();
        let mut direct_calls = HashMap::new();
        walk(
            &mut |stmt, _| {
                if let Stmt::Let(d) = stmt {
                    if let Pattern::Ident { is_mut, .. } = &d.pattern {
                        if (d.mutable || *is_mut) && !d.consume && !d.is_ghost {
                            body.locals.insert(d.span);
                        } else if matches!(d.value.kind,
                            ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_))
                        {
                            local_closures.insert(d.span, d.value.span);
                        }
                    }
                }
            },
            &mut |expr, _| {
                let mut names = HashSet::new();
                capture_names(expr, &mut names);
                if !names.is_empty() {
                    capture_sites.entry(expr.span).or_default().extend(names);
                }
                match &expr.kind {
                    ExprKind::Ident(name) => {
                        if let Some(binding) = bound_at(expr.span, name) {
                            uses.entry(binding).or_default().push(expr.span);
                        }
                    }
                    ExprKind::RecordLit { fields, .. } => {
                        for field in fields.iter().filter(|f| f.value.is_none()) {
                            if let Some(binding) = bound_at(field.span, &field.name) {
                                uses.entry(binding).or_default().push(field.span);
                            }
                        }
                    }
                    ExprKind::With { bindings, .. } => {
                        for binding in bindings {
                            inline_sites.insert(binding.handler.span);
                        }
                    }
                    _ => {}
                }
                if let ExprKind::ClosureFull(sig) = &expr.kind {
                    closure_params.extend(sig.params.iter().filter(|p| p.is_mut && !p.consume)
                        .map(|p| p.span));
                }
                let ExprKind::Call { func, args, .. } = &expr.kind else { return };
                let target = func.unwrap_turbofish();
                inline_sites.insert(target.span);
                if let ExprKind::Ident(name) = &target.kind {
                    if let Some(binding) = bound_at(target.span, name) {
                        *direct_calls.entry(binding).or_insert(0) += 1;
                    }
                }
                let mut record = |arg: &Expr, callee: Option<(crate::diag::Span, crate::diag::Span)>| {
                    let (root, stable) = inout_place(arg, &inline_projection);
                    let root = root.and_then(|root| match &root.kind {
                        ExprKind::Ident(name) => bound_at(root.span, name),
                        _ => None,
                    });
                    body.calls.push(InoutCall { callee, span: arg.span, root, stable });
                };
                if let Some(callee) = resolved_callees.get(&expr.id).and_then(|span| decls.get(span)) {
                    if args.iter().any(|arg| matches!(arg.expr().kind,
                        ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_))) {
                        if let Ok(bindings) = crate::argbind::bind_call_args(&callee.params, args) {
                            for (param, binding) in callee.params.iter().zip(bindings) {
                                let (ArgBinding::Positional(i) | ArgBinding::Named(i)) = binding else { continue };
                                let arg = args[i].expr();
                                if matches!(arg.kind, ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. }
                                    | ExprKind::ClosureFull(_)) && callback_called_here(callee, &param.name) {
                                    inline_sites.insert(arg.span);
                                }
                            }
                        }
                    }
                    if !callee.params.iter().any(|p| p.is_mut && !p.consume) {
                        return;
                    }
                    if matches!(callee.body, FnBody::External) {
                        return;
                    }
                    if let Ok(bindings) = crate::argbind::bind_call_args(&callee.params, args) {
                        for (param, binding) in callee.params.iter().zip(bindings) {
                            if !param.is_mut || param.consume { continue; }
                            let (ArgBinding::Positional(i) | ArgBinding::Named(i)) = binding else { continue };
                            let arg = args[i].expr();
                            let value = resolved_types.get(&arg.id).is_none_or(is_value);
                            if value { record(arg, Some((callee.span, param.span))); }
                        }
                    }
                } else if let Some(ResolvedType::Func { param_mut, params, .. }) = resolved_types.get(&func.id) {
                    for (i, arg) in args.iter().enumerate() {
                        if param_mut.get(i) == Some(&true) && params.get(i).is_some_and(is_value) {
                            record(arg.expr(), None);
                        }
                    }
                }
            },
        );
        for (name, span) in local_closures {
            let reads = uses.get(&name).map(Vec::as_slice).unwrap_or_default();
            let called_here = reads.len() == direct_calls.get(&name).copied().unwrap_or(0)
                && reads.iter().all(|read| !capture_sites.keys().any(|nested| {
                    nested.file_id == read.file_id && nested.start <= read.start && nested.end >= read.end
                }));
            if called_here {
                inline_sites.insert(span);
            }
        }
        for (site, names) in capture_sites {
            if !inline_sites.contains(&site) {
                if names.contains("@") {
                    body.receiver_captures.push(site);
                }
                body.captures.extend(names.iter().filter_map(|name| bound_at(site, name)));
            }
        }
        body.params.extend(closure_params);
        body
    };

    let mut bodies: Vec<_> = decls.values().map(|fd| {
        let sites = crate::alpha_rename::binding_sites(Item::Fn((*fd).clone()));
        (fd.span, scan(&mut |s, e| crate::lints::conv_walk_fn(fd, s, e), &fd.params, sites))
    }).collect();
    let items = module.peer_files.iter().flat_map(|pf| pf.items_here.iter());
    let mut tests = HashSet::new();
    for item in module.items.iter().chain(items) {
        if let Item::Test(t) = item {
            if !tests.insert(t.span) { continue; }
            let sites = crate::alpha_rename::binding_sites(item.clone());
            bodies.push((t.span, scan(&mut |s, e| crate::lints::conv_walk_block(&t.body, false, s, e), &[], sites)));
        }
    }
    let mut retained: HashSet<_> = bodies.iter().flat_map(|(id, body)| {
        body.captures.intersection(&body.params).map(move |name| (*id, *name))
    }).collect();
    let needs_place = |call: &InoutCall, retained: &HashSet<_>| {
        call.callee.as_ref().is_none_or(|callee| retained.contains(callee))
    };
    loop {
        let mut forwarded = Vec::new();
        for (id, body) in &bodies {
            for call in &body.calls {
                if needs_place(call, &retained) {
                    if let Some(root) = call.root.as_ref().filter(|root| body.params.contains(*root)) {
                        forwarded.push((*id, *root));
                    }
                }
            }
        }
        let count = retained.len();
        retained.extend(forwarded);
        if count == retained.len() { break; }
    }

    let mut result = InoutPlaces::default();
    let mut reported = HashSet::new();
    for (id, body) in bodies {
        if decls.get(&id).and_then(|fd| fd.receiver.as_ref()).is_some_and(|r| {
            r.kind != crate::ast::ReceiverKind::Static && !r.consume && value_types.contains(r.type_name.as_str())
        }) {
            for span in body.receiver_captures {
                if reported.insert(span) {
                    result.errors.push(crate::diag::Diagnostic::new(
                        "[E_REF_ESCAPE_CAPTURE] a reference to a value receiver cannot escape in a capture",
                        span,
                    ));
                }
            }
        }
        for call in body.calls {
            if !needs_place(&call, &retained) { continue; }
            if call.stable {
                if let Some(local) = call.root.as_ref().and_then(|binding| body.locals.get(binding)) {
                    result.boxed.insert(*local);
                    continue;
                }
                if call.root.as_ref().is_some_and(|n| body.params.contains(n)) { continue; }
            }
            if reported.insert(call.span) {
                result.errors.push(crate::diag::Diagnostic::new(
                    "[E_MUT_CAPTURE_UNSTABLE] cannot prove a stable in-out place for a retained capture",
                    call.span,
                ));
            }
        }
    }
    result.errors.sort_by_key(|diag| (diag.span.file_id, diag.span.start));
    result
}

/// Collect names of all value-record type declarations in the module.
fn collect_value_record_types(module: &Module) -> HashSet<String> {
    let mut out = HashSet::new();
    let collect = |items: &[Item], out: &mut HashSet<String>| {
        for item in items {
            if let Item::Type(t) = item {
                if is_value_record_decl(t) {
                    out.insert(t.name.clone());
                }
            }
        }
    };
    collect(&module.items, &mut out);
    for pf in &module.peer_files {
        collect(&pf.items_here, &mut out);
    }
    out
}

fn is_value_record_decl(t: &TypeDecl) -> bool {
    matches!(t.kind, TypeDeclKind::Record(_)) && t.allocation == AllocKind::Value
}

/// Construct fn-id key: free fn → name; method → `<recv>::<name>`.
fn fn_id(fd: &FnDecl) -> String {
    if let Some(recv) = &fd.receiver {
        format!("{}::{}", recv.type_name, fd.name)
    } else {
        fd.name.clone()
    }
}

/// Walk one FnDecl body and accumulate escape detections in `result`.
fn analyze_fn(
    fd: &FnDecl,
    value_records: &HashSet<String>,
    resolved_types: &std::collections::HashMap<
        crate::ast::ExprId,
        crate::types::ResolvedType,
    >,
    result: &mut EscapeResult,
) {
    let key = fn_id(fd);
    let escaped = collect_escaped_idents(fd);
    let mut ctx = EscapeCtx {
        escaped: &escaped,
        value_records,
        resolved_types,
        scopes: vec![Scope::default()],
        promoted: HashSet::new(),
    };
    match &fd.body {
        FnBody::Block(b) => ctx.walk_block(b, /*is_fn_body=*/ true),
        FnBody::Expr(e) => {
            // Fn-body expr = tail return position. Treat the expression as a
            // returned value for escape detection (e.g. `fn f() -> *Vec3 => &v`).
            ctx.walk_expr_in_return(e);
        }
        FnBody::External => {}
    }
    if !ctx.promoted.is_empty() {
        result.promoted_per_fn.insert(key.clone(), ctx.promoted);
    }
    // Plan 172.14 (sret/_out §3): независимый ident-эскейп walker (по имени,
    // любые типы) для placement-предиката стек-слота видов.
    if !escaped.is_empty() {
        result.ident_escapes_per_fn.insert(key, escaped);
    }
}

// =============================================================================
// Plan 172.14 (sret/_out §3) — ident-escape walker
// =============================================================================

/// Collect names of locals whose VALUE (the identifier itself) reaches an
/// escape sink anywhere in `fd`'s body. Name-keyed, type-agnostic, V1 OVER-
/// эскейп: неточность всегда в сторону «эскейпит» (промах = heap =
/// сегодняшнее поведение, семантика сохранена).
///
/// esc-режим walk'а: `true` — значение выражения уходит из кадра (Ident →
/// mark); `false` — значение только читается на месте. Receiver-позиция
/// метод-вызова (`x.method(...)` — obj) walk'ается с `false` (допущение V1:
/// метод не сохраняет receiver сверх его собственных полей — верно для
/// Vec/std-видов; документировано в дизайне 172.14 §3). Тела замыканий —
/// все Ident внутри → mark (замыкание может жить дольше кадра).
/// D488 (plan 172.14 §3): decides whether an argument of a call reaches the
/// callee. `(the call, arg, positional index)`; `true` = the callee may keep
/// the value past the call. The V1 walker passes `|_, _, _| true` (any
/// argument is a sink); the retention analysis looks the call site up in the
/// `resolved_callees` channel and reads the summary of the callee it names --
/// a site the channel does not name keeps everything.
pub type ArgSink<'a> = &'a dyn Fn(&Expr, &CallArg, usize) -> bool;

fn collect_escaped_idents(fd: &FnDecl) -> HashSet<String> {
    let mut out = HashSet::new();
    match &fd.body {
        FnBody::Block(b) => ie_block(b, /*tail_esc=*/ true, &mut out, &|_, _, _| true),
        FnBody::Expr(e) => ie_expr(e, /*esc=*/ true, &mut out, &|_, _, _| true),
        FnBody::External => {}
    }
    out
}

fn ie_block(b: &Block, tail_esc: bool, out: &mut HashSet<String>, sink: ArgSink) {
    for stmt in &b.stmts {
        ie_stmt(stmt, out, sink);
    }
    if let Some(t) = &b.trailing {
        ie_expr(t, tail_esc, out, sink);
    }
}

fn ie_stmt(stmt: &Stmt, out: &mut HashSet<String>, sink: ArgSink) {
    match stmt {
        Stmt::Let(decl) => {
            // Алиас `ro y = x` — V1: mark x (транзитивность не отслеживается).
            if let ExprKind::Ident(n) = &decl.value.kind {
                out.insert(n.clone());
            }
            ie_expr(&decl.value, false, out, sink);
        }
        Stmt::Return { value: Some(e), .. } | Stmt::Break { value: Some(e), .. } => ie_expr(e, true, out, sink),
        Stmt::Return { value: None, .. } => {}
        Stmt::Throw { value, .. } => ie_expr(value, true, out, sink),
        Stmt::Assign { target, value, .. } => {
            // Store в Member/Index (heap) — значение эскейпит; в голый локал —
            // алиас (V1: mark голый Ident RHS).
            let heap_store = matches!(target.kind, ExprKind::Member { .. } | ExprKind::Index { .. });
            ie_expr(target, false, out, sink);
            if let ExprKind::Ident(n) = &value.kind {
                out.insert(n.clone());
            }
            ie_expr(value, heap_store, out, sink);
        }
        Stmt::Expr(e) => ie_expr(e, false, out, sink),
        Stmt::Const(_) | Stmt::Break { .. } | Stmt::ConsumeReceiver(_) | Stmt::Continue(_) => {}
        Stmt::Defer { body, .. } => ie_expr(body, false, out, sink),
        Stmt::ConsumeScope { init, body, .. } => {
            ie_expr(init, false, out, sink);
            ie_block(body, false, out, sink);
        }
        Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => ie_expr(expr, false, out, sink),
        Stmt::Apply { .. } | Stmt::Calc { .. } | Stmt::Reveal { .. } => {}
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs { ie_expr(e, false, out, sink); }
            for e in rhs {
                if let ExprKind::Ident(n) = &e.kind {
                    out.insert(n.clone());
                }
                ie_expr(e, true, out, sink);
            }
        }
    }
}

/// Mark ALL identifiers mentioned anywhere inside `e` (closure bodies —
/// замыкание может пережить кадр, любой захват = эскейп). Явный обход тех же
/// форм, что `ie_expr`, но с пометкой каждого Ident (включая receiver-позиции).
fn ie_mark_all(e: &Expr, out: &mut HashSet<String>) {
    if let ExprKind::Ident(n) = &e.kind {
        out.insert(n.clone());
    }
    match &e.kind {
        ExprKind::Call { func, args, .. } => {
            ie_mark_all(func, out);
            for a in args { ie_mark_all(a.expr(), out); }
        }
        ExprKind::Member { obj, .. } => ie_mark_all(obj, out),
        ExprKind::Index { obj, index } => {
            ie_mark_all(obj, out);
            ie_mark_all(index, out);
        }
        ExprKind::Unary { operand, .. } => ie_mark_all(operand, out),
        ExprKind::Binary { left, right, .. } => {
            ie_mark_all(left, out);
            ie_mark_all(right, out);
        }
        ExprKind::Block(b) => ie_mark_all_block(b, out),
        ExprKind::If { cond, then, else_ } => {
            ie_mark_all(cond, out);
            ie_mark_all_block(then, out);
            if let Some(eb) = else_ {
                match eb {
                    ElseBranch::Block(b) => ie_mark_all_block(b, out),
                    ElseBranch::If(e2) => ie_mark_all(e2, out),
                }
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            ie_mark_all(scrutinee, out);
            if let Some(g) = guard { ie_mark_all(g, out); }
            ie_mark_all_block(then, out);
            if let Some(eb) = else_ {
                match eb {
                    ElseBranch::Block(b) => ie_mark_all_block(b, out),
                    ElseBranch::If(e2) => ie_mark_all(e2, out),
                }
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            ie_mark_all(scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard { ie_mark_all(g, out); }
                match &arm.body {
                    MatchArmBody::Expr(e2) => ie_mark_all(e2, out),
                    MatchArmBody::Block(b) => ie_mark_all_block(b, out),
                }
            }
        }
        ExprKind::While { cond, body, .. } => {
            ie_mark_all(cond, out);
            ie_mark_all_block(body, out);
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            ie_mark_all(scrutinee, out);
            if let Some(g) = guard { ie_mark_all(g, out); }
            ie_mark_all_block(body, out);
        }
        ExprKind::Loop { body, .. } => ie_mark_all_block(body, out),
        ExprKind::For { iter, body, .. } | ExprKind::ParallelFor { iter, body, .. } => {
            ie_mark_all(iter, out);
            ie_mark_all_block(body, out);
        }
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(e2) => ie_mark_all(e2, out),
            ClosureBody::Block(b) => ie_mark_all_block(b, out),
        },
        ExprKind::ClosureFull(sig) => match &sig.body {
            FnBody::Block(b) => ie_mark_all_block(b, out),
            FnBody::Expr(e2) => ie_mark_all(e2, out),
            FnBody::External => {}
        },
        ExprKind::Lambda { body, .. } => ie_mark_all(body, out),
        ExprKind::Spawn(inner) => ie_mark_all(inner, out),
        ExprKind::Supervised { body, cancel, .. } => {
            if let Some(c) = cancel { ie_mark_all(c, out); }
            ie_mark_all_block(body, out);
        }
        ExprKind::Detach(b) | ExprKind::Blocking(b) => ie_mark_all_block(b, out),
        ExprKind::TupleLit(elems) => {
            for e2 in elems { ie_mark_all(e2, out); }
        }
        ExprKind::ArrayLit(elems) => {
            for elem in elems {
                match elem {
                    ArrayElem::Item(e2) | ArrayElem::Spread(e2) => ie_mark_all(e2, out),
                }
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for f in fields {
                match &f.value {
                    Some(v) => ie_mark_all(v, out),
                    // #668: D52 shorthand `{ name }` IS `{ name: name }` -- the
                    // local named `name` escapes into the record field.
                    None if !f.is_spread => { out.insert(f.name.clone()); }
                    None => {}
                }
            }
        }
        ExprKind::InterpolatedStr { parts } => {
            for p in parts {
                if let InterpStrPart::Expr { expr, .. } = p { ie_mark_all(expr, out); }
            }
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) => ie_mark_all(inner, out),
        ExprKind::Coalesce(a, b) => {
            ie_mark_all(a, out);
            ie_mark_all(b, out);
        }
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => ie_mark_all(inner, out),
        ExprKind::TurboFish { base, .. } => ie_mark_all(base, out),
        ExprKind::With { bindings, body } => {
            for b in bindings { ie_mark_all(&b.handler, out); }
            ie_mark_all_block(body, out);
        }
        _ => {}
    }
}

fn ie_mark_all_block(b: &Block, out: &mut HashSet<String>) {
    for stmt in &b.stmts {
        match stmt {
            Stmt::Let(decl) => ie_mark_all(&decl.value, out),
            Stmt::Return { value: Some(e), .. } | Stmt::Break { value: Some(e), .. } => ie_mark_all(e, out),
            Stmt::Return { value: None, .. } => {}
            Stmt::Throw { value, .. } => ie_mark_all(value, out),
            Stmt::Assign { target, value, .. } => {
                ie_mark_all(target, out);
                ie_mark_all(value, out);
            }
            Stmt::Expr(e) => ie_mark_all(e, out),
            Stmt::Defer { body, .. } => ie_mark_all(body, out),
            Stmt::ConsumeScope { init, body, .. } => {
                ie_mark_all(init, out);
                ie_mark_all_block(body, out);
            }
            Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => ie_mark_all(expr, out),
            Stmt::TupleAssign { lhs, rhs, .. } => {
                for e in lhs { ie_mark_all(e, out); }
                for e in rhs { ie_mark_all(e, out); }
            }
            _ => {}
        }
    }
    if let Some(t) = &b.trailing {
        ie_mark_all(t, out);
    }
}

fn ie_expr(e: &Expr, esc: bool, out: &mut HashSet<String>, sink: ArgSink) {
    match &e.kind {
        ExprKind::Ident(n) => {
            if esc {
                out.insert(n.clone());
            }
        }
        ExprKind::Call { func, args, .. } => {
            // Receiver-позиция метод-вызова — НЕ эскейп (V1-допущение,
            // дизайн 172.14 §3); аргументы — эскейп.
            match &func.kind {
                ExprKind::Member { obj, .. } => ie_expr(obj, false, out, sink),
                ExprKind::TurboFish { base, .. } => {
                    if let ExprKind::Member { obj, .. } = &base.kind {
                        ie_expr(obj, false, out, sink);
                    }
                }
                _ => ie_expr(func, false, out, sink),
            }
            for (pos, a) in args.iter().enumerate() {
                // D488: an argument reaches the callee -- a sink only when the
                // callee keeps that parameter (`sink` decides; V1 says always).
                ie_expr(a.expr(), sink(e, a, pos), out, sink);
            }
        }
        ExprKind::Member { obj, .. } => ie_expr(obj, false, out, sink),
        ExprKind::Index { obj, index } => {
            ie_expr(obj, false, out, sink);
            ie_expr(index, false, out, sink);
        }
        ExprKind::Unary { op: UnOp::AddrOf, operand }
        | ExprKind::Unary { op: UnOp::RawAddrOf, operand } => {
            // Взятие адреса — консервативно эскейп значения-идентификатора.
            if let ExprKind::Ident(n) = &operand.kind {
                out.insert(n.clone());
            }
            ie_expr(operand, false, out, sink);
        }
        ExprKind::Unary { operand, .. } => ie_expr(operand, esc, out, sink),
        ExprKind::Binary { left, right, .. } => {
            ie_expr(left, false, out, sink);
            ie_expr(right, false, out, sink);
        }
        ExprKind::Block(b) => ie_block(b, esc, out, sink),
        ExprKind::If { cond, then, else_ } => {
            ie_expr(cond, false, out, sink);
            ie_block(then, esc, out, sink);
            if let Some(eb) = else_ {
                match eb {
                    ElseBranch::Block(b) => ie_block(b, esc, out, sink),
                    ElseBranch::If(e2) => ie_expr(e2, esc, out, sink),
                }
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            ie_expr(scrutinee, false, out, sink);
            // Plan 106: `if Pat = e && guard` -- the guard is evaluated with
            // the pattern bindings in scope and may take an address like any
            // other condition (same position as a match arm's guard below).
            if let Some(g) = guard { ie_expr(g, false, out, sink); }
            ie_block(then, esc, out, sink);
            if let Some(eb) = else_ {
                match eb {
                    ElseBranch::Block(b) => ie_block(b, esc, out, sink),
                    ElseBranch::If(e2) => ie_expr(e2, esc, out, sink),
                }
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            ie_expr(scrutinee, false, out, sink);
            for arm in arms {
                if let Some(g) = &arm.guard { ie_expr(g, false, out, sink); }
                match &arm.body {
                    MatchArmBody::Expr(e2) => ie_expr(e2, esc, out, sink),
                    MatchArmBody::Block(b) => ie_block(b, esc, out, sink),
                }
            }
        }
        ExprKind::While { cond, body, .. } => {
            ie_expr(cond, false, out, sink);
            ie_block(body, false, out, sink);
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            ie_expr(scrutinee, false, out, sink);
            // Plan 106: same guard position as in `IfLet` above.
            if let Some(g) = guard { ie_expr(g, false, out, sink); }
            ie_block(body, false, out, sink);
        }
        ExprKind::Loop { body, .. } => ie_block(body, false, out, sink),
        ExprKind::For { iter, body, .. } | ExprKind::ParallelFor { iter, body, .. } => {
            ie_expr(iter, false, out, sink);
            ie_block(body, false, out, sink);
        }
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(e2) => ie_mark_all(e2, out),
            ClosureBody::Block(b) => ie_mark_all_block(b, out),
        },
        ExprKind::ClosureFull(sig) => match &sig.body {
            FnBody::Block(b) => ie_mark_all_block(b, out),
            FnBody::Expr(e2) => ie_mark_all(e2, out),
            FnBody::External => {}
        },
        ExprKind::Lambda { body, .. } => ie_mark_all(body, out),
        // Конкурентные формы: чайлд может пережить кадр родителя — любой
        // захваченный Ident = эскейп (та же логика, что замыкания).
        ExprKind::Spawn(inner) => ie_mark_all(inner, out),
        ExprKind::Supervised { body, cancel, .. } => {
            if let Some(c) = cancel { ie_mark_all(c, out); }
            ie_mark_all_block(body, out);
        }
        ExprKind::Detach(b) | ExprKind::Blocking(b) => ie_mark_all_block(b, out),
        ExprKind::TupleLit(elems) => {
            for e2 in elems { ie_expr(e2, true, out, sink); }
        }
        ExprKind::ArrayLit(elems) => {
            for elem in elems {
                match elem {
                    ArrayElem::Item(e2) | ArrayElem::Spread(e2) => ie_expr(e2, true, out, sink),
                }
            }
        }
        ExprKind::RecordLit { fields, .. } => {
            for f in fields {
                match &f.value {
                    Some(v) => ie_expr(v, true, out, sink),
                    // #668: shorthand `{ name }` = `{ name: name }` -- an escape sink
                    // for the local `name` (the sret stack-slot predicate consults
                    // this set; a miss here handed a dangling stack pointer out
                    // inside a heap record -- the http_proxy_chain leftover corruption).
                    None if !f.is_spread => { out.insert(f.name.clone()); }
                    None => {}
                }
            }
        }
        ExprKind::InterpolatedStr { parts } => {
            for p in parts {
                if let InterpStrPart::Expr { expr, .. } = p {
                    ie_expr(expr, false, out, sink);
                }
            }
        }
        ExprKind::Try(inner) | ExprKind::Bang(inner) => ie_expr(inner, esc, out, sink),
        ExprKind::Coalesce(a, b) => {
            ie_expr(a, esc, out, sink);
            ie_expr(b, esc, out, sink);
        }
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => ie_expr(inner, esc, out, sink),
        ExprKind::TurboFish { base, .. } => ie_expr(base, esc, out, sink),
        ExprKind::With { bindings, body } => {
            for b in bindings { ie_expr(&b.handler, false, out, sink); }
            ie_block(body, false, out, sink);
        }
        _ => {}
    }
}

/// Per-fn analysis context — scope stack + accumulator.
struct EscapeCtx<'a> {
    escaped: &'a HashSet<String>,
    value_records: &'a HashSet<String>,
    /// Channel 196 (#450): the checker's type for every expression id.
    /// Empty for `analyze_module` (no channel) -- the shape rules then
    /// carry the analysis alone, exactly as before.
    resolved_types: &'a std::collections::HashMap<
        crate::ast::ExprId,
        crate::types::ResolvedType,
    >,
    /// Stack of scopes; innermost at the back. Each scope holds Let-bindings
    /// declared in that block (name → was_value_record).
    scopes: Vec<Scope>,
    /// Output: names of bindings (most-recently bound matching name) that
    /// must be promoted. V1 conservative: shadowing rare in Nova bodies;
    /// we record on bare name. Codegen matches by name at the emit_let
    /// site, which sees exactly the binding's scope.
    promoted: HashSet<String>,
}

/// True if `type_name` is a primitive scalar type that may need heap
/// promotion when its address escapes (e.g. `let x int = 5; return &x`).
/// Does NOT include "str" — str is a heap-record in Nova.
fn is_primitive_for_escape(type_name: &str) -> bool {
    matches!(
        type_name,
        "int" | "uint"
        | "i8" | "i16" | "i32" | "i64"
        | "u8" | "u16" | "u32" | "u64"
        | "f32" | "f64"
        | "bool" | "char"
    )
}

#[derive(Default)]
struct Scope {
    /// Locals declared in this scope that are bound to a value-record type.
    /// Key: binding name; value: source TypeDecl name (informational).
    value_record_locals: HashMap<String, String>,
    /// Locals declared in this scope that are bound to a primitive scalar type.
    primitive_locals: HashSet<String>,
}

impl<'a> EscapeCtx<'a> {
    fn push_scope(&mut self) {
        self.scopes.push(Scope::default());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    /// True if `name` is currently bound to a value-record local (search
    /// from innermost scope outward — first hit wins).
    fn lookup_value_record_local(&self, name: &str) -> Option<&str> {
        for s in self.scopes.iter().rev() {
            if let Some(tname) = s.value_record_locals.get(name) {
                return Some(tname.as_str());
            }
        }
        None
    }

    fn register_value_record_local(&mut self, binding: &str, type_name: &str) {
        if let Some(top) = self.scopes.last_mut() {
            top.value_record_locals.insert(binding.to_string(), type_name.to_string());
        }
    }

    /// Mark `name` as promoted (escape detected).
    /// Accepts both value-record locals AND primitive-scalar locals.
    fn mark_promoted(&mut self, name: &str) {
        if self.lookup_value_record_local(name).is_some()
            || self.scopes.iter().rev().any(|s| s.primitive_locals.contains(name))
        {
            self.promoted.insert(name.to_string());
        }
    }

    /// Resolve a TypeRef to a value-record type name, если applicable.
    /// Recognizes plain `TypeRef::Named { path, .. }` where path.last() ∈
    /// value_records. Wrappers (ro/mut/unsafe/ptr) — V1 conservative: not
    /// recognized (treat as non-value-record source).
    fn resolve_value_record_type(&self, t: &TypeRef) -> Option<String> {
        match t {
            TypeRef::Named { path, .. } => {
                let last = path.last()?;
                if self.value_records.contains(last) {
                    Some(last.clone())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Best-effort infer: if `value` is a record-literal `X { ... }` where
    /// X is a value-record, return X. (Allows let-without-annotation
    /// `let v = Vec3 { x:1, y:2, z:3 }` to register as value-record local.)
    ///
    /// №390 fix: ALSO recognizes the canonical `X.new(...)` constructor-call
    /// idiom (`Type.new(...)` — the convention enforced project-wide, see
    /// `feedback-ctor-new-not-of`) as a value-record source when `X` is a
    /// known value-record type. Before this, a binding like
    /// `mut counter = AtomicInt.new(1)` (no type annotation, RHS is a Call —
    /// NOT a RecordLit) was never registered as a value-record local, so a
    /// later escaping `&counter` (e.g. stored into a returned record field,
    /// `Holder { cell: &counter }`) silently failed to promote: `counter`
    /// stayed stack-allocated, and `&counter` became a dangling pointer the
    /// moment the constructing fn returned — confirmed root cause of №390
    /// (docs/plans/221.1-bug-sweep.md): `std/src/net/tcp.nv::TcpStream.from_raw`
    /// builds its `rc *mut AtomicInt` field via exactly this pattern, so
    /// `TcpStream.@close()`'s `@rc.fetch_sub(1) == 1` gate silently reads
    /// garbage and skips the real `net_tcp_close()` call — the peer's FIN
    /// then never gets sent, and `libuv`/Vela were never at fault.
    fn infer_value_record_from_expr(&self, value: &Expr) -> Option<String> {
        // CHANNEL 196 FIRST (#450). The checker already knows what this
        // expression's type is; the shape rules below only ever knew two
        // spellings of it. Kill-switch NOVA_KILL_ESCAPE_TYPE_CHANNEL=1 falls
        // back to shape-only, restoring the pre-fix behaviour on the same
        // binary.
        if std::env::var("NOVA_KILL_ESCAPE_TYPE_CHANNEL").as_deref() != Ok("1") {
            if let Some(crate::types::ResolvedType::Named { name, .. }) =
                self.resolved_types.get(&value.id)
            {
                if self.value_records.contains(name)
                    || crate::codegen::emit_c::RUNTIME_VALUE_RECORD_CTOR_TYPES
                        .contains(&name.as_str())
                {
                    return Some(name.clone());
                }
            }
        }
        match &value.kind {
            ExprKind::RecordLit { type_name: Some(path), .. } => {
                let last = path.last()?;
                if self.value_records.contains(last) {
                    Some(last.clone())
                } else {
                    None
                }
            }
            ExprKind::Call { func, .. } => {
                if let ExprKind::Path(segs) = &func.kind {
                    if segs.len() >= 2 && segs.last().map(String::as_str) == Some("new") {
                        // Any earlier segment naming a known value-record type
                        // covers both the bare `X.new(...)` form and a
                        // module-qualified `mod.X.new(...)` path. Falls back
                        // to RUNTIME_VALUE_RECORD_CTOR_TYPES (№390 fix) for
                        // hand-C-backed sync primitives (AtomicInt & co.),
                        // which are RUNTIME_DEFINED_TYPES-gated and so do NOT
                        // reliably appear in `self.value_records` (built from
                        // `module.items`/`peer_files`, which skip these types'
                        // TypeDecl when their home module isn't a *direct*
                        // peer of the entry file — see the const's own doc).
                        for seg in &segs[..segs.len() - 1] {
                            if self.value_records.contains(seg)
                                || crate::codegen::emit_c::RUNTIME_VALUE_RECORD_CTOR_TYPES
                                    .contains(&seg.as_str())
                            {
                                return Some(seg.clone());
                            }
                        }
                    }
                }
                None
            }
            // #450: the checker annotates no `If`/`Match`/`Block` node, so the
            // channel lookup above misses for `mut c = if f { A } else { B }`
            // and the value stayed on the stack. Walk to the branch tails,
            // which the channel DOES know. Agreement is not required: any
            // branch yielding a value-record makes the binding one, and a
            // binding cannot be a value-record on one path only.
            ExprKind::If { then, else_, .. } => {
                if let Some(t) = then.trailing.as_ref() {
                    if let Some(n) = self.infer_value_record_from_expr(t) {
                        return Some(n);
                    }
                }
                match else_.as_ref()? {
                    ElseBranch::Block(b) => {
                        self.infer_value_record_from_expr(b.trailing.as_ref()?)
                    }
                    ElseBranch::If(e) => self.infer_value_record_from_expr(e),
                }
            }
            ExprKind::Match { arms, .. } => arms.iter().find_map(|arm| match &arm.body {
                MatchArmBody::Expr(e) => self.infer_value_record_from_expr(e),
                MatchArmBody::Block(b) => b
                    .trailing
                    .as_ref()
                    .and_then(|t| self.infer_value_record_from_expr(t)),
            }),
            ExprKind::Block(b) => {
                self.infer_value_record_from_expr(b.trailing.as_ref()?)
            }
            _ => None,
        }
    }

    fn walk_block(&mut self, b: &Block, is_fn_body: bool) {
        self.push_scope();
        for stmt in &b.stmts {
            self.walk_stmt(stmt);
        }
        if let Some(trailing) = &b.trailing {
            if is_fn_body {
                // Tail expression в fn-body block = return position.
                self.walk_expr_in_return(trailing);
            } else {
                self.walk_expr(trailing);
            }
        }
        self.pop_scope();
    }

    fn walk_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let(decl) => {
                // A pointer returned via a local alias retains the original
                // cell. Reuse the identifier sink walk, before binding the name.
                if matches!(&decl.pattern, Pattern::Ident { name, .. } if self.escaped.contains(name))
                    && matches!(decl.value.kind, ExprKind::Unary { op: UnOp::AddrOf, .. })
                {
                    self.walk_expr_in_escape(&decl.value);
                } else {
                    self.walk_expr(&decl.value);
                }
                if let Pattern::Ident { name, .. } = &decl.pattern {
                    let resolved = decl.ty.as_ref()
                        .and_then(|t| self.resolve_value_record_type(t))
                        .or_else(|| self.infer_value_record_from_expr(&decl.value));
                    if let Some(type_name) = resolved {
                        self.register_value_record_local(name, &type_name);
                    } else {
                        // D216 §4: an inferred scalar owns storage just like an
                        // annotated one. Only register local declarations here,
                        // never the parameter or receiver supplying the value.
                        use crate::types::ResolvedType as R;
                        let primitive = match &decl.ty {
                            Some(TypeRef::Named { path, .. }) =>
                                path.last().is_some_and(|n| is_primitive_for_escape(n)),
                            Some(_) => false,
                            None => match self.resolved_types.get(&decl.value.id) {
                                Some(R::Scalar { .. } | R::Float { .. } | R::Bool) => true,
                                Some(R::Named { name, .. }) => is_primitive_for_escape(name),
                                _ => false,
                            },
                        };
                        if primitive {
                            if let Some(scope) = self.scopes.last_mut() {
                                scope.primitive_locals.insert(name.clone());
                            }
                        }
                    }
                }
            }
            Stmt::Return { value: Some(e), .. } | Stmt::Break { value: Some(e), .. } => {
                self.walk_expr_in_return(e);
            }
            Stmt::Return { value: None, .. } => {}
            Stmt::Throw { value, .. } => {
                // Thrown values escape (caller catches). Conservative:
                // treat as return-position.
                self.walk_expr_in_return(value);
            }
            Stmt::Assign { target, value, .. } => {
                // A destination can outlive the scope of an address on
                // the right, even when the destination is another local.
                self.walk_expr(target);
                self.walk_expr_in_escape(value);
            }
            Stmt::Expr(e) => self.walk_expr(e),
            Stmt::Const(_) => {}
            Stmt::Break { .. } | Stmt::ConsumeReceiver(_) | Stmt::Continue(_) => {}
            Stmt::Defer { body, .. } => {
                // Defer body executes on scope exit. Treat as normal walk —
                // `&v` ставшее escape через capture inside defer body will
                // still be detected via the inner ClosureLight/RecordLit
                // arms.
                self.walk_expr(body);
            }
            Stmt::ConsumeScope { init, body, .. } => {
                self.walk_expr(init);
                self.walk_block(body, /*is_fn_body=*/ false);
            }
            Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => {
                self.walk_expr(expr);
            }
            Stmt::Apply { .. } | Stmt::Calc { .. } | Stmt::Reveal { .. } => {
                // Ghost / spec-only statements — no runtime escape effect.
            }
            // Plan 136: tuple destructuring assignment — walk all lhs + rhs.
            Stmt::TupleAssign { lhs, rhs, .. } => {
                for e in lhs { self.walk_expr(e); }
                for e in rhs { self.walk_expr_in_escape(e); }
            }
        }
    }

    /// Walk expression in *neutral* context — no escape detection.
    fn walk_expr(&mut self, e: &Expr) {
        match &e.kind {
            // Plan 127 V1 condition: bare `&v` без an enclosing escape sink
            // — does NOT trigger promotion. Only `&v` reaching an escape
            // position promotes. This is the key correctness point: locally-
            // scoped `let p = &v` stays stack (A127.1).
            ExprKind::Unary { op: UnOp::AddrOf, operand } => {
                self.walk_expr(operand);
            }
            // Plan 118.7: `raw &x` — сырой стек-адрес, никогда не промоутит.
            // Escape analysis не применяется к RawAddrOf — это намеренно
            // сырой указатель, программист берёт ответственность.
            ExprKind::Unary { op: UnOp::RawAddrOf, operand } => {
                self.walk_expr(operand);
            }
            ExprKind::Unary { operand, .. } => self.walk_expr(operand),
            ExprKind::Block(b) => self.walk_block(b, /*is_fn_body=*/ false),
            ExprKind::Binary { left, right, .. } => {
                self.walk_expr(left);
                self.walk_expr(right);
            }
            ExprKind::Call { func, args, .. } => {
                self.walk_expr(func);
                // V1 escape sink: passing `&v` as an arg — conservative
                // OVER-promote (callee may store it). Walk each arg в
                // escape mode for `&v` детектирования.
                for a in args {
                    self.walk_expr_in_escape(a.expr());
                }
            }
            ExprKind::Member { obj, .. } => self.walk_expr(obj),
            ExprKind::Index { obj, index } => {
                self.walk_expr(obj);
                self.walk_expr(index);
            }
            ExprKind::TurboFish { base, .. } => self.walk_expr(base),
            ExprKind::Try(inner) | ExprKind::Bang(inner) => self.walk_expr(inner),
            ExprKind::Coalesce(a, b) => {
                self.walk_expr(a);
                self.walk_expr(b);
            }
            ExprKind::As(inner, _) | ExprKind::Is(inner, _) => self.walk_expr(inner),
            ExprKind::If { cond, then, else_ } => {
                self.walk_expr(cond);
                self.walk_block(then, /*is_fn_body=*/ false);
                if let Some(e) = else_ { self.walk_else_branch(e); }
            }
            ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
                self.walk_expr(scrutinee);
                if let Some(g) = guard { self.walk_expr(g); }
                self.walk_block(then, /*is_fn_body=*/ false);
                if let Some(e) = else_ { self.walk_else_branch(e); }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.walk_expr(scrutinee);
                for arm in arms {
                    if let Some(g) = &arm.guard { self.walk_expr(g); }
                    self.walk_match_arm_body(&arm.body, /*escape=*/ false);
                }
            }
            ExprKind::While { cond, body, .. } => {
                self.walk_expr(cond);
                self.walk_block(body, /*is_fn_body=*/ false);
            }
            ExprKind::WhileLet { scrutinee, guard, body, .. } => {
                self.walk_expr(scrutinee);
                if let Some(g) = guard { self.walk_expr(g); }
                self.walk_block(body, /*is_fn_body=*/ false);
            }
            ExprKind::Loop { body, .. } => self.walk_block(body, /*is_fn_body=*/ false),
            ExprKind::For { iter, body, .. } => {
                self.walk_expr(iter);
                self.walk_block(body, /*is_fn_body=*/ false);
            }
            ExprKind::ParallelFor { iter, body, .. } => {
                self.walk_expr(iter);
                self.walk_block(body, /*is_fn_body=*/ false);
            }
            ExprKind::Select { arms } => {
                for arm in arms {
                    if let Some(g) = &arm.guard { self.walk_expr(g); }
                    // SelectArm body field name varies — handled безопасно
                    // через Display-less ignore (conservative).
                    let _ = arm;
                }
            }
            ExprKind::ClosureLight { body, .. } => {
                // V1 escape sink: closure capture — `&v` inside a closure
                // body escapes if the closure escapes. Conservative OVER-
                // promote: any `&v` inside any closure body promotes.
                self.walk_closure_body(body, /*escape=*/ true);
            }
            ExprKind::ClosureFull(sig) => {
                self.walk_fn_body_escape(&sig.body);
            }
            ExprKind::Lambda { body, .. } => {
                self.walk_expr_in_escape(body);
            }
            ExprKind::With { bindings, body } => {
                for b in bindings {
                    self.walk_expr(&b.handler);
                }
                self.walk_block(body, /*is_fn_body=*/ false);
            }
            ExprKind::HandlerLit { .. } => {
                // Handler literal — methods registered later; conservative
                // skip (V1 не отслеживает captures внутрь handler-методов).
            }
            ExprKind::TupleLit(elems) => {
                for e in elems { self.walk_expr(e); }
            }
            ExprKind::ArrayLit(elems) => {
                for elem in elems {
                    match elem {
                        ArrayElem::Item(e) | ArrayElem::Spread(e) => self.walk_expr(e),
                    }
                }
            }
            ExprKind::RecordLit { fields, .. } => {
                // V1 escape sink: `OtherRecord { field: &v }` — if the
                // enclosing record is HEAP-allocated, &v escapes via heap
                // field. We can't easily distinguish heap vs value-record
                // syntactic source w/o type-checker; conservative: treat
                // all record-lit field positions as escape sinks.
                for f in fields {
                    if let Some(v) = &f.value {
                        self.walk_expr_in_escape(v);
                    }
                }
            }
            ExprKind::InterpolatedStr { parts } => {
                for p in parts {
                    if let InterpStrPart::Expr { expr, .. } = p {
                        self.walk_expr(expr);
                    }
                }
            }
            // Plan 127 V1: scalar / leaf expr kinds — no escape detection.
            _ => {}
        }
    }

    /// Walk `else { ... }` / `else if ...` branch.
    fn walk_else_branch(&mut self, eb: &ElseBranch) {
        match eb {
            ElseBranch::Block(b) => self.walk_block(b, /*is_fn_body=*/ false),
            ElseBranch::If(e) => self.walk_expr(e),
        }
    }

    fn walk_match_arm_body(&mut self, body: &MatchArmBody, escape: bool) {
        match body {
            MatchArmBody::Expr(e) => {
                if escape { self.walk_expr_in_escape(e); } else { self.walk_expr(e); }
            }
            MatchArmBody::Block(b) => self.walk_block(b, /*is_fn_body=*/ false),
        }
    }

    fn walk_closure_body(&mut self, body: &ClosureBody, escape: bool) {
        match body {
            ClosureBody::Expr(e) => {
                if escape { self.walk_expr_in_escape(e); } else { self.walk_expr(e); }
            }
            ClosureBody::Block(b) => {
                // Walk block — any `&v` тон inside still goes through
                // walk_stmt/walk_expr arms which themselves call escape
                // recursion at sub-positions (return/heap-field/closure).
                self.walk_block(b, /*is_fn_body=*/ false);
            }
        }
    }

    fn walk_fn_body_escape(&mut self, body: &FnBody) {
        match body {
            FnBody::Block(b) => self.walk_block(b, /*is_fn_body=*/ true),
            FnBody::Expr(e) => self.walk_expr_in_escape(e),
            FnBody::External => {}
        }
    }

    /// Walk expression in *return* position — bare `&IDENT` promotes the
    /// referenced local. This is the canonical A127.2 case.
    fn walk_expr_in_return(&mut self, e: &Expr) {
        self.walk_expr_in_escape(e);
    }

    /// Walk expression in an *escape* position — bare `&IDENT` promotes the
    /// referenced local. Recurses through tail-position constructs (if/
    /// match arms, block trailing, paren) so `if cond => &v else => other`
    /// is recognized.
    fn walk_expr_in_escape(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Unary { op: UnOp::AddrOf, operand } => {
                // Bare `&IDENT` reaching an escape sink — promote IDENT.
                if let ExprKind::Ident(name) = &operand.kind {
                    self.mark_promoted(name);
                }
                // Recurse into operand for nested escape (rare: `&(&v)` —
                // but operand walk handles further `&` chains).
                self.walk_expr(operand);
            }
            // Plan 118.7: `raw &x` в escape position — НЕ промоутит.
            // Сырой стек-адрес: программист знает что делает.
            ExprKind::Unary { op: UnOp::RawAddrOf, operand } => {
                self.walk_expr(operand);
            }
            // Tail-position recursion: nested expressions where the result
            // is still in escape position.
            ExprKind::Block(b) => {
                self.push_scope();
                for stmt in &b.stmts {
                    self.walk_stmt(stmt);
                }
                if let Some(trailing) = &b.trailing {
                    self.walk_expr_in_escape(trailing);
                }
                self.pop_scope();
            }
            ExprKind::If { cond, then, else_ } => {
                self.walk_expr(cond);
                self.walk_block_escape_tail(then);
                if let Some(eb) = else_ {
                    match eb {
                        ElseBranch::Block(b) => self.walk_block_escape_tail(b),
                        ElseBranch::If(e) => self.walk_expr_in_escape(e),
                    }
                }
            }
            // Plan 106: the `&& guard` is a condition, walked like `cond` of
            // the `If` arm above -- `&v` taken there escapes the same way.
            ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
                self.walk_expr(scrutinee);
                if let Some(g) = guard { self.walk_expr(g); }
                self.walk_block_escape_tail(then);
                if let Some(eb) = else_ {
                    match eb {
                        ElseBranch::Block(b) => self.walk_block_escape_tail(b),
                        ElseBranch::If(e) => self.walk_expr_in_escape(e),
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.walk_expr(scrutinee);
                for arm in arms {
                    if let Some(g) = &arm.guard { self.walk_expr(g); }
                    self.walk_match_arm_body(&arm.body, /*escape=*/ true);
                }
            }
            ExprKind::Call { .. } => {
                // Non-escape recursion into general call (args have their own
                // escape walk inside walk_expr Call arm).
                self.walk_expr(e);
            }
            // Other expression forms in escape position — fall back to
            // neutral walk (no Ident-level escape recognition without `&`).
            _ => self.walk_expr(e),
        }
    }

    /// Walk a block whose tail expression is in escape position.
    fn walk_block_escape_tail(&mut self, b: &Block) {
        self.push_scope();
        for stmt in &b.stmts {
            self.walk_stmt(stmt);
        }
        if let Some(trailing) = &b.trailing {
            self.walk_expr_in_escape(trailing);
        }
        self.pop_scope();
    }
}

// =============================================================================
// Plan 172.15 Ф.1 — условия (2)+(3) свойства `__sret`
// =============================================================================
//
// `__sret` (план 172.14) — КЛАСС оптимизации: возврат составного значения в
// буфер вызывающего вместо `nova_alloc`. Решение владельца 2026-08-08 —
// периметр задаётся СВОЙСТВОМ из трёх обязательных условий, а не перечнем
// форм:
//
//   (1) значение read-only — от записи до возврата не мутируется;
//   (2) строится ВНУТРИ функции и записывается РОВНО ОДИН раз;
//   (3) не покидает функцию иначе как через возврат.
//
// Условия (2)+(3) живут ЗДЕСЬ, а не в кодогене, потому что это тот же вопрос
// о путях значения, на который отвечает анализ убегания плана 127 (модуль
// целиком), и обход должен быть ПОЛНЫМ по формам выражений — ровно как
// `ie_mark_all`. Третьего разбора не заводится: кодоген (`emit_c.rs`,
// `sret_fn_eligible`) спрашивает отсюда, а сторону ВЫЗЫВАЮЩЕГО (можно ли
// отдать стек-слот) по-прежнему решает `EscapeResult::ident_escapes`.

/// Plan 172.15 Ф.1: хвостовое выражение тела `fd` — единственная точка, где
/// строится возвращаемое значение, — или `None`, если свойство не выполнено.
///
/// «Единственная» проверяется буквально: во всём теле ВНЕ хвоста не должно
/// быть ни одного производителя значения (record-литерала) и ни одного
/// раннего выхода (`return`/`throw`). Тогда:
///
/// * условие (2) выполнено — запись ровно одна, в хвосте;
/// * условие (3) выполнено СТРУКТУРНО: производитель — временное хвостового
///   выражения, у него нет имени, через которое значение могло бы уйти
///   куда-то кроме `return`;
/// * условие (1) на участке «запись → возврат» выполнено пусто: между ними
///   нет ни одной программной точки. Объявленную часть условия (1)
///   (`-> mut`, fluent `-> @`) проверяет кодоген — она о сигнатуре, не о теле.
///
/// Блок-обёртки прозрачны: `unsafe { … }` (и любой блок-выражение) не меняет
/// ни значения, ни момента записи, поэтому на применимость оптимизации влиять
/// не должен — прямое решение владельца 2026-08-08.
pub fn sret_sole_tail_producer(fd: &FnDecl) -> Option<&Expr> {
    match &fd.body {
        FnBody::Expr(e) => sret_unwrap_tail(e),
        FnBody::Block(b) => {
            // A block that is one `return e;` is an arrow body in block
            // clothing: `e` is its tail.
            if b.trailing.is_none() {
                if let [Stmt::Return { value: Some(e), .. }] = b.stmts.as_slice() {
                    return sret_unwrap_tail(e);
                }
            }
            if !sret_stmts_are_producer_free(&b.stmts) {
                return None;
            }
            sret_unwrap_tail(b.trailing.as_deref()?)
        }
        FnBody::External => None,
    }
}

/// Plan 172.15 Ф.1: хвост сквозь прозрачные блок-обёртки, БЕЗ проверок —
/// для эмиссии, когда свойство уже установлено `sret_sole_tail_producer`.
/// Обёртка `unsafe { … }` на применимость оптимизаций влиять не должна
/// (решение владельца 2026-08-08), поэтому взводить проброс `_out` надо на
/// том выражении, которое значение действительно СТРОИТ, а не на обёртке.
pub fn sret_tail_expr(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Block(b) => match b.trailing.as_deref() {
            Some(t) => sret_tail_expr(t),
            None => e,
        },
        _ => e,
    }
}

/// Разворачивает прозрачные блок-обёртки хвоста (в т.ч. `unsafe { … }`),
/// проверяя, что их собственные стейтменты производителей не содержат.
fn sret_unwrap_tail(e: &Expr) -> Option<&Expr> {
    match &e.kind {
        ExprKind::Block(b) => {
            if !sret_stmts_are_producer_free(&b.stmts) {
                return None;
            }
            sret_unwrap_tail(b.trailing.as_deref()?)
        }
        _ => Some(e),
    }
}

/// Ни один стейтмент не строит значение и не выходит из функции раньше.
fn sret_stmts_are_producer_free(stmts: &[Stmt]) -> bool {
    !stmts.iter().any(sret_stmt_builds_or_exits)
}

fn sret_stmt_builds_or_exits(stmt: &Stmt) -> bool {
    match stmt {
        // Ранний выход — вторая точка возврата: под `__sret` он записал бы
        // буфер вызывающего второй раз (`return Self{…}`) либо оставил бы его
        // недописанным. Оба исхода — нарушение (2).
        Stmt::Return { .. } | Stmt::Throw { .. } => true,
        Stmt::Let(d) => sret_expr_builds(&d.value),
        Stmt::Expr(e) => sret_expr_builds(e),
        Stmt::Assign { target, value, .. } => {
            sret_expr_builds(target) || sret_expr_builds(value)
        }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            lhs.iter().any(sret_expr_builds) || rhs.iter().any(sret_expr_builds)
        }
        Stmt::Defer { body, .. } => sret_expr_builds(body),
        Stmt::ConsumeScope { init, body, .. } => {
            sret_expr_builds(init) || sret_block_builds(body)
        }
        Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => sret_expr_builds(expr),
        Stmt::Const(_) | Stmt::Break { .. } | Stmt::ConsumeReceiver(_) | Stmt::Continue(_) => false,
        Stmt::Apply { .. } | Stmt::Calc { .. } | Stmt::Reveal { .. } => false,
    }
}

fn sret_block_builds(b: &Block) -> bool {
    b.stmts.iter().any(sret_stmt_builds_or_exits)
        || b.trailing.as_deref().map_or(false, sret_expr_builds)
}

/// Полный обход по формам выражений (тот же периметр, что `ie_mark_all`):
/// содержит ли выражение производителя значения — record-литерал — либо
/// ранний выход. Умолчание `_ => false` достижимо только для листовых форм
/// (литералы, идентификаторы, пути), которые значений-записей не строят.
fn sret_expr_builds(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::RecordLit { .. } => true,
        ExprKind::Call { func, args, .. } => {
            sret_expr_builds(func) || args.iter().any(|a| sret_expr_builds(a.expr()))
        }
        ExprKind::Member { obj, .. } => sret_expr_builds(obj),
        ExprKind::Index { obj, index } => sret_expr_builds(obj) || sret_expr_builds(index),
        ExprKind::Unary { operand, .. } => sret_expr_builds(operand),
        ExprKind::Binary { left, right, .. } => {
            sret_expr_builds(left) || sret_expr_builds(right)
        }
        ExprKind::Block(b) => sret_block_builds(b),
        ExprKind::If { cond, then, else_ } => {
            sret_expr_builds(cond)
                || sret_block_builds(then)
                || else_.as_ref().map_or(false, sret_else_builds)
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            sret_expr_builds(scrutinee)
                || guard.as_ref().map_or(false, |g| sret_expr_builds(g))
                || sret_block_builds(then)
                || else_.as_ref().map_or(false, sret_else_builds)
        }
        ExprKind::Match { scrutinee, arms } => {
            sret_expr_builds(scrutinee)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().map_or(false, sret_expr_builds)
                        || match &arm.body {
                            MatchArmBody::Expr(e2) => sret_expr_builds(e2),
                            MatchArmBody::Block(b) => sret_block_builds(b),
                        }
                })
        }
        ExprKind::While { cond, body, .. } => {
            sret_expr_builds(cond) || sret_block_builds(body)
        }
        ExprKind::WhileLet { scrutinee, guard, body, .. } => {
            sret_expr_builds(scrutinee)
                || guard.as_ref().map_or(false, |g| sret_expr_builds(g))
                || sret_block_builds(body)
        }
        ExprKind::Loop { body, .. } => sret_block_builds(body),
        ExprKind::For { iter, body, .. } | ExprKind::ParallelFor { iter, body, .. } => {
            sret_expr_builds(iter) || sret_block_builds(body)
        }
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(e2) => sret_expr_builds(e2),
            ClosureBody::Block(b) => sret_block_builds(b),
        },
        ExprKind::ClosureFull(sig) => match &sig.body {
            FnBody::Block(b) => sret_block_builds(b),
            FnBody::Expr(e2) => sret_expr_builds(e2),
            FnBody::External => false,
        },
        ExprKind::Lambda { body, .. } => sret_expr_builds(body),
        ExprKind::Spawn(inner) => sret_expr_builds(inner),
        ExprKind::Supervised { body, cancel, .. } => {
            cancel.as_ref().map_or(false, |c| sret_expr_builds(c)) || sret_block_builds(body)
        }
        ExprKind::Detach(b) | ExprKind::Blocking(b) => sret_block_builds(b),
        ExprKind::TupleLit(elems) => elems.iter().any(sret_expr_builds),
        ExprKind::ArrayLit(elems) => elems.iter().any(|elem| match elem {
            ArrayElem::Item(e2) | ArrayElem::Spread(e2) => sret_expr_builds(e2),
        }),
        ExprKind::InterpolatedStr { parts } => parts.iter().any(|p| match p {
            InterpStrPart::Expr { expr, .. } => sret_expr_builds(expr),
            _ => false,
        }),
        ExprKind::Try(inner) | ExprKind::Bang(inner) => sret_expr_builds(inner),
        ExprKind::Coalesce(a, b) => sret_expr_builds(a) || sret_expr_builds(b),
        ExprKind::As(inner, _) | ExprKind::Is(inner, _) => sret_expr_builds(inner),
        ExprKind::TurboFish { base, .. } => sret_expr_builds(base),
        ExprKind::With { bindings, body } => {
            bindings.iter().any(|b| sret_expr_builds(&b.handler)) || sret_block_builds(body)
        }
        _ => false,
    }
}

fn sret_else_builds(eb: &ElseBranch) -> bool {
    match eb {
        ElseBranch::Block(b) => sret_block_builds(b),
        ElseBranch::If(e2) => sret_expr_builds(e2),
    }
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::LetDecl;
    use crate::parser::parse;

    fn analyze(src: &str) -> EscapeResult {
        let module = parse(src).expect("parse");
        analyze_module(&module)
    }

    #[test]
    fn inferred_primitive_escape_uses_owned_storage() {
        let mut module = parse(r#"
module esc.primitive
fn direct(n int) -> *mut int {
    mut x = n
    return &x
}
fn tail(n bool) -> *bool {
    ro x = n
    (&x)
}
fn via_alias(n f64) -> *f64 {
    ro x = n
    ro p = &x
    p
}
fn assigned_outer(n int) -> *mut int {
    mut seed = 0
    mut p = &seed
    for i in 0..2 {
        mut x = i + n
        p = &x
    }
    p
}
fn assigned_branch(n int) -> *mut int {
    mut seed = 0
    mut p = &seed
    mut x = n
    p = if n > 0 { &x } else { &seed }
    p
}
fn borrow(mut x int) -> *mut int => &x
fn local(n int) -> int {
    ro x = n
    ro p = &x
    x + 1
}
"#).expect("parse");
        // The debug checker needs more than the default test thread stack.
        let r = std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(move || {
            let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
            // The in-memory module has no source peers or imports.
            crate::check_pipeline::prepare_module_for_check(
                &repo.join("esc/primitive.nv"), &mut module, repo, &repo.join("std/src"), false,
            ).unwrap_or_else(|err| match err {
                crate::check_pipeline::PrepareError::Import(e) => panic!("import: {e}"),
                crate::check_pipeline::PrepareError::Embed(e) => panic!("embed: {e:?}"),
                crate::check_pipeline::PrepareError::FromItems(e) => panic!("from_items: {e:?}"),
                crate::check_pipeline::PrepareError::StaticPacks(e) => panic!("static packs: {e:?}"),
            });
            let env = crate::types::check_module(&module).expect("check");
            analyze_module_with_types(&module, &env.resolved_types, &env.resolved_callees)
        }).unwrap().join().unwrap();
        for f in ["direct", "tail", "via_alias", "assigned_outer", "assigned_branch"] {
            assert!(r.is_promoted(f, "x"), "{f}");
            assert!(!r.is_promoted(f, "n"), "{f}");
        }
        assert!(!r.is_promoted("borrow", "x"));
        assert!(!r.is_promoted("local", "x"));
    }

    #[test]
    fn empty_module_no_promotions() {
        let r = analyze("module plan127_test.empty");
        assert!(!r.has_any_promoted());
    }

    // Plan 106: the `&& guard` of `if`/`while Pat = e` is a condition like
    // any other -- an address taken there escapes like one taken in the
    // then-block or in a plain `if` condition (the controls below). The
    // walk skipped the field, so the record stayed on the stack.
    #[test]
    fn address_taken_in_if_let_guard_promotes_like_in_then_block() {
        for src in [
            "module esc.iflet_then\n\
             type Cell value { mut n int }\n\
             fn Cell.new(v int) -> Cell => { n: v }\n\
             fn opt() -> Option[int] => Some(1)\n\
             fn keep(p *mut Cell) -> bool => true\n\
             fn g() -> bool {\n    mut c = Cell.new(1)\n    \
             if Some(y) = opt() { keep(&c) } else { false }\n}\n",
            "module esc.iflet_guard\n\
             type Cell value { mut n int }\n\
             fn Cell.new(v int) -> Cell => { n: v }\n\
             fn opt() -> Option[int] => Some(1)\n\
             fn keep(p *mut Cell) -> bool => true\n\
             fn g() -> bool {\n    mut c = Cell.new(1)\n    \
             if Some(y) = opt() && keep(&c) { true } else { false }\n}\n",
            "module esc.whilelet_guard\n\
             type Cell value { mut n int }\n\
             fn Cell.new(v int) -> Cell => { n: v }\n\
             fn opt() -> Option[int] => Some(1)\n\
             fn keep(p *mut Cell) -> bool => true\n\
             fn g() -> () {\n    mut c = Cell.new(1)\n    \
             while Some(y) = opt() && keep(&c) { }\n}\n",
        ] {
            let r = analyze(src);
            assert!(
                r.is_promoted("g", "c"),
                "`c` whose address is taken in a guard must be promoted: {src}"
            );
        }
    }

    #[test]
    fn no_value_records_no_promotions() {
        let src = r#"
module plan127_test.heap_only
type Vec3 { x f64, y f64, z f64 }
fn make() -> Vec3 =>
    { x: 1.0, y: 2.0, z: 3.0 }
"#;
        let r = analyze(src);
        assert!(!r.has_any_promoted(),
            "heap-record types must not trigger value-record promotion");
    }

    // D488 (registry 221.1 №2178): the retention summary is keyed by the
    // callee's declaration span and read only through the channel that names
    // the callee of a call site. `Some(false)`: keeps nothing it is given;
    // `Some(true)`: keeps that parameter; `None`: nothing readable to tell.
    const SUMMARY: &str = r#"
module d488_test.summary
type Sink { mut kept ro []u8 }
fn read(b []u8) -> int => b.len()
fn pass(b []u8) -> int => read(b)
fn relay(mut s Sink, b []u8) -> () { s.keep(b) }
fn outer(mut s Sink, b []u8) -> () { relay(s, b) }
fn Sink mut @keep(b []u8) -> () { @kept = b }
fn main() Io -> () {}
"#;

    /// Every expression of a body, outermost first.
    fn exprs<'m>(e: &'m Expr, out: &mut Vec<&'m Expr>) {
        out.push(e);
        match &e.kind {
            ExprKind::Call { func, args, .. } => {
                exprs(func, out);
                for a in args {
                    exprs(a.expr(), out);
                }
            }
            ExprKind::Block(b) => block_exprs(b, out),
            _ => {}
        }
    }

    fn block_exprs<'m>(b: &'m Block, out: &mut Vec<&'m Expr>) {
        for s in &b.stmts {
            match s {
                Stmt::Expr(e) | Stmt::Let(LetDecl { value: e, .. }) => exprs(e, out),
                _ => {}
            }
        }
        if let Some(t) = &b.trailing {
            exprs(t, out);
        }
    }

    /// The module of `SUMMARY` with the checker's channel as its contract
    /// goes: every call site -> the declaration it resolves to. A call here
    /// names a free function uniquely, or a method of its receiver's type.
    fn summary() -> (EscapeResult, Module) {
        let mut module = parse(SUMMARY).expect("parse");
        // Expression ids, as the pipeline stamps them before the checker.
        crate::number_exprs::number_exprs(&mut module);
        let decls: Vec<&FnDecl> = module.items.iter().filter_map(|i| match i {
            Item::Fn(fd) => Some(fd),
            _ => None,
        }).collect();
        let mut resolved_callees = HashMap::new();
        for fd in &decls {
            let mut sites = Vec::new();
            match &fd.body {
                FnBody::Block(b) => block_exprs(b, &mut sites),
                FnBody::Expr(e) => exprs(e, &mut sites),
                FnBody::External => {}
            }
            for site in sites {
                let ExprKind::Call { func, .. } = &site.kind else { continue };
                let name = match &func.kind {
                    ExprKind::Ident(n) => n.clone(),
                    ExprKind::Member { obj, name } => match &obj.kind {
                        // A parameter of type `Sink`: its method is the one declared.
                        ExprKind::Ident(p) if fd.params.iter().any(|q| q.name == *p) => name.clone(),
                        _ => continue,
                    },
                    // A method call on a simple name reads as a two-part path.
                    ExprKind::Path(parts) if parts.len() == 2
                        && fd.params.iter().any(|q| q.name == parts[0]) => parts[1].clone(),
                    _ => continue,
                };
                let cands: Vec<&FnDecl> = decls.iter().copied().filter(|d| d.name == *name).collect();
                if let [only] = cands.as_slice() {
                    resolved_callees.insert(site.id, only.span);
                }
            }
        }
        let r = analyze_module_with_types(&module, &HashMap::new(), &resolved_callees);
        (r, module)
    }

    fn span_of(module: &Module, name: &str) -> crate::diag::Span {
        module.items.iter().find_map(|i| match i {
            Item::Fn(fd) if fd.name == name => Some(fd.span),
            _ => None,
        }).expect("declared")
    }

    #[test]
    fn retention_a_storing_callee_keeps_its_parameter() {
        let (r, m) = summary();
        let sm = r.retention().expect("every body is readable: the summary holds");
        assert_eq!(sm.keeps(&span_of(&m, "keep"), "b"), Some(true));
    }

    #[test]
    fn retention_is_transitive_through_the_callee() {
        let (r, m) = summary();
        let sm = r.retention().unwrap();
        assert_eq!(sm.keeps(&span_of(&m, "read"), "b"), Some(false));
        assert_eq!(sm.keeps(&span_of(&m, "pass"), "b"), Some(false));
        assert_eq!(sm.keeps(&span_of(&m, "relay"), "b"), Some(true));
        assert_eq!(sm.keeps(&span_of(&m, "outer"), "b"), Some(true));
    }

    #[test]
    fn retention_a_binding_is_kept_only_when_its_callee_keeps_it() {
        let (r, _) = summary();
        assert!(!r.value_retained("pass", "b"));
        assert!(r.value_retained("outer", "b"));
    }

    #[test]
    fn retention_a_site_the_channel_does_not_name_keeps_everything() {
        let mut module = parse(SUMMARY).expect("parse");
        crate::number_exprs::number_exprs(&mut module);
        // No channel: every argument is a sink, as in V1.
        let r = analyze_module_with_types(&module, &HashMap::new(), &HashMap::new());
        assert!(r.value_retained("pass", "b"));
        assert!(r.value_retained("outer", "b"));
    }

    #[test]
    fn retention_a_binding_the_function_does_not_declare_gets_no_verdict() {
        let (r, _) = summary();
        // Nothing in `pass` declares such a name: it is "kept", not lent to.
        assert!(r.value_retained("pass", "not_a_binding"));
        assert!(r.value_retained("nowhere", "b"));
    }

    #[test]
    fn retention_an_unreadable_callee_or_parameter_keeps_everything() {
        let (r, m) = summary();
        let sm = r.retention().unwrap();
        let elsewhere = crate::diag::Span::new(usize::MAX, usize::MAX);
        assert_eq!(sm.keeps(&elsewhere, "b"), None);
        assert_eq!(sm.keeps(&span_of(&m, "read"), "no_such_param"), None);
        assert!(sm.keeps_arg(&elsewhere, None, 0));
        assert!(sm.keeps_arg(&span_of(&m, "read"), Some("no_such_param"), 0));
        assert!(!sm.keeps_arg(&span_of(&m, "read"), Some("b"), 0));
        assert!(!sm.keeps_arg(&span_of(&m, "read"), None, 0));
        assert!(sm.keeps_arg(&span_of(&m, "read"), None, 7));
    }

    #[test]
    fn retention_leaves_the_v1_set_as_it_was() {
        // V1 stays beside the precise answer.
        let r = analyze("module d488_test.v1\nfn take(b []u8) -> int => b.len()\nfn f(b []u8) -> int => take(b)\n");
        assert!(r.ident_escapes("f", "b"));
    }
}
