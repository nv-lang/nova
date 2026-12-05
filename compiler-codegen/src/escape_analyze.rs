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
    InterpStrPart, Item, LetDecl, MatchArmBody, Module, Pattern, Stmt, TypeDecl,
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
    /// retains that parameter (`RetentionSummary`). Read through
    /// `value_retained`: without a summary that falls back to the V1 set.
    value_retained_per_fn: HashMap<String, HashSet<String>>,
    /// D488: callee summary behind `value_retained_per_fn`; `None` = V1.
    retention: Option<RetentionSummary>,
    /// D488: `fn_id` -> the local types of that function (`TypeNames`).
    local_types_per_fn: HashMap<String, HashMap<String, String>>,
    /// D488: record field types of the module set (`TypeNames`).
    field_types: HashMap<String, HashMap<String, String>>,
}

/// D488: what each callee keeps, keyed by bare name over every declaration
/// carrying it: per declaration, its parameter names and the subset it may
/// keep past the call. `None` for a name = the callee keeps everything: an
/// external body, a constructor spelling, or a name the module set does not
/// declare. Least fixed point over the Nova bodies of the module set: a
/// parameter is retained when its value reaches a sink (return/throw,
/// closure or task capture, store into a field or element,
/// collection/record/tuple element, alias) or an argument of a callee that
/// retains the parameter it lands in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RetentionSummary {
    by_key: HashMap<CalleeKey, Option<Vec<KeptParams>>>,
}

/// Constructor spellings are upper-case in Nova (`Some(x)`, `Ok(x)`,
/// `Point(x)`): the value becomes part of a new object. No body to read, so
/// the name alone decides -- a constructor keeps its arguments.
fn is_constructor_name(name: &str) -> bool {
    name.chars().next().map_or(false, char::is_uppercase)
}

/// D488: identity of a callee -- its receiver type (a free function has none)
/// and its name. The receiver is what tells `StringBuilder @append(arr)` from
/// `Vec[T] @append(items)`: one bare name mixes every overload of every type,
/// and the strictest one would decide for all. `[]T` is `Vec[T]` here too.
pub type CalleeKey = (Option<String>, String);

/// D488: one declaration's parameters as the summary sees them: the names,
/// the type each one spells (to pick the overload an argument can reach), and
/// the names of those it may keep past the call.
pub type KeptParams = (Vec<String>, Vec<Option<String>>, HashSet<String>);

fn canonical_type_name(n: &str) -> &str {
    if n == "__array" { "Vec" } else { n }
}

/// The type name a `TypeRef` spells; only named types and `[]T` have one.
fn type_name_of(ty: &TypeRef) -> Option<String> {
    match ty {
        TypeRef::Named { path, .. } => path.last().map(|n| canonical_type_name(n).to_string()),
        TypeRef::Array(inner, _) => type_name_of(inner).map(|_| "Vec".to_string()),
        _ => None,
    }
}

/// D488: the type names a call site needs to key its callee: what the
/// checker resolved, plus the name-keyed local and field types for the
/// expressions the checker's channel does not carry (a plain local, `@`,
/// a field read).
pub struct TypeNames<'a> {
    resolved: &'a std::collections::HashMap<crate::ast::ExprId, crate::types::ResolvedType>,
    locals: &'a HashMap<String, String>,
    fields: &'a HashMap<String, HashMap<String, String>>,
}

impl<'a> TypeNames<'a> {
    /// The type name of an expression, or `None` when nothing here knows it.
    /// The checker comes first: it is the truth; the rest is the spelling.
    fn type_of(&self, e: &Expr) -> Option<String> {
        use crate::types::ResolvedType;
        fn peel(t: &ResolvedType) -> Option<String> {
            match t {
                ResolvedType::Readonly(inner) => peel(inner),
                ResolvedType::Named { name, .. } => Some(canonical_type_name(name).to_string()),
                _ => None,
            }
        }
        if let Some(n) = self.resolved.get(&e.id).and_then(|t| peel(t)) {
            return Some(n);
        }
        match &e.kind {
            ExprKind::Ident(n) => self.locals.get(n).cloned(),
            // `@` is a local of the function keyed by its own spelling.
            ExprKind::SelfAccess => self.locals.get("@").cloned(),
            ExprKind::Member { obj, name } => self
                .type_of(obj)
                .and_then(|t| self.fields.get(&t)?.get(name).cloned()),
            // A call whose callee spells the type it builds.
            ExprKind::Call { func, .. } => self.constructor_type(func),
            _ => None,
        }
    }

