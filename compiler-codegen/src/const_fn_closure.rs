//! Plan 114.4.4.4 V4.3: closure-returning const fn specialization.
//!
//! Allows pattern:
//! ```nova
//! fn make_adder(const n int) -> const fn(int) -> int =>
//!     |x| x + n   // captures const param n
//!
//! ro adder5 = make_adder(5)   // ⇒ Ident("make_adder__closure_0")
//! adder5(3) == 8              // calls specialized fn (x int) -> int { x + 5 }
//! ```
//!
//! Strategy:
//! - Detect fully-const fn whose body is a single closure literal
//!   (`FnBody::Expr(Lambda | ClosureLight | ClosureFull)`).
//! - At each Call site `host_fn(LITERAL_ARGS)`:
//!   - Generate specialized top-level fn `<host>__closure_<idx>` где
//!     params = closure params (типы выведены из closure annotation OR
//!     host fn's declared return-type `fn(P1,..) -> R`), body =
//!     closure body с host's const params substituted с literal values,
//!     return type = host's return-type's return (or closure's explicit).
//!   - Memoize per (host_fn_name, const_args) — identical calls reuse.
//!   - Replace Call expression с `Ident(spec_name)` — Nova treats bare
//!     fn name as fn pointer (см. tests basics/functions.nv).
//!
//! Pipeline placement: внутри `rewrite_const_fn_calls` ДО main walker
//! (так что walker не пытается evaluate'ить эти Calls через
//! eval_call, которое не умеет closure ConstValue).
//!
//! V1 limitations:
//! - Closure body validated по обычным const fn body rules (с
//!   расширенным param scope: host const params + closure params).
//!   Это значит body может: literal-арифметика, control flow,
//!   calls to other const fns, intrinsics. Не может: side effects,
//!   spawn/handler/defer/throw.
//! - Closure return type выводится из host fn's `-> fn(...) -> R`
//!   declaration. Если host fn declared без `fn(..)` return type —
//!   reject с `E_CONST_FN_CLOSURE_NO_RET_TYPE`.
//! - Generic closure-returning const fn — V2 followup
//!   `[M-114.4.4-closure-generic]`.
//! - First-class use of closure-returning fn name (`ro f = make_adder`)
//!   rejected: value per-call-different, нет single trampoline. Friendly
//!   error `E_CONST_FN_CLOSURE_FIRST_CLASS`.

use std::collections::HashMap;

use crate::ast::{
    ArrayElem, Block, CallArg, ClosureBody, ElseBranch, Expr, ExprKind, FnBody, FnDecl, Item,
    LambdaParam, MapElem, MatchArmBody, Module, Param, Stmt, Trailing, TypeRef,
};
use crate::const_fn_eval::{ConstValue, try_literal_to_value};
use crate::diag::{Diagnostic, Span};

pub fn specialize_closure_returning_const_fns(module: &mut Module) -> Vec<Diagnostic> {
    let mut errors: Vec<Diagnostic> = Vec::new();

    // Step 1 — collect closure-returning fully-const fns.
    // Plan 114.4.4 V4.4 Ф.2 [M-114.4.4-closure-captures-outer]: also accept
    // Block body where stmts = all `Stmt::Const` decls + trailing = closure
    // literal. Captured outer const decls evaluated при специализации с
    // host const params substituted, results merged в subst map для closure
    // body.
    let mut closure_fns: HashMap<String, FnDecl> = HashMap::new();
    for item in &module.items {
        if let Item::Fn(fd) = item {
            let all_const = !fd.params.is_empty() && fd.params.iter().all(|p| p.is_const);
            let is_fully = (all_const || fd.params.is_empty()) && fd.return_is_const;
            if !is_fully { continue; }
            if has_closure_returning_body(&fd.body) {
                closure_fns.insert(fd.name.clone(), fd.clone());
            }
        }
    }
    if closure_fns.is_empty() {
        return errors;
    }

    // Plan 114.4.4 V4.6 M3 [M-114.4.4-closure-generic-hof-inference]: pre-pass
    // — auto-add TurboFish к bare Calls of generic closure-returning fns в
    // HOF context. Walks module mutably; at each Call(callee, args), checks
    // если arg is `Call(generic_closure_fn, [], None)` без TurboFish и
    // enclosing callee's expected param type — Func. Infers T via unification
    // и wraps generic_closure_fn в TurboFish так existing rewriter handles
    // remaining work.
    let fn_signatures = crate::const_fn_trampoline::build_fn_signature_registry_pub(module);
    let generic_closure_fns: std::collections::HashSet<String> = closure_fns
        .iter()
        .filter(|(_, fd)| !fd.generics.is_empty())
        .map(|(n, _)| n.clone())
        .collect();
    if !generic_closure_fns.is_empty() {
        let mut hof_ctx = GenericClosureHofCtx {
            closure_fns: &closure_fns,
            generic_closure_fns: &generic_closure_fns,
            fn_signatures: &fn_signatures,
            errors: &mut errors,
        };
        for item in &mut module.items {
            hof_ctx.visit_item_mut(item);
        }
        for pf in &mut module.peer_files {
            for item in &mut pf.items_here {
                hof_ctx.visit_item_mut(item);
            }
        }
    }

    // Step 2 — walk module, rewrite Call sites + collect specs.
    // Plan 114.4.4 V4.5 Ф.4 + V4.6 M4: spec value = (spec_name, original_type_args
    // as Vec<TypeRef>) — TypeRefs retained для composite type substitution.
    let mut specs: HashMap<(String, Vec<ConstValue>, Vec<String>), (String, Vec<TypeRef>)> = HashMap::new();
    let mut spec_counter: usize = 0;
    for item in &mut module.items {
        rewrite_item(item, &closure_fns, &mut specs, &mut spec_counter, &mut errors);
    }
    for pf in &mut module.peer_files {
        for item in &mut pf.items_here {
            rewrite_item(item, &closure_fns, &mut specs, &mut spec_counter, &mut errors);
        }
    }

    // Step 3 — generate specialized FnDecls.
    let mut sorted_specs: Vec<((&String, &Vec<ConstValue>, &Vec<String>), &(String, Vec<TypeRef>))> = specs
        .iter()
        .map(|((n, a, ta), s)| ((n, a, ta), s))
        .collect();
    sorted_specs.sort_by(|a, b| a.1.0.cmp(&b.1.0));
    let mut specialized_items: Vec<Item> = Vec::new();
    for ((host_name, const_args, _type_mangle), (spec_name, type_args)) in sorted_specs {
        let host = &closure_fns[host_name];
        match generate_closure_spec(host, const_args, type_args, spec_name) {
            Ok(fd) => specialized_items.push(Item::Fn(fd)),
            Err(d) => errors.push(d),
        }
    }
    module.items.extend(specialized_items);

    // Step 4 — detect leftover bare-Ident references к closure-returning
    // fn names → friendly error (V1 не supports first-class use).
    let closure_names: std::collections::HashSet<String> = closure_fns.keys().cloned().collect();
    {
        let mut ctx = FirstClassRejectCtx {
            closure_fns: &closure_names,
            errors: &mut errors,
        };
        for item in &module.items {
            ctx.visit_item(item);
        }
        for pf in &module.peer_files {
            for item in &pf.items_here {
                ctx.visit_item(item);
            }
        }
    }

    errors
}