    /// The type a call builds when its callee spells it: `T.m(..)`,
    /// `T[X].m(..)`, `[]T.m(..)`, `x.m(..)` on a local of a known type.
    fn constructor_type(&self, func: &Expr) -> Option<String> {
        match &func.kind {
            ExprKind::Ident(n) if is_constructor_name(n) => Some(n.clone()),
            ExprKind::Path(parts) if parts.len() >= 2 && is_constructor_name(&parts[0]) => {
                Some(canonical_type_name(&parts[0]).to_string())
            }
            ExprKind::TurboFish { base, .. } => self.constructor_type(base),
            ExprKind::Member { obj, .. } => match &obj.kind {
                ExprKind::Ident(n) if is_constructor_name(n) => {
                    Some(canonical_type_name(n).to_string())
                }
                _ => self.type_of(obj),
            },
            _ => None,
        }
    }
}

/// D488: the key of a call's callee. `f(..)` and a one-segment `Path` are a
/// free function; `T.m(..)` / `T[X].m(..)` / `[]T.m(..)` carry their type in
/// the spelling; `obj.m(..)` takes the receiver type from `names` (`Unknown`
/// there = not resolved: every declaration of the name is consulted -- a
/// free function is never mixed with the methods that share its name).
/// A callee that is a value has no key: the caller keeps everything.
pub fn callee_key(func: &Expr, names: &TypeNames) -> Option<(Receiver, String)> {
    let recv = |ty: Option<String>| Receiver::from_resolved(ty);
    match &func.kind {
        ExprKind::Ident(n) => Some((Receiver::Free, n.clone())),
        ExprKind::Member { obj, name } => Some((recv(names.type_of(obj)), name.clone())),
        ExprKind::Path(parts) => match parts.as_slice() {
            [n] => Some((Receiver::Free, n.clone())),
            [ty, .., m] => Some((Receiver::Of(canonical_type_name(ty).to_string()), m.clone())),
            [] => None,
        },
        ExprKind::TurboFish { base, .. } => match &base.kind {
            ExprKind::Ident(n) if is_constructor_name(n) => Some((Receiver::Free, n.clone())),
            _ => callee_key(base, names),
        },
        _ => None,
    }
}

/// D488: whose method the callee is. A free function and a method of an
/// unresolved receiver are different things: `take(b)` must not read the
/// summary of every `@take` of the module set.
#[derive(Debug, Clone, PartialEq)]
pub enum Receiver {
    Free,
    Of(String),
    Unknown,
}

impl Receiver {
    fn from_resolved(ty: Option<String>) -> Self {
        match ty {
            Some(t) => Receiver::Of(t),
            None => Receiver::Unknown,
        }
    }

    /// The declarations of `name` this receiver may denote, in `by_key`
    /// order; `None` when the callee is not declared at all.
    fn decls<'s>(
        &self,
        by_key: &'s HashMap<CalleeKey, Option<Vec<KeptParams>>>,
        name: &str,
    ) -> Option<Vec<Option<&'s Vec<KeptParams>>>> {
        let keys: Vec<CalleeKey> = match self {
            Receiver::Free => vec![(None, name.to_string())],
            Receiver::Of(t) => vec![(Some(t.clone()), name.to_string())],
            Receiver::Unknown => by_key
                .keys()
                .filter(|(_, n)| n == name)
                .cloned()
                .collect(),
        };
        if keys.is_empty() {
            return None;
        }
        Some(keys.iter().map(|k| by_key.get(k).and_then(|d| d.as_ref())).collect())
    }
}