// =========================================================================
// Plan 114.4.4 V4.6 M3 — HOF inference pre-pass для generic closure-returning
// const fns без TurboFish at call site.
// =========================================================================

struct GenericClosureHofCtx<'a> {
    closure_fns: &'a HashMap<String, FnDecl>,
    generic_closure_fns: &'a std::collections::HashSet<String>,
    fn_signatures: &'a HashMap<String, Vec<TypeRef>>,
    errors: &'a mut Vec<Diagnostic>,
}

impl<'a> GenericClosureHofCtx<'a> {
    fn visit_item_mut(&mut self, item: &mut Item) {
        match item {
            Item::Fn(fd) => {
                let all_const = !fd.params.is_empty() && fd.params.iter().all(|p| p.is_const);
                let is_fully = (all_const || fd.params.is_empty()) && fd.return_is_const;
                if is_fully { return; }
                for p in &mut fd.params {
                    if let Some(def) = &mut p.default { self.visit_expr_mut(def); }
                }
                match &mut fd.body {
                    FnBody::Expr(e) => self.visit_expr_mut(e),
                    FnBody::Block(b) => self.visit_block_mut(b),
                    FnBody::External => {}
                }
            }
            Item::Const(c) => self.visit_expr_mut(&mut c.value),
            Item::Let(l) => self.visit_expr_mut(&mut l.value),
            Item::Test(t) => self.visit_block_mut(&mut t.body),
            Item::Bench(b) => {
                for s in &mut b.setup { self.visit_stmt_mut(s); }
                self.visit_block_mut(&mut b.measure_body);
                for s in &mut b.teardown { self.visit_stmt_mut(s); }
            }
            Item::Type(_) | Item::Lemma(_) => {}
        }
    }
    fn visit_block_mut(&mut self, b: &mut Block) {
        for s in &mut b.stmts { self.visit_stmt_mut(s); }
        if let Some(t) = &mut b.trailing { self.visit_expr_mut(t); }
    }
    fn visit_stmt_mut(&mut self, s: &mut Stmt) {
        match s {
            Stmt::Let(d) => self.visit_expr_mut(&mut d.value),
            Stmt::Const(d) => self.visit_expr_mut(&mut d.value),
            Stmt::Expr(e) => self.visit_expr_mut(e),
            Stmt::Assign { target, value, .. } => {
                self.visit_expr_mut(target);
                self.visit_expr_mut(value);
            }
            Stmt::Return { value: Some(v), .. } | Stmt::Break { value: Some(v), .. } => self.visit_expr_mut(v),
            Stmt::Throw { value, .. } => self.visit_expr_mut(value),
            Stmt::Defer { body, .. } => {
                self.visit_expr_mut(body);
            }
            Stmt::ConsumeScope { init, body, .. } => {
                self.visit_expr_mut(init);
                self.visit_block_mut(body);
            }
            Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => {
                self.visit_expr_mut(expr);
            }
            _ => {}
        }
    }
    fn visit_expr_mut(&mut self, e: &mut Expr) {
        // For Call: check each arg position для bare generic-closure call.
        if let ExprKind::Call { func, args, trailing } = &mut e.kind {
            // Extract callee name (только bare Ident form для HOF).
            let callee_name: Option<String> = match &func.kind {
                ExprKind::Ident(n) => Some(n.clone()),
                _ => None,
            };
            let expected_types: Option<Vec<TypeRef>> = callee_name
                .as_ref()
                .and_then(|n| self.fn_signatures.get(n).cloned());
            if !matches!(&func.kind, ExprKind::Ident(_)) {
                self.visit_expr_mut(func);
            }
            for (idx, a) in args.iter_mut().enumerate() {
                match a {
                    CallArg::Item(x) | CallArg::Spread(x) => {
                        if let Some(et) = &expected_types {
                            if let Some(expected) = et.get(idx) {
                                self.try_add_turbofish(x, expected);
                            }
                        }
                        self.visit_expr_mut(x);
                    }
                    CallArg::Named { value, .. } => self.visit_expr_mut(value),
                }
            }
            if let Some(t) = trailing {
                match t {
                    Trailing::Block(b) => self.visit_block_mut(b),
                    Trailing::Fn(sb) => match &mut sb.body {
                        FnBody::Expr(e) => self.visit_expr_mut(e),
                        FnBody::Block(b) => self.visit_block_mut(b),
                        FnBody::External => {}
                    },
                    Trailing::LegacyBlockWithParams(tb) => self.visit_block_mut(&mut tb.body),
                }
            }
            return;
        }
        // Other expr kinds — recurse children.
        match &mut e.kind {
            ExprKind::Unary { operand, .. } => self.visit_expr_mut(operand),
            ExprKind::Binary { left, right, .. } => {
                self.visit_expr_mut(left); self.visit_expr_mut(right);
            }
            ExprKind::As(x, _) | ExprKind::Is(x, _) => self.visit_expr_mut(x),
            ExprKind::Try(x) | ExprKind::Bang(x) => self.visit_expr_mut(x),
            ExprKind::Coalesce(a, b) => { self.visit_expr_mut(a); self.visit_expr_mut(b); }
            ExprKind::Member { obj, .. } => self.visit_expr_mut(obj),
            ExprKind::Index { obj, index } => {
                self.visit_expr_mut(obj);
                self.visit_expr_mut(index);
            }
            ExprKind::TurboFish { base, .. } => self.visit_expr_mut(base),
            ExprKind::TupleLit(items) => for x in items { self.visit_expr_mut(x); },
            ExprKind::ArrayLit(elems) => for el in elems {
                match el { ArrayElem::Item(x) | ArrayElem::Spread(x) => self.visit_expr_mut(x), }
            },
            ExprKind::If { cond, then, else_ } => {
                self.visit_expr_mut(cond);
                self.visit_block_mut(then);
                if let Some(eb) = else_ {
                    match eb {
                        ElseBranch::Block(b) => self.visit_block_mut(b),
                        ElseBranch::If(ie) => self.visit_expr_mut(ie),
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.visit_expr_mut(scrutinee);
                for arm in arms {
                    if let Some(g) = &mut arm.guard { self.visit_expr_mut(g); }
                    match &mut arm.body {
                        MatchArmBody::Expr(e) => self.visit_expr_mut(e),
                        MatchArmBody::Block(b) => self.visit_block_mut(b),
                    }
                }
            }
            ExprKind::For { iter, body, .. } => {
                self.visit_expr_mut(iter);
                self.visit_block_mut(body);
            }
            ExprKind::While { cond, body, .. } => {
                self.visit_expr_mut(cond);
                self.visit_block_mut(body);
            }
            ExprKind::Loop { body, .. } => self.visit_block_mut(body),
            ExprKind::Block(b) => self.visit_block_mut(b),
            _ => {}
        }
    }
    /// If `arg` is `Call(Ident(generic_closure_fn), [], None)` without TurboFish
    /// AND expected_type is Func — infer T from host's return-type and wrap
    /// Ident в TurboFish. Existing rewriter then handles spec gen + Call→Ident.
    fn try_add_turbofish(&mut self, arg: &mut Expr, expected_type: &TypeRef) {
        let ExprKind::Call { func, args, trailing } = &mut arg.kind else { return };
        if !args.is_empty() { return; } // V1: only no-const-arg generic.
        if trailing.is_some() { return; }
        let ExprKind::Ident(name) = &func.kind else { return };
        if !self.generic_closure_fns.contains(name) { return; }
        let Some(host) = self.closure_fns.get(name) else { return };
        let expected = expected_type.strip_readonly();
        let TypeRef::Func { params: expected_params, return_type: expected_ret, .. } = expected
        else {
            return;
        };
        // Host's return type должно быть `const fn(T1,..) -> R` — match его
        // против expected Func type. Strip readonly + Func unwrap.
        let Some(host_ret) = &host.return_type else { return };
        let host_ret_stripped = host_ret.strip_readonly();
        let TypeRef::Func { params: host_ret_params, return_type: host_ret_ret, .. } = host_ret_stripped
        else {
            return;
        };
        // Use infer_generic_subst pattern: treat host's return-type as the
        // signature to match. Build a synthetic FnDecl с params = host_ret_params
        // и return = host_ret_ret (но не нужно полный FnDecl — write helper inline).
        let mut subst: HashMap<String, TypeRef> = HashMap::new();
        let generic_names: std::collections::HashSet<String> = host.generics.iter()
            .map(|g| g.name.clone())
            .collect();
        if host_ret_params.len() != expected_params.len() { return; }
        for (h, e) in host_ret_params.iter().zip(expected_params.iter()) {
            if !unify_simple(h, e, &generic_names, &mut subst) { return; }
        }
        match (host_ret_ret, expected_ret) {
            (Some(h), Some(e)) => {
                if !unify_simple(h, e, &generic_names, &mut subst) { return; }
            }
            (None, None) => {}
            _ => return,
        }
        // Materialize type args в declaration order.
        let mut type_args: Vec<TypeRef> = Vec::with_capacity(host.generics.len());
        for g in &host.generics {
            let Some(ty) = subst.get(&g.name) else { return; };
            type_args.push(ty.clone());
        }
        // Wrap Ident в TurboFish: Call(TurboFish(Ident(name), type_args), [])
        let span = func.span;
        let old_func = (**func).clone();
        **func = Expr {
            kind: ExprKind::TurboFish {
                base: Box::new(old_func),
                type_args,
            },
            span, id: crate::ast::ExprId::UNSET, debug_only: false,
        };
        let _ = self.errors;
    }
}

/// Plan 114.4.4 V4.6 M3: simplified unification без full FnDecl context.
/// Returns true if unification succeeded, mutating subst.
fn unify_simple(
    pattern: &TypeRef,
    concrete: &TypeRef,
    generic_names: &std::collections::HashSet<String>,
    subst: &mut HashMap<String, TypeRef>,
) -> bool {
    if let TypeRef::Named { path, generics, .. } = pattern {
        if path.len() == 1 && generics.is_empty() && generic_names.contains(&path[0]) {
            let g = &path[0];
            if let Some(prev) = subst.get(g) {
                return type_refs_eq_simple(prev, concrete);
            }
            subst.insert(g.clone(), concrete.clone());
            return true;
        }
    }
    use TypeRef as TR;
    match (pattern, concrete) {
        (TR::Named { path: p1, generics: g1, .. }, TR::Named { path: p2, generics: g2, .. }) => {
            p1 == p2 && g1.len() == g2.len()
                && g1.iter().zip(g2.iter()).all(|(x, y)| unify_simple(x, y, generic_names, subst))
        }
        (TR::Tuple(a, _), TR::Tuple(b, _)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| unify_simple(x, y, generic_names, subst))
        }
        (TR::Array(a, _), TR::Array(b, _)) => unify_simple(a, b, generic_names, subst),
        (TR::FixedArray(n1, e1, _), TR::FixedArray(n2, e2, _)) => {
            n1 == n2 && unify_simple(e1, e2, generic_names, subst)
        }
        (TR::Func { params: p1, return_type: r1, .. }, TR::Func { params: p2, return_type: r2, .. }) => {
            if p1.len() != p2.len() { return false; }
            for (x, y) in p1.iter().zip(p2.iter()) {
                if !unify_simple(x, y, generic_names, subst) { return false; }
            }
            match (r1, r2) {
                (Some(a), Some(b)) => unify_simple(a, b, generic_names, subst),
                (None, None) => true,
                _ => false,
            }
        }
        (TR::Unit(_), TR::Unit(_)) => true,
        (TR::Readonly(a, _), TR::Readonly(b, _)) => unify_simple(a, b, generic_names, subst),
        (TR::Readonly(a, _), o) => unify_simple(a, o, generic_names, subst),
        (p, TR::Readonly(b, _)) => unify_simple(p, b, generic_names, subst),
        _ => false,
    }
}

fn type_refs_eq_simple(a: &TypeRef, b: &TypeRef) -> bool {
    use TypeRef as TR;
    match (a, b) {
        (TR::Named { path: p1, generics: g1, .. }, TR::Named { path: p2, generics: g2, .. }) => {
            p1 == p2 && g1.len() == g2.len() && g1.iter().zip(g2.iter()).all(|(x, y)| type_refs_eq_simple(x, y))
        }
        (TR::Tuple(a, _), TR::Tuple(b, _)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| type_refs_eq_simple(x, y))
        }
        (TR::Array(a, _), TR::Array(b, _)) => type_refs_eq_simple(a, b),
        (TR::FixedArray(n1, e1, _), TR::FixedArray(n2, e2, _)) => n1 == n2 && type_refs_eq_simple(e1, e2),
        (TR::Unit(_), TR::Unit(_)) => true,
        (TR::Readonly(a, _), TR::Readonly(b, _)) => type_refs_eq_simple(a, b),
        _ => false,
    }
}