/// D488: name-keyed types of the locals of one function -- enough to key a
/// receiver, nothing more. A binding's type is its annotation, else the
/// type its initialiser spells (a constructor), else the type of the local
/// it aliases. `@` is a local named `@`. A later binding shadows an earlier
/// one of the same name; the emitter reads the map by name at the binding's
/// own scope, as it does for `EscapeResult` at large.
fn local_types(
    fd: &FnDecl,
    fields: &HashMap<String, HashMap<String, String>>,
) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    for p in &fd.params {
        if let Some(n) = type_name_of(&p.ty) {
            out.insert(p.name.clone(), n);
        }
    }
    if let Some(r) = &fd.receiver {
        out.insert("@".to_string(), canonical_type_name(&r.type_name).to_string());
    }
    let lets = collect_lets(fd);
    // Two rounds: an initialiser may name a binding met just before.
    for _ in 0..2 {
        let known = out.clone();
        let names = TypeNames {
            resolved: NO_RESOLVED_TYPES.get_or_init(HashMap::new),
            locals: &known,
            fields,
        };
        for d in &lets {
            let Pattern::Ident { name, .. } = &d.pattern else { continue };
            let ty = d.ty.as_ref().and_then(type_name_of).or_else(|| {
                match &d.value.kind {
                    ExprKind::Ident(n) => known.get(n).cloned(),
                    ExprKind::SelfAccess => known.get("@").cloned(),
                    ExprKind::Call { func, .. } => names.constructor_type(func),
                    _ => None,
                }
            });
            if let Some(ty) = ty {
                out.insert(name.clone(), ty);
            }
        }
    }
    out
}

/// Every `let` of a body, outermost first, as the emitter meets them.
fn collect_lets<'d>(fd: &'d FnDecl) -> Vec<&'d LetDecl> {
    fn block<'d>(b: &'d Block, out: &mut Vec<&'d LetDecl>) {
        for s in &b.stmts {
            match s {
                Stmt::Let(d) => {
                    out.push(d);
                    expr(&d.value, out);
                }
                Stmt::Expr(e) => expr(e, out),
                Stmt::Assign { target, value, .. } => {
                    expr(target, out);
                    expr(value, out);
                }
                Stmt::Return { value: Some(e), .. } | Stmt::Throw { value: e, .. } => expr(e, out),
                Stmt::Defer { body, .. } => expr(body, out),
                Stmt::ConsumeScope { init, body, .. } => {
                    expr(init, out);
                    block(body, out);
                }
                _ => {}
            }
        }
        if let Some(t) = &b.trailing {
            expr(t, out);
        }
    }
    fn expr<'d>(e: &'d Expr, out: &mut Vec<&'d LetDecl>) {
        match &e.kind {
            ExprKind::Block(b) => block(b, out),
            ExprKind::If { cond, then, else_ } | ExprKind::IfLet { scrutinee: cond, then, else_, .. } => {
                expr(cond, out);
                block(then, out);
                if let Some(eb) = else_ {
                    match eb {
                        ElseBranch::Block(b) => block(b, out),
                        ElseBranch::If(e2) => expr(e2, out),
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                expr(scrutinee, out);
                for arm in arms {
                    match &arm.body {
                        MatchArmBody::Expr(e2) => expr(e2, out),
                        MatchArmBody::Block(b) => block(b, out),
                    }
                }
            }
            ExprKind::While { cond, body, .. } | ExprKind::WhileLet { scrutinee: cond, body, .. } => {
                expr(cond, out);
                block(body, out);
            }
            ExprKind::Loop { body, .. } => block(body, out),
            ExprKind::For { iter, body, .. } | ExprKind::ParallelFor { iter, body, .. } => {
                expr(iter, out);
                block(body, out);
            }
            ExprKind::Call { func, args, .. } => {
                expr(func, out);
                for a in args {
                    expr(a.expr(), out);
                }
            }
            ExprKind::Member { obj, .. } | ExprKind::Unary { operand: obj, .. } => expr(obj, out),
            ExprKind::Index { obj, index } => {
                expr(obj, out);
                expr(index, out);
            }
            ExprKind::Binary { left, right, .. } => {
                expr(left, out);
                expr(right, out);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    match &fd.body {
        FnBody::Block(b) => block(b, &mut out),
        FnBody::Expr(e) => expr(e, &mut out),
        FnBody::External => {}
    }
    out
}

/// `type X { f T, .. }` of the module set: type name -> field name -> type name.
fn field_types(module: &Module) -> HashMap<String, HashMap<String, String>> {
    fn take(items: &[Item], out: &mut HashMap<String, HashMap<String, String>>) {
        for item in items {
            if let Item::Type(td) = item {
                if let TypeDeclKind::Record(fields) = &td.kind {
                    let entry = out.entry(canonical_type_name(&td.name).to_string()).or_default();
                    for f in fields {
                        if let Some(n) = type_name_of(&f.ty) {
                            entry.insert(f.name.clone(), n);
                        }
                    }
                }
            }
        }
    }
    let mut out = HashMap::new();
    take(&module.items, &mut out);
    for pf in &module.peer_files {
        take(&pf.items_here, &mut out);
    }
    out
}

impl RetentionSummary {
    /// Does a call of `func` keep the argument `arg` (positional index
    /// `pos` in the argument list)? Unknown callee, constructor, external,
    /// and a parameter that no declaration of the callee has (or only some
    /// of them have): `true`. A named argument is matched by its name.
    pub fn arg_retained(
        &self,
        func: &Expr,
        arg: &CallArg,
        pos: usize,
        arg_ty: Option<&str>,
        names: &TypeNames,
    ) -> bool {
        self.arg_retained_for(func, arg, pos, arg_ty, None, names)
    }

    /// `arg_retained` with the receiver given by the caller: the emitter knows
    /// the C type of a local at the point it emits, which is the truth inside
    /// a closure too -- the name-keyed map of the enclosing function is not.
    pub fn arg_retained_for(
        &self,
        func: &Expr,
        arg: &CallArg,
        pos: usize,
        arg_ty: Option<&str>,
        receiver: Option<Receiver>,
        names: &TypeNames,
    ) -> bool {
        let Some((recv, name)) = callee_key(func, names) else { return true };
        let recv = receiver.unwrap_or(recv);
        if is_constructor_name(&name) {
            return true;
        }
        let arg_ty = arg_ty.map(str::to_string).or_else(|| names.type_of(arg.expr()));
        // The declarations this callee may denote; an unresolved receiver
        // widens to every method of the name, never to a free function.
        let Some(found) = recv.decls(&self.by_key, &name) else { return true };
        if found.iter().any(|c| c.is_none()) {
            return true;
        }
        let all: Vec<&KeptParams> = found.into_iter().flatten().flat_map(|l| l.iter()).collect();
        if all.is_empty() {
            return true;
        }
        // The parameter this argument lands in, per declaration that has one.
        fn param<'p>(
            names: &'p [String],
            types: &'p [Option<String>],
            wanted: Option<&str>,
            pos: usize,
        ) -> Option<(usize, Option<&'p Option<String>>)> {
            match wanted {
                Some(w) => names.iter().position(|p| p == w).map(|i| (i, types.get(i))),
                None => types.get(pos).map(|t| (pos, Some(t))),
            }
        }
        let wanted = arg.arg_name();
        // The overload is picked by the argument's type where it is known:
        // `append(arr []u8)` is not decided by `append(x int)`. A declaration
        // whose parameter has another type leaves the contest; none spelling
        // a type at all (or an unknown argument type) keeps every one in.
        let typed: Vec<&KeptParams> = all
            .iter()
            .filter(|(names, types, _)| {
                matches!(
                    param(names, types, wanted, pos),
                    Some((_, Some(Some(t)))) if arg_ty.as_deref() == Some(t.as_str())
                )
            })
            .copied()
            .collect();
        let cands: Vec<&KeptParams> = if arg_ty.is_some() && !typed.is_empty() { typed } else { all };
        cands.iter().any(|(names, _, retained)| {
            match arg.arg_name() {
                Some(wanted) => match names.iter().position(|p| p == wanted) {
                    None => true,
                    Some(_) => retained.contains(wanted),
                },
                None => match names.get(pos) {
                    None => true,
                    Some(p) => retained.contains(p),
                },
            }
        })
    }

    /// D488: may a call of `callee` keep its parameter `param`? `None` when
    /// the callee is not a readable Nova declaration of the module set (an
    /// external body, a constructor, a name nothing declares) or has no such
    /// parameter: then it keeps everything.
    pub fn keeps(&self, callee: &CalleeKey, param: &str) -> Option<bool> {
        let decls = self.by_key.get(callee)?.as_ref()?;
        if decls.is_empty() {
            return None;
        }
        decls.iter().all(|(names, _, _)| names.iter().any(|p| p == param)).then(|| {
            decls.iter().any(|(_, _, retained)| retained.contains(param))
        })
    }
}

static EMPTY_LOCAL_TYPES: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
static NO_RESOLVED_TYPES: std::sync::OnceLock<
    std::collections::HashMap<crate::ast::ExprId, crate::types::ResolvedType>,
> = std::sync::OnceLock::new();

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
            Some(_) => self
                .value_retained_per_fn
                .get(fn_id)
                .map_or(false, |s| s.contains(local_name)),
            None => self.ident_escapes(fn_id, local_name),
        }
    }

    /// D488: the retention summary for call-site queries (`arg_retained`);
    /// `None` when the analysis fell back to V1 (every argument is a sink).
    pub fn retention(&self) -> Option<&RetentionSummary> {
        self.retention.as_ref()
    }

    /// D488: the type names of the function `fn_id` (its locals, by name)
    /// for `arg_retained`; a body the analysis did not key (a closure) gets
    /// an empty map -- then an unresolved receiver keeps everything.
    pub fn type_names<'r>(
        &'r self,
        fn_id: Option<&str>,
        resolved: &'r std::collections::HashMap<crate::ast::ExprId, crate::types::ResolvedType>,
    ) -> TypeNames<'r> {
        TypeNames {
            resolved,
            locals: fn_id.and_then(|f| self.local_types_per_fn.get(f)).unwrap_or_else(|| EMPTY_LOCAL_TYPES.get_or_init(HashMap::new)),
            fields: &self.field_types,
        }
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
    analyze_module_with_types(module, &std::collections::HashMap::new())
}