fn is_closure_literal(e: &Expr) -> bool {
    matches!(
        &e.kind,
        ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_)
    )
}

/// Plan 114.4.4 V4.4 Ф.2: body форма допускает либо
/// `FnBody::Expr(closure)` либо `FnBody::Block { stmts: all_const_decls,
/// trailing: closure_literal }` для outer-captures pattern.
fn has_closure_returning_body(body: &FnBody) -> bool {
    match body {
        FnBody::Expr(e) => is_closure_literal(e),
        FnBody::Block(b) => {
            // V1 outer captures: stmts must be all Stmt::Const.
            let stmts_ok = b.stmts.iter().all(|s| matches!(s, Stmt::Const(_)));
            let trailing_ok = b.trailing.as_ref()
                .map(|t| is_closure_literal(t))
                .unwrap_or(false);
            stmts_ok && trailing_ok
        }
        FnBody::External => false,
    }
}

/// Extract outer const decls + closure expr из body. Caller'у выдаём
/// (Vec<(name, span, value_expr)>, closure_expr).
fn extract_outer_consts_and_closure<'a>(
    body: &'a FnBody,
) -> Option<(Vec<(String, Span, &'a Expr)>, &'a Expr)> {
    match body {
        FnBody::Expr(e) if is_closure_literal(e) => Some((Vec::new(), e)),
        FnBody::Block(b) => {
            let mut consts = Vec::new();
            for s in &b.stmts {
                if let Stmt::Const(cd) = s {
                    consts.push((cd.name.clone(), cd.span, &cd.value));
                } else {
                    return None;
                }
            }
            let trailing = b.trailing.as_ref()?;
            if !is_closure_literal(trailing) { return None; }
            Some((consts, trailing))
        }
        _ => None,
    }
}

/// Substitute identifiers in expr (in-place) according to subst map. Used
/// для outer const RHS evaluation: host param refs → literals, prior outer
/// const refs → their evaluated values.
fn subst_then_eval(e: &Expr, subst: &HashMap<String, ConstValue>) -> Option<ConstValue> {
    let mut cloned = e.clone();
    subst_expr(&mut cloned, subst);
    try_literal_to_value(&cloned)
}

// =========================================================================
// Step 3 — Specialization (clone closure body, substitute const params).
// =========================================================================

fn generate_closure_spec(
    host: &FnDecl,
    const_args: &[ConstValue],
    type_args: &[TypeRef],
    spec_name: &str,
) -> Result<FnDecl, Diagnostic> {
    // Plan 114.4.4 V4.5 Ф.4 + V4.6 M4: type_args теперь Vec<TypeRef>,
    // composite types passed directly (Tuple/Array/FixedArray/Named-with-generics).
    let mut type_subst: HashMap<String, TypeRef> = HashMap::new();
    for (g, ty) in host.generics.iter().zip(type_args.iter()) {
        type_subst.insert(g.name.clone(), ty.clone());
    }
    // Build substitution map: host const param name → literal value.
    let mut subst: HashMap<String, ConstValue> = HashMap::new();
    for (p, v) in host.params.iter().zip(const_args.iter()) {
        subst.insert(p.name.clone(), v.clone());
    }

    // Plan 114.4.4 V4.4 Ф.2 [M-114.4.4-closure-captures-outer]: extract
    // outer const decls (Stmt::Const before trailing closure). Evaluate
    // each в порядке declaration с current subst map (host params + prior
    // outer consts), результат добавляем в map.
    let (outer_consts, closure_expr) = extract_outer_consts_and_closure(&host.body)
        .ok_or_else(|| Diagnostic::new(
            "[E_CONST_FN_CLOSURE_BODY] body должен быть closure literal или \
             Block с Stmt::Const decls + trailing closure (V4.3).".to_string(),
            host.span,
        ))?;
    for (name, span, value_expr) in &outer_consts {
        let v = subst_then_eval(value_expr, &subst).ok_or_else(|| Diagnostic::new(
            format!(
                "[E_CONST_FN_CLOSURE_OUTER_NOT_CONST] outer const `{}` в \
                 closure-returning fn `{}` body не constexpr после substitution \
                 host params (V4.4 Ф.2). Body должен использовать только literal \
                 arithmetic / const refs к host params / previous outer consts.",
                name, host.name
            ),
            *span,
        ))?;
        subst.insert(name.clone(), v);
    }

    // Extract closure params, body, return type. Param types выводим из
    // host fn's `-> const fn(P1,..) -> R` declaration (после type subst).
    // Plan 114.4.4 V4.5 Ф.4: substitute generic types в host return type
    // BEFORE extracting closure parts, чтобы expected_param_types для
    // ClosureLight type inference уже concrete.
    let substituted_ret = host.return_type.as_ref()
        .map(|r| crate::const_fn_trampoline::subst_type_ref_pub(r, &type_subst));
    let host_ret_func = extract_func_signature(&substituted_ret, host.span)?;
    let (closure_params, closure_body, closure_ret_explicit) =
        extract_closure_parts_from_expr(closure_expr, host.span, host_ret_func.0.clone())?;

    // Derive return type: closure's explicit annotation (Lambda/ClosureFull)
    // или host fn's declared `fn(..) -> R` second component (after type subst).
    let mut return_type = closure_ret_explicit
        .map(|t| crate::const_fn_trampoline::subst_type_ref_pub(&t, &type_subst))
        .or(host_ret_func.1);
    if let Some(rt) = &return_type {
        return_type = Some(crate::const_fn_trampoline::subst_type_ref_pub(rt, &type_subst));
    }

    // Build specialized FnDecl.
    let mut spec = host.clone();
    spec.name = spec_name.to_string();
    spec.params = closure_params.into_iter().map(|mut p| {
        p.ty = crate::const_fn_trampoline::subst_type_ref_pub(&p.ty, &type_subst);
        p
    }).collect();
    spec.return_type = return_type;
    spec.return_is_const = false;
    spec.generics = Vec::new(); // monomorph — drop generics.
    spec.body = match closure_body {
        ClosureBodyForm::Expr(mut e) => {
            subst_expr(&mut e, &subst);
            FnBody::Expr(e)
        }
        ClosureBodyForm::Block(mut b) => {
            subst_block(&mut b, &subst);
            FnBody::Block(b)
        }
    };
    Ok(spec)
}

enum ClosureBodyForm {
    Expr(Expr),
    Block(Block),
}

/// Extract closure components from a closure literal Expr.
/// Returns (closure_params_as_FnParams, closure_body, closure_return_type_explicit).
fn extract_closure_parts_from_expr(
    e: &Expr,
    _host_span: Span,
    expected_param_types: Vec<TypeRef>,
) -> Result<(Vec<Param>, ClosureBodyForm, Option<TypeRef>), Diagnostic> {
    let span = e.span;
    match &e.kind {
        ExprKind::Lambda { params, return_type, body, .. } => {
            let fn_params = lambda_params_to_fn_params(params, &expected_param_types, span)?;
            Ok((fn_params, ClosureBodyForm::Expr((**body).clone()), return_type.clone()))
        }
        ExprKind::ClosureLight { params, body } => {
            let fn_params = closure_light_params_to_fn_params(
                params, &expected_param_types, span,
            )?;
            let body_form = match body {
                ClosureBody::Expr(e) => ClosureBodyForm::Expr((**e).clone()),
                ClosureBody::Block(b) => ClosureBodyForm::Block(b.clone()),
            };
            Ok((fn_params, body_form, None))
        }
        ExprKind::ClosureFull(sb) => {
            let body_form = match &sb.body {
                FnBody::Expr(e) => ClosureBodyForm::Expr(e.clone()),
                FnBody::Block(b) => ClosureBodyForm::Block(b.clone()),
                FnBody::External => {
                    return Err(Diagnostic::new(
                        "[E_CONST_FN_CLOSURE_EXTERNAL] external closure body not allowed (V4.3)."
                            .to_string(),
                        span,
                    ));
                }
            };
            Ok((sb.params.clone(), body_form, sb.return_type.clone()))
        }
        _ => Err(Diagnostic::new(
            "[E_CONST_FN_CLOSURE_BODY] expected closure literal body (V4.3)."
                .to_string(),
            span,
        )),
    }
}

fn lambda_params_to_fn_params(
    params: &[LambdaParam],
    expected_types: &[TypeRef],
    span: crate::diag::Span,
) -> Result<Vec<Param>, Diagnostic> {
    if !expected_types.is_empty() && expected_types.len() != params.len() {
        return Err(Diagnostic::new(
            format!(
                "[E_CONST_FN_CLOSURE_ARITY] closure param count {} не совпадает \
                 с host fn's return type `fn(..)` arity {} (V4.3).",
                params.len(), expected_types.len()
            ),
            span,
        ));
    }
    let mut out = Vec::with_capacity(params.len());
    for (i, lp) in params.iter().enumerate() {
        let ty = lp.ty.clone().or_else(|| expected_types.get(i).cloned());
        let Some(ty) = ty else {
            return Err(Diagnostic::new(
                format!(
                    "[E_CONST_FN_CLOSURE_PARAM_TYPE] cannot infer type для closure param \
                     `{}` (V4.3). Annotate host fn's return type `-> const fn(T1, ..) -> R` \
                     или явно укажи type в lambda param.",
                    lp.name
                ),
                lp.span,
            ));
        };
        out.push(Param {
            name: lp.name.clone(),
            ty,
            span: lp.span,
            is_variadic: false,
            is_static_pack: false,
            default: None,
            consume: false,
            is_mut: false,
            is_const: false,
            isolation: crate::ast::ParamIsolation::Unspecified,
            fiber_safe_attr: false,
        });
    }
    Ok(out)
}

fn closure_light_params_to_fn_params(
    params: &[crate::ast::ClosureLightParam],
    expected_types: &[TypeRef],
    span: crate::diag::Span,
) -> Result<Vec<Param>, Diagnostic> {
    if expected_types.is_empty() {
        return Err(Diagnostic::new(
            format!(
                "[E_CONST_FN_CLOSURE_NO_RET_TYPE] untyped closure (`|x| body`) requires \
                 host fn's return type `-> const fn(T1, ..) -> R` для type inference \
                 (V4.3 limitation)."
            ),
            span,
        ));
    }
    if expected_types.len() != params.len() {
        return Err(Diagnostic::new(
            format!(
                "[E_CONST_FN_CLOSURE_ARITY] closure param count {} не совпадает \
                 с host fn's return type `fn(..)` arity {} (V4.3).",
                params.len(), expected_types.len()
            ),
            span,
        ));
    }
    let mut out = Vec::with_capacity(params.len());
    for (i, lp) in params.iter().enumerate() {
        out.push(Param {
            name: lp.name.clone(),
            ty: expected_types[i].clone(),
            span: lp.span,
            is_variadic: false,
            is_static_pack: false,
            default: None,
            consume: false,
            is_mut: false,
            is_const: false,
            isolation: crate::ast::ParamIsolation::Unspecified,
            fiber_safe_attr: false,
        });
    }
    Ok(out)
}

fn extract_func_signature(
    ret: &Option<TypeRef>,
    span: crate::diag::Span,
) -> Result<(Vec<TypeRef>, Option<TypeRef>), Diagnostic> {
    let Some(tr) = ret else {
        return Ok((Vec::new(), None));
    };
    let stripped = tr.strip_readonly();
    if let TypeRef::Func { params, return_type, .. } = stripped {
        Ok((params.clone(), return_type.as_ref().map(|b| (**b).clone())))
    } else {
        Err(Diagnostic::new(
            format!(
                "[E_CONST_FN_CLOSURE_NO_RET_TYPE] closure-returning const fn должен \
                 declare return type `-> const fn(T1, ..) -> R` (V4.3). \
                 Текущая declaration не fn-type."
            ),
            span,
        ))
    }
}

// =========================================================================
// Substitution (closure body — replace Ident(const_param) с literal).
// Borrowed pattern from const_fn_mono.rs.
// =========================================================================

fn subst_block(b: &mut Block, subst: &HashMap<String, ConstValue>) {
    for s in &mut b.stmts {
        subst_stmt(s, subst);
    }
    if let Some(t) = &mut b.trailing {
        subst_expr(t, subst);
    }
}

fn subst_stmt(s: &mut Stmt, subst: &HashMap<String, ConstValue>) {
    match s {
        Stmt::Let(d) => subst_expr(&mut d.value, subst),
        Stmt::Const(d) => subst_expr(&mut d.value, subst),
        Stmt::Expr(e) => subst_expr(e, subst),
        Stmt::Assign { target, value, .. } => {
            subst_expr(target, subst);
            subst_expr(value, subst);
        }
        Stmt::Return { value: Some(v), .. } | Stmt::Break { value: Some(v), .. } => subst_expr(v, subst),
        Stmt::Throw { value, .. } => subst_expr(value, subst),
        Stmt::Defer { body, .. } => {
            subst_expr(body, subst);
        }
        Stmt::ConsumeScope { init, body, .. } => {
            subst_expr(init, subst);
            subst_block(body, subst);
        }
        Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => {
            subst_expr(expr, subst);
        }
        _ => {}
    }
}

fn subst_expr(e: &mut Expr, subst: &HashMap<String, ConstValue>) {
    if let ExprKind::Ident(name) = &e.kind {
        if let Some(v) = subst.get(name) {
            let span = e.span;
            *e = v.to_literal_expr(span);
            return;
        }
    }
    match &mut e.kind {
        ExprKind::Unary { operand, .. } => subst_expr(operand, subst),
        ExprKind::Binary { left, right, .. } => {
            subst_expr(left, subst);
            subst_expr(right, subst);
        }
        ExprKind::As(x, _) | ExprKind::Is(x, _) => subst_expr(x, subst),
        ExprKind::Try(x) | ExprKind::Bang(x) => subst_expr(x, subst),
        ExprKind::Coalesce(a, b) => { subst_expr(a, subst); subst_expr(b, subst); }
        ExprKind::Member { obj, .. } => subst_expr(obj, subst),
        ExprKind::Index { obj, index } => {
            subst_expr(obj, subst);
            subst_expr(index, subst);
        }
        ExprKind::TurboFish { base, .. } => subst_expr(base, subst),
        ExprKind::Call { func, args, trailing } => {
            subst_expr(func, subst);
            for a in args {
                match a {
                    CallArg::Item(x) | CallArg::Spread(x) => subst_expr(x, subst),
                    CallArg::Named { value, .. } => subst_expr(value, subst),
                }
            }
            if let Some(t) = trailing {
                match t {
                    Trailing::Block(b) => subst_block(b, subst),
                    Trailing::Fn(sb) => match &mut sb.body {
                        FnBody::Expr(e) => subst_expr(e, subst),
                        FnBody::Block(b) => subst_block(b, subst),
                        FnBody::External => {}
                    },
                    Trailing::LegacyBlockWithParams(tb) => subst_block(&mut tb.body, subst),
                }
            }
        }
        ExprKind::TupleLit(items) => for x in items { subst_expr(x, subst); },
        ExprKind::ArrayLit(elems) => for el in elems {
            match el { ArrayElem::Item(x) | ArrayElem::Spread(x) => subst_expr(x, subst), }
        },
        ExprKind::MapLit { elems, .. } => for el in elems {
            match el {
                MapElem::Pair(k, v) => { subst_expr(k, subst); subst_expr(v, subst); }
                MapElem::Spread(s) => subst_expr(s, subst),
            }
        },
        ExprKind::RecordLit { fields, .. } => for f in fields {
            if let Some(v) = &mut f.value { subst_expr(v, subst); }
        },
        ExprKind::InterpolatedStr { parts } => for p in parts {
            if let crate::ast::InterpStrPart::Expr { expr: ex, spec: _ } = p { subst_expr(ex, subst); }
        },
        ExprKind::If { cond, then, else_ } => {
            subst_expr(cond, subst);
            subst_block(then, subst);
            if let Some(eb) = else_ {
                match eb {
                    ElseBranch::Block(b) => subst_block(b, subst),
                    ElseBranch::If(ie) => subst_expr(ie, subst),
                }
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            subst_expr(scrutinee, subst);
            for arm in arms {
                if let Some(g) = &mut arm.guard { subst_expr(g, subst); }
                match &mut arm.body {
                    MatchArmBody::Expr(e) => subst_expr(e, subst),
                    MatchArmBody::Block(b) => subst_block(b, subst),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            subst_expr(iter, subst);
            subst_block(body, subst);
        }
        ExprKind::While { cond, body, .. } => {
            subst_expr(cond, subst);
            subst_block(body, subst);
        }
        ExprKind::Loop { body, .. } => subst_block(body, subst),
        ExprKind::Block(b) => subst_block(b, subst),
        _ => {}
    }
}

// =========================================================================
// Step 2 — Rewriter (find Calls to closure-returning fn, replace с Ident
// to specialized fn).
// =========================================================================

fn rewrite_item(
    item: &mut Item,
    closure_fns: &HashMap<String, FnDecl>,
    specs: &mut HashMap<(String, Vec<ConstValue>, Vec<String>), (String, Vec<TypeRef>)>,
    spec_counter: &mut usize,
    errors: &mut Vec<Diagnostic>,
) {
    match item {
        Item::Fn(fd) => {
            // Skip rewriting inside closure-returning fn bodies — those
            // remain template (но dropped в retain).
            if closure_fns.contains_key(&fd.name) { return; }
            for p in &mut fd.params {
                if let Some(def) = &mut p.default {
                    rewrite_expr(def, closure_fns, specs, spec_counter, errors);
                }
            }
            match &mut fd.body {
                FnBody::Expr(e) => rewrite_expr(e, closure_fns, specs, spec_counter, errors),
                FnBody::Block(b) => rewrite_block(b, closure_fns, specs, spec_counter, errors),
                FnBody::External => {}
            }
        }
        Item::Const(c) => rewrite_expr(&mut c.value, closure_fns, specs, spec_counter, errors),
        Item::Let(l) => rewrite_expr(&mut l.value, closure_fns, specs, spec_counter, errors),
        Item::Test(t) => rewrite_block(&mut t.body, closure_fns, specs, spec_counter, errors),
        Item::Bench(b) => {
            for s in &mut b.setup { rewrite_stmt(s, closure_fns, specs, spec_counter, errors); }
            rewrite_block(&mut b.measure_body, closure_fns, specs, spec_counter, errors);
            for s in &mut b.teardown { rewrite_stmt(s, closure_fns, specs, spec_counter, errors); }
        }
        Item::Type(td) => {
            for ac in &mut td.assoc_consts {
                rewrite_expr(&mut ac.value, closure_fns, specs, spec_counter, errors);
            }
        }
        Item::Lemma(_) => {}
    }
}

fn rewrite_block(
    b: &mut Block,
    closure_fns: &HashMap<String, FnDecl>,
    specs: &mut HashMap<(String, Vec<ConstValue>, Vec<String>), (String, Vec<TypeRef>)>,
    spec_counter: &mut usize,
    errors: &mut Vec<Diagnostic>,
) {
    for s in &mut b.stmts {
        rewrite_stmt(s, closure_fns, specs, spec_counter, errors);
    }
    if let Some(t) = &mut b.trailing {
        rewrite_expr(t, closure_fns, specs, spec_counter, errors);
    }
}

fn rewrite_stmt(
    s: &mut Stmt,
    closure_fns: &HashMap<String, FnDecl>,
    specs: &mut HashMap<(String, Vec<ConstValue>, Vec<String>), (String, Vec<TypeRef>)>,
    spec_counter: &mut usize,
    errors: &mut Vec<Diagnostic>,
) {
    match s {
        Stmt::Let(d) => rewrite_expr(&mut d.value, closure_fns, specs, spec_counter, errors),
        Stmt::Const(d) => rewrite_expr(&mut d.value, closure_fns, specs, spec_counter, errors),
        Stmt::Expr(e) => rewrite_expr(e, closure_fns, specs, spec_counter, errors),
        Stmt::Assign { target, value, .. } => {
            rewrite_expr(target, closure_fns, specs, spec_counter, errors);
            rewrite_expr(value, closure_fns, specs, spec_counter, errors);
        }
        Stmt::Return { value: Some(v), .. } | Stmt::Break { value: Some(v), .. } => rewrite_expr(v, closure_fns, specs, spec_counter, errors),
        Stmt::Throw { value, .. } => rewrite_expr(value, closure_fns, specs, spec_counter, errors),
        Stmt::Defer { body, .. } => {
            rewrite_expr(body, closure_fns, specs, spec_counter, errors);
        }
        Stmt::ConsumeScope { init, body, .. } => {
            rewrite_expr(init, closure_fns, specs, spec_counter, errors);
            rewrite_block(body, closure_fns, specs, spec_counter, errors);
        }
        Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => {
            rewrite_expr(expr, closure_fns, specs, spec_counter, errors);
        }
        _ => {}
    }
}

fn rewrite_expr(
    e: &mut Expr,
    closure_fns: &HashMap<String, FnDecl>,
    specs: &mut HashMap<(String, Vec<ConstValue>, Vec<String>), (String, Vec<TypeRef>)>,
    spec_counter: &mut usize,
    errors: &mut Vec<Diagnostic>,
) {
    // Recurse first.
    match &mut e.kind {
        ExprKind::Unary { operand, .. } => rewrite_expr(operand, closure_fns, specs, spec_counter, errors),
        ExprKind::Binary { left, right, .. } => {
            rewrite_expr(left, closure_fns, specs, spec_counter, errors);
            rewrite_expr(right, closure_fns, specs, spec_counter, errors);
        }
        ExprKind::As(x, _) | ExprKind::Is(x, _) => rewrite_expr(x, closure_fns, specs, spec_counter, errors),
        ExprKind::Member { obj, .. } => rewrite_expr(obj, closure_fns, specs, spec_counter, errors),
        ExprKind::Index { obj, index } => {
            rewrite_expr(obj, closure_fns, specs, spec_counter, errors);
            rewrite_expr(index, closure_fns, specs, spec_counter, errors);
        }
        ExprKind::TurboFish { base, .. } => rewrite_expr(base, closure_fns, specs, spec_counter, errors),
        ExprKind::Try(x) | ExprKind::Bang(x) => rewrite_expr(x, closure_fns, specs, spec_counter, errors),
        ExprKind::Coalesce(a, b) => {
            rewrite_expr(a, closure_fns, specs, spec_counter, errors);
            rewrite_expr(b, closure_fns, specs, spec_counter, errors);
        }
        ExprKind::TupleLit(items) => for x in items { rewrite_expr(x, closure_fns, specs, spec_counter, errors); },
        ExprKind::ArrayLit(elems) => for el in elems {
            match el { ArrayElem::Item(x) | ArrayElem::Spread(x) => rewrite_expr(x, closure_fns, specs, spec_counter, errors), }
        },
        ExprKind::RecordLit { fields, .. } => for f in fields {
            if let Some(v) = &mut f.value { rewrite_expr(v, closure_fns, specs, spec_counter, errors); }
        },
        ExprKind::If { cond, then, else_ } => {
            rewrite_expr(cond, closure_fns, specs, spec_counter, errors);
            rewrite_block(then, closure_fns, specs, spec_counter, errors);
            if let Some(eb) = else_ {
                match eb {
                    ElseBranch::Block(b) => rewrite_block(b, closure_fns, specs, spec_counter, errors),
                    ElseBranch::If(ie) => rewrite_expr(ie, closure_fns, specs, spec_counter, errors),
                }
            }
        }
        ExprKind::Match { scrutinee, arms } => {
            rewrite_expr(scrutinee, closure_fns, specs, spec_counter, errors);
            for arm in arms {
                if let Some(g) = &mut arm.guard { rewrite_expr(g, closure_fns, specs, spec_counter, errors); }
                match &mut arm.body {
                    MatchArmBody::Expr(e) => rewrite_expr(e, closure_fns, specs, spec_counter, errors),
                    MatchArmBody::Block(b) => rewrite_block(b, closure_fns, specs, spec_counter, errors),
                }
            }
        }
        ExprKind::For { iter, body, .. } => {
            rewrite_expr(iter, closure_fns, specs, spec_counter, errors);
            rewrite_block(body, closure_fns, specs, spec_counter, errors);
        }
        ExprKind::While { cond, body, .. } => {
            rewrite_expr(cond, closure_fns, specs, spec_counter, errors);
            rewrite_block(body, closure_fns, specs, spec_counter, errors);
        }
        ExprKind::Loop { body, .. } => rewrite_block(body, closure_fns, specs, spec_counter, errors),
        ExprKind::Block(b) => rewrite_block(b, closure_fns, specs, spec_counter, errors),
        ExprKind::Call { func, args, trailing } => {
            rewrite_expr(func, closure_fns, specs, spec_counter, errors);
            for a in args {
                match a {
                    CallArg::Item(x) | CallArg::Spread(x) => rewrite_expr(x, closure_fns, specs, spec_counter, errors),
                    CallArg::Named { value, .. } => rewrite_expr(value, closure_fns, specs, spec_counter, errors),
                }
            }
            if let Some(t) = trailing {
                match t {
                    Trailing::Block(b) => rewrite_block(b, closure_fns, specs, spec_counter, errors),
                    Trailing::Fn(sb) => match &mut sb.body {
                        FnBody::Expr(e) => rewrite_expr(e, closure_fns, specs, spec_counter, errors),
                        FnBody::Block(b) => rewrite_block(b, closure_fns, specs, spec_counter, errors),
                        FnBody::External => {}
                    },
                    Trailing::LegacyBlockWithParams(tb) => rewrite_block(&mut tb.body, closure_fns, specs, spec_counter, errors),
                }
            }
        }
        _ => {}
    }
    // Now check Call against closure_fns. Plan 114.4.4 V4.5 Ф.4: also accept
    // TurboFish form (Ident[T1, T2]) для generic closure-returning fns.
    let mut do_rewrite: Option<(String, Vec<ConstValue>, Vec<TypeRef>)> = None;
    if let ExprKind::Call { func, args, trailing: None } = &e.kind {
        // Extract (name, type_args) from either Ident or TurboFish(Ident, ..).
        let extracted: Option<(String, Vec<TypeRef>)> = match &func.kind {
            ExprKind::Ident(n) => Some((n.clone(), Vec::new())),
            ExprKind::TurboFish { base, type_args } => {
                if let ExprKind::Ident(n) = &base.kind {
                    Some((n.clone(), type_args.clone()))
                } else { None }
            }
            _ => None,
        };
        if let Some((name, type_args)) = extracted {
            if closure_fns.contains_key(&name) {
                let mut arg_vals = Vec::with_capacity(args.len());
                let mut ok = true;
                for a in args {
                    match a {
                        CallArg::Item(ae) => {
                            if let Some(v) = try_literal_to_value(ae) {
                                arg_vals.push(v);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        _ => { ok = false; break; }
                    }
                }
                if !ok {
                    errors.push(Diagnostic::new(
                        format!(
                            "[E_CONST_FN_CLOSURE_NON_CONST_ARG] call to closure-returning \
                             const fn `{}` has non-constexpr argument — all args must be \
                             literals (D199 V4.3).",
                            name
                        ),
                        e.span,
                    ));
                } else {
                    do_rewrite = Some((name, arg_vals, type_args));
                }
            }
        }
    }
    if let Some((host_name, const_args, type_args)) = do_rewrite {
        // Validate type_args presence matches host's generics.
        let host = &closure_fns[&host_name];
        if !host.generics.is_empty() && type_args.is_empty() {
            errors.push(Diagnostic::new(
                format!(
                    "[E_CONST_FN_CLOSURE_GENERIC_NO_TURBOFISH] generic closure-returning \
                     const fn `{}` requires explicit TurboFish: `{}[T1, ..](..)` (V4.5 Ф.4).",
                    host_name, host_name
                ),
                e.span,
            ));
            return;
        }
        if !type_args.is_empty() && type_args.len() != host.generics.len() {
            errors.push(Diagnostic::new(
                format!(
                    "[E_CONST_FN_CLOSURE_GENERIC_ARITY] TurboFish arity {} != host `{}` \
                     generics {} (V4.5 Ф.4).",
                    type_args.len(), host_name, host.generics.len()
                ),
                e.span,
            ));
            return;
        }
        // Plan 114.4.4 V4.6 M4: composite TypeRef concrete types supported
        // (Tuple/Array/FixedArray/Named-with-generics/Unit/Readonly) через
        // mangle_type_ref stable serialization.
        let type_mangle: Vec<String> = type_args
            .iter()
            .map(crate::const_fn_trampoline::mangle_type_ref)
            .collect();
        let key = (host_name.clone(), const_args, type_mangle.clone());
        let counter_val = &mut *spec_counter;
        let (spec_name, _) = specs.entry(key).or_insert_with(|| {
            let suffix = if type_mangle.is_empty() {
                format!("__closure_{}", counter_val)
            } else {
                format!("__closure_{}_{}", type_mangle.join("_"), counter_val)
            };
            *counter_val += 1;
            (format!("{}{}", host_name, suffix), type_args.clone())
        }).clone();
        let span = e.span;
        *e = Expr { kind: ExprKind::Ident(spec_name), span, id: crate::ast::ExprId::UNSET, debug_only: false };
    }
}

// =========================================================================
// Step 4 — Friendly error для leftover bare-Ident refs к closure-returning
// fns (first-class use не supported в V1).
// =========================================================================

struct FirstClassRejectCtx<'a, 'b> {
    closure_fns: &'a std::collections::HashSet<String>,
    errors: &'b mut Vec<Diagnostic>,
}

impl<'a, 'b> FirstClassRejectCtx<'a, 'b> {
    fn check(&mut self, e: &Expr) {
        if let ExprKind::Ident(name) = &e.kind {
            if self.closure_fns.contains(name) {
                self.errors.push(Diagnostic::new(
                    format!(
                        "[E_CONST_FN_CLOSURE_FIRST_CLASS] closure-returning const fn `{}` \
                         cannot be used as first-class value (V4.3). Каждый вызов \
                         producewает разный specialized closure — нет single trampoline. \
                         Use direct call: `make_adder(LITERAL)` returns specialized fn ref.",
                        name
                    ),
                    e.span,
                ));
            }
        }
    }
    fn visit_item(&mut self, item: &Item) {
        match item {
            Item::Fn(fd) => {
                let all_const = !fd.params.is_empty() && fd.params.iter().all(|p| p.is_const);
                let is_fully = (all_const || fd.params.is_empty()) && fd.return_is_const;
                if is_fully { return; }
                match &fd.body {
                    FnBody::Expr(e) => self.visit_expr(e),
                    FnBody::Block(b) => self.visit_block(b),
                    FnBody::External => {}
                }
            }
            Item::Const(c) => self.visit_expr(&c.value),
            Item::Let(l) => { self.check(&l.value); self.visit_expr(&l.value); }
            Item::Test(t) => self.visit_block(&t.body),
            Item::Bench(b) => {
                for s in &b.setup { self.visit_stmt(s); }
                self.visit_block(&b.measure_body);
                for s in &b.teardown { self.visit_stmt(s); }
            }
            Item::Type(_) | Item::Lemma(_) => {}
        }
    }
    fn visit_block(&mut self, b: &Block) {
        for s in &b.stmts { self.visit_stmt(s); }
        if let Some(t) = &b.trailing { self.visit_expr(t); }
    }
    fn visit_stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let(d) => { self.check(&d.value); self.visit_expr(&d.value); }
            Stmt::Const(_) => {}
            Stmt::Expr(e) => self.visit_expr(e),
            Stmt::Assign { target, value, .. } => {
                self.visit_expr(target);
                self.check(value);
                self.visit_expr(value);
            }
            Stmt::Return { value: Some(v), .. } | Stmt::Break { value: Some(v), .. } => { self.check(v); self.visit_expr(v); }
            Stmt::Return { value: None, .. } => {}
            Stmt::Throw { value, .. } => self.visit_expr(value),
            Stmt::Defer { body, .. } => {
                self.visit_expr(body);
            }
            Stmt::ConsumeScope { init, body, .. } => {
                self.visit_expr(init);
                self.visit_block(body);
            }
            Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => {
                self.visit_expr(expr);
            }
            _ => {}
        }
    }
    fn visit_expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Call { func, args, trailing } => {
                if !matches!(&func.kind, ExprKind::Ident(_)) {
                    self.visit_expr(func);
                }
                for a in args {
                    match a {
                        CallArg::Item(x) | CallArg::Spread(x) => {
                            self.check(x);
                            self.visit_expr(x);
                        }
                        CallArg::Named { value, .. } => {
                            self.check(value);
                            self.visit_expr(value);
                        }
                    }
                }
                if let Some(t) = trailing {
                    match t {
                        Trailing::Block(b) => self.visit_block(b),
                        Trailing::Fn(sb) => match &sb.body {
                            FnBody::Expr(e) => self.visit_expr(e),
                            FnBody::Block(b) => self.visit_block(b),
                            FnBody::External => {}
                        },
                        Trailing::LegacyBlockWithParams(tb) => self.visit_block(&tb.body),
                    }
                }
            }
            ExprKind::Unary { operand, .. } => self.visit_expr(operand),
            ExprKind::Binary { left, right, .. } => {
                self.visit_expr(left); self.visit_expr(right);
            }
            ExprKind::As(x, _) | ExprKind::Is(x, _) => self.visit_expr(x),
            ExprKind::Try(x) | ExprKind::Bang(x) => self.visit_expr(x),
            ExprKind::Coalesce(a, b) => { self.visit_expr(a); self.visit_expr(b); }
            ExprKind::Member { obj, .. } => self.visit_expr(obj),
            ExprKind::Index { obj, index } => { self.visit_expr(obj); self.visit_expr(index); }
            ExprKind::TurboFish { base, .. } => self.visit_expr(base),
            ExprKind::TupleLit(items) => for x in items { self.visit_expr(x); },
            ExprKind::ArrayLit(elems) => for el in elems {
                match el { ArrayElem::Item(x) | ArrayElem::Spread(x) => self.visit_expr(x), }
            },
            ExprKind::RecordLit { fields, .. } => for f in fields {
                if let Some(v) = &f.value { self.visit_expr(v); }
            },
            ExprKind::If { cond, then, else_ } => {
                self.visit_expr(cond);
                self.visit_block(then);
                if let Some(eb) = else_ {
                    match eb {
                        ElseBranch::Block(b) => self.visit_block(b),
                        ElseBranch::If(ie) => self.visit_expr(ie),
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.visit_expr(scrutinee);
                for arm in arms {
                    if let Some(g) = &arm.guard { self.visit_expr(g); }
                    match &arm.body {
                        MatchArmBody::Expr(e) => self.visit_expr(e),
                        MatchArmBody::Block(b) => self.visit_block(b),
                    }
                }
            }
            ExprKind::For { iter, body, .. } => { self.visit_expr(iter); self.visit_block(body); }
            ExprKind::While { cond, body, .. } => { self.visit_expr(cond); self.visit_block(body); }
            ExprKind::Loop { body, .. } => self.visit_block(body),
            ExprKind::Block(b) => self.visit_block(b),
            _ => {}
        }
    }
}