/// Escape analysis WITH channel 196. A binding's source type comes from the
/// checker (`resolved_types[expr.id]`), not from the syntactic shape of the
/// right-hand side -- #450: five of six RHS forms were invisible to the
/// shape rules and produced dangling stack pointers.
pub fn analyze_module_with_types(
    module: &Module,
    resolved_types: &std::collections::HashMap<
        crate::ast::ExprId,
        crate::types::ResolvedType,
    >,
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
    result.field_types = field_types(module);
    let summary = retention_summary(&decls, &result.field_types);
    if let Some(sm) = &summary {
        for fd in &decls {
            if !matches!(fd.body, FnBody::Block(_) | FnBody::Expr(_)) {
                continue;
            }
            let locals = local_types(fd, &result.field_types);
            let names = TypeNames { resolved: resolved_types, locals: &locals, fields: &result.field_types };
            let mut retained = HashSet::new();
            let sink = |f: &Expr, a: &CallArg, pos: usize| sm.arg_retained(f, a, pos, None, &names);
            match &fd.body {
                FnBody::Block(b) => ie_block(b, /*tail_esc=*/ true, &mut retained, &sink),
                FnBody::Expr(e) => ie_expr(e, /*esc=*/ true, &mut retained, &sink),
                FnBody::External => {}
            }
            result.local_types_per_fn.insert(fn_id(fd), locals);
            if !retained.is_empty() {
                result.value_retained_per_fn.insert(fn_id(fd), retained);
            }
        }
    }
    result.retention = summary;
    result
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

/// D488: the least fixed point of «a parameter is retained when its value
/// reaches a sink or an argument of a callee retaining that parameter».
/// Starts from «no callee retains anything» and grows; the result is the
/// least solution, so an unknown sink anywhere would UNDER-approximate --
/// which is why every name without a readable Nova body keeps everything,
/// and a run that does not settle keeps everything everywhere (`None`).
fn retention_summary(decls: &[&FnDecl], fields: &HashMap<String, HashMap<String, String>>) -> Option<RetentionSummary> {
    let readable = |fd: &FnDecl| {
        matches!(fd.body, FnBody::Block(_) | FnBody::Expr(_)) && !is_constructor_name(&fd.name)
    };
    let key_of = |fd: &FnDecl| -> CalleeKey {
        (fd.receiver.as_ref().map(|r| canonical_type_name(&r.type_name).to_string()), fd.name.clone())
    };
    // The summary of one state: per key, every declaration of that key in
    // `decls` order; `None` when one of them has no readable body.
    let summarize = |kept: &HashMap<*const FnDecl, HashSet<String>>| -> HashMap<CalleeKey, Option<Vec<KeptParams>>> {
        let mut m = HashMap::new();
        for fd in decls {
            let entry = m.entry(key_of(fd)).or_insert(Some(Vec::new()));
            if !readable(fd) {
                *entry = None;
            } else if let Some(Some(list)) = m.get_mut(&key_of(fd)) {
                let params = fd.params.iter().map(|p| p.name.clone()).collect();
                let types = fd.params.iter().map(|p| type_name_of(&p.ty)).collect();
                let retained = kept.get(&(*fd as *const FnDecl)).cloned().unwrap_or_default();
                list.push((params, types, retained));
            }
        }
        m
    };
    let locals: Vec<HashMap<String, String>> = decls.iter().map(|fd| local_types(fd, fields)).collect();
    // Per readable declaration (by identity): the parameters it keeps.
    let mut kept: HashMap<*const FnDecl, HashSet<String>> = HashMap::new();
    for _ in 0..64 {
        let sm = RetentionSummary { by_key: summarize(&kept) };
        let mut next: HashMap<*const FnDecl, HashSet<String>> = HashMap::new();
        for (fd, fd_locals) in decls.iter().zip(&locals).filter(|(fd, _)| readable(fd)) {
            let names = TypeNames {
                resolved: NO_RESOLVED_TYPES.get_or_init(HashMap::new),
                locals: fd_locals,
                fields,
            };
            let mut out = HashSet::new();
            let sink = |f: &Expr, a: &CallArg, pos: usize| sm.arg_retained(f, a, pos, None, &names);
            match &fd.body {
                FnBody::Block(b) => ie_block(b, /*tail_esc=*/ true, &mut out, &sink),
                FnBody::Expr(e) => ie_expr(e, /*esc=*/ true, &mut out, &sink),
                FnBody::External => {}
            }
            let params: HashSet<String> = out.into_iter()
                .filter(|n| fd.params.iter().any(|p| &p.name == n))
                .collect();
            if !params.is_empty() {
                next.insert(*fd as *const FnDecl, params);
            }
        }
        if next == kept {
            return Some(RetentionSummary { by_key: summarize(&kept) });
        }
        kept = next;
    }
    None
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
    let mut ctx = EscapeCtx {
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
    let escaped = collect_escaped_idents(fd);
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
/// callee. `(func, arg, positional index)`; `true` = the callee may keep the
/// value past the call. The V1 walker passes `|_, _, _| true` (any argument
/// is a sink); the retention analysis passes the per-callee summary.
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
        Stmt::Return { value: Some(e), .. } => ie_expr(e, true, out, sink),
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
        Stmt::Const(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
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
        ExprKind::IfLet { scrutinee, then, else_, .. } => {
            ie_mark_all(scrutinee, out);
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
        ExprKind::WhileLet { scrutinee, body, .. } => {
            ie_mark_all(scrutinee, out);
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
            Stmt::Return { value: Some(e), .. } => ie_mark_all(e, out),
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
                ie_expr(a.expr(), sink(func, a, pos), out, sink);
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
        ExprKind::IfLet { scrutinee, then, else_, .. } => {
            ie_expr(scrutinee, false, out, sink);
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
        ExprKind::WhileLet { scrutinee, body, .. } => {
            ie_expr(scrutinee, false, out, sink);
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
    /// Key: binding name; value: primitive type name (e.g. "int", "f64").
    primitive_locals: HashMap<String, String>,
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

    /// True if `name` is currently bound to a primitive-scalar local.
    fn lookup_primitive_local(&self, name: &str) -> Option<&str> {
        for s in self.scopes.iter().rev() {
            if let Some(tname) = s.primitive_locals.get(name) {
                return Some(tname.as_str());
            }
        }
        None
    }

    fn register_primitive_local(&mut self, binding: &str, type_name: &str) {
        if let Some(top) = self.scopes.last_mut() {
            top.primitive_locals.insert(binding.to_string(), type_name.to_string());
        }
    }

    /// Mark `name` as promoted (escape detected).
    /// Accepts both value-record locals AND primitive-scalar locals.
    fn mark_promoted(&mut self, name: &str) {
        if self.lookup_value_record_local(name).is_some()
            || self.lookup_primitive_local(name).is_some()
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
                // Side-effects in RHS — walk first (not return position).
                self.walk_expr(&decl.value);
                // Register binding if it's a simple Ident pattern AND type
                // resolves to a value-record.
                if let Pattern::Ident { name, .. } = &decl.pattern {
                    let resolved = decl.ty.as_ref()
                        .and_then(|t| self.resolve_value_record_type(t))
                        .or_else(|| self.infer_value_record_from_expr(&decl.value));
                    if let Some(type_name) = resolved {
                        self.register_value_record_local(name, &type_name);
                    } else if let Some(prim_name) = decl.ty.as_ref().and_then(|t| {
                        if let TypeRef::Named { path, .. } = t {
                            path.last().and_then(|n| {
                                if is_primitive_for_escape(n) { Some(n.clone()) } else { None }
                            })
                        } else { None }
                    }) {
                        self.register_primitive_local(name, &prim_name);
                    }
                }
            }
            Stmt::Return { value: Some(e), .. } => {
                self.walk_expr_in_return(e);
            }
            Stmt::Return { value: None, .. } => {}
            Stmt::Throw { value, .. } => {
                // Thrown values escape (caller catches). Conservative:
                // treat as return-position.
                self.walk_expr_in_return(value);
            }
            Stmt::Assign { target, value, .. } => {
                // V1 escape sink: `obj.field = &v` — heap-field store.
                // Detect target = Member { .. } (any depth) AND value
                // contains `&local`.
                let target_is_heap_field = expr_is_member_chain(target);
                self.walk_expr(target);
                if target_is_heap_field {
                    self.walk_expr_in_escape(value);
                } else {
                    self.walk_expr(value);
                }
            }
            Stmt::Expr(e) => self.walk_expr(e),
            Stmt::Const(_) => {}
            Stmt::Break(_) | Stmt::Continue(_) => {}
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
                for e in rhs { self.walk_expr(e); }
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
            ExprKind::IfLet { scrutinee, then, else_, .. } => {
                self.walk_expr(scrutinee);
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
            ExprKind::WhileLet { scrutinee, body, .. } => {
                self.walk_expr(scrutinee);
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
            ExprKind::IfLet { scrutinee, then, else_, .. } => {
                self.walk_expr(scrutinee);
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

/// True if `e` is a member-access chain rooted at an Ident or self —
/// `obj.field`, `obj.field.sub`, `arr[i].field`, etc. Used to recognize
/// heap-field store sinks for `obj.field = &v`.
fn expr_is_member_chain(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Member { .. } | ExprKind::Index { .. })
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
        Stmt::Const(_) | Stmt::Break(_) | Stmt::Continue(_) => false,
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
        ExprKind::IfLet { scrutinee, then, else_, .. } => {
            sret_expr_builds(scrutinee)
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
        ExprKind::WhileLet { scrutinee, body, .. } => {
            sret_expr_builds(scrutinee) || sret_block_builds(body)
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
    use crate::parser::parse;

    fn analyze(src: &str) -> EscapeResult {
        let module = parse(src).expect("parse");
        analyze_module(&module)
    }

    #[test]
    fn empty_module_no_promotions() {
        let r = analyze("module plan127_test.empty");
        assert!(!r.has_any_promoted());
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

    // D488: the per-callee retention summary. `Some(false)` -- the callee keeps
    // nothing it is given; `Some(true)` -- it keeps that parameter; `None` --
    // nothing readable to tell, so it keeps everything.
    const RETENTION: &str = r#"
module d488_test.retention
type Sink { mut kept ro []u8 }
fn take(b []u8) -> int => b.len()
fn Sink mut @keep(b []u8) -> () { @kept = b }
fn Sink @take(b []u8) -> () { @kept = b }
fn []u8 @append(items []u8) -> int => take(items)
fn Vec[T] @append(items []T) -> int => 0
fn Sink mut @append(x int) -> () { @kept = "" }
fn inner(mut s Sink, b []u8) -> () { s.keep(b) }
fn outer(mut s Sink, b []u8) -> () { inner(s, b) }
fn read1(b []u8) -> int => take(b)
fn read2(b []u8) -> int => read1(b)
fn main() Io -> () {}
"#;

    fn retention() -> EscapeResult {
        analyze(RETENTION)
    }

    #[test]
    fn retention_a_storing_callee_keeps_its_parameter() {
        let r = retention();
        let sm = r.retention().expect("every body is readable: the summary holds");
        assert_eq!(sm.keeps(&(Some("Sink".to_string()), "keep".to_string()), "b"), Some(true));
    }

    #[test]
    fn retention_the_receiver_tells_the_overloads_apart() {
        let r = retention();
        let sm = r.retention().unwrap();
        // `[]u8` is `Vec[u8]`: both declarations answer under one key.
        assert_eq!(sm.keeps(&(Some("Vec".to_string()), "append".to_string()), "items"), Some(false));
        assert_eq!(sm.keeps(&(Some("Vec".to_string()), "append".to_string()), "other"), None);
        assert_eq!(sm.keeps(&(Some("Sink".to_string()), "append".to_string()), "x"), Some(false));
    }

    #[test]
    fn retention_a_free_function_is_not_its_namesake_method() {
        let r = retention();
        let sm = r.retention().unwrap();
        assert_eq!(sm.keeps(&(None, "take".to_string()), "b"), Some(false));
        assert_eq!(sm.keeps(&(Some("Sink".to_string()), "take".to_string()), "b"), Some(true));
    }

    #[test]
    fn retention_is_transitive_through_the_callee() {
        let r = retention();
        let sm = r.retention().unwrap();
        assert_eq!(sm.keeps(&(None, "inner".to_string()), "b"), Some(true));
        assert_eq!(sm.keeps(&(None, "outer".to_string()), "b"), Some(true));
        assert_eq!(sm.keeps(&(None, "read2".to_string()), "b"), Some(false));
    }

    #[test]
    fn retention_an_undeclared_callee_keeps_everything() {
        let r = retention();
        let sm = r.retention().unwrap();
        assert_eq!(sm.keeps(&(None, "nowhere_declared".to_string()), "x"), None);
        assert_eq!(sm.keeps(&(None, "Some".to_string()), "x"), None);
    }

    #[test]
    fn retention_a_binding_is_kept_only_when_its_callee_keeps_it() {
        let r = retention();
        assert!(!r.value_retained("read1", "b"), "an argument of a reading callee stays in the frame");
        assert!(r.value_retained("outer", "b"), "a callee that keeps it takes it out of the frame");
    }

    #[test]
    fn retention_leaves_the_v1_set_as_it_was() {
        // V1 stays beside the precise answer: any argument is a sink there.
        let r = analyze("module d488_test.v1\nfn take(b []u8) -> int => b.len()\nfn f(b []u8) -> int => take(b)\n");
        assert!(r.ident_escapes("f", "b"));
        assert!(!r.value_retained("f", "b"));
    }
}
