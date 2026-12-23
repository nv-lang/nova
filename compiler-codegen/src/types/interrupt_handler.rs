// SPDX-License-Identifier: MIT OR Apache-2.0
//! D61 §6/§7/§10 and D87: the type of an `interrupt` value against the
//! type of its `with` block, and no code after an exit in a handler op.
//! Registry 221.1 №2357 and №2358.

use super::*;

type Sites = Vec<(ResolvedType, crate::diag::Span)>;

const WITH: &str = "the `with` block yields";
const FACTORY: &str = "the function declares the interrupt type";
const BINDING: &str = "the binding declares the interrupt type";

/// `interrupt` sites of a handler-method body. A nested handler literal is
/// another `with`'s business; a closure has its own exit, so neither is entered.
fn sites(
    env: &TypeCheckCtx,
    e: &Expr,
    scope: &HashMap<String, TypeRef>,
    out: &mut Sites,
) {
    match &e.kind {
        ExprKind::Interrupt(Some(v)) => {
            if let Some(tr) = env.infer_expr_type(v, scope) {
                out.push((ResolvedType::from_type_ref(&tr), e.span));
            }
        }
        ExprKind::HandlerLit { .. }
        | ExprKind::ProtocolLit { .. }
        | ExprKind::Lambda { .. }
        | ExprKind::ClosureLight { .. }
        | ExprKind::ClosureFull(_) => {}
        ExprKind::Block(b) => sites_block(env, b, scope, out),
        ExprKind::If { cond, then, else_, .. } => {
            sites(env, cond, scope, out);
            sites_block(env, then, scope, out);
            match else_ {
                Some(ElseBranch::Block(b)) => sites_block(env, b, scope, out),
                Some(ElseBranch::If(x)) => sites(env, x, scope, out),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            sites(env, scrutinee, scope, out);
            if let Some(g) = guard {
                sites(env, g, scope, out);
            }
            sites_block(env, then, scope, out);
            match else_ {
                Some(ElseBranch::Block(b)) => sites_block(env, b, scope, out),
                Some(ElseBranch::If(x)) => sites(env, x, scope, out),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms, .. } => {
            sites(env, scrutinee, scope, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    sites(env, g, scope, out);
                }
                match &arm.body {
                    MatchArmBody::Expr(x) => sites(env, x, scope, out),
                    MatchArmBody::Block(b) => sites_block(env, b, scope, out),
                }
            }
        }
        ExprKind::Interrupt(None) => {}
        _ => {}
    }
}

fn sites_block(
    env: &TypeCheckCtx,
    b: &Block,
    scope: &HashMap<String, TypeRef>,
    out: &mut Sites,
) {
    let hidden = env.scope_with_block_lets(b, scope);
    for s in &b.stmts {
        match s {
            Stmt::Expr(e) => sites(env, e, &hidden, out),
            Stmt::Throw { value, .. } => sites(env, value, &hidden, out),
            Stmt::Let(d) => sites(env, &d.value, &hidden, out),
            Stmt::Assign { target, value, .. } => {
                sites(env, target, &hidden, out);
                sites(env, value, &hidden, out);
            }
            _ => {}
        }
    }
    if let Some(t) = &b.trailing {
        sites(env, t, &hidden, out);
    }
}

/// D523 §4: every `interrupt` of a precomputed fn body, as spans. Unlike
/// `sites`, recorded whether or not the value has a type: the refusal does
/// not need it. A nested handler literal or closure is another construct's
/// exit, so neither is entered (as in `sites`).
fn interrupt_spans(e: &Expr, out: &mut Vec<crate::diag::Span>) {
    match &e.kind {
        ExprKind::Interrupt(_) => out.push(e.span),
        ExprKind::HandlerLit { .. }
        | ExprKind::ProtocolLit { .. }
        | ExprKind::Lambda { .. }
        | ExprKind::ClosureLight { .. }
        | ExprKind::ClosureFull(_) => {}
        ExprKind::Block(b) => interrupt_spans_block(b, out),
        ExprKind::If { cond, then, else_, .. } => {
            interrupt_spans(cond, out);
            interrupt_spans_block(then, out);
            match else_ {
                Some(ElseBranch::Block(b)) => interrupt_spans_block(b, out),
                Some(ElseBranch::If(x)) => interrupt_spans(x, out),
                None => {}
            }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            interrupt_spans(scrutinee, out);
            if let Some(g) = guard {
                interrupt_spans(g, out);
            }
            interrupt_spans_block(then, out);
            match else_ {
                Some(ElseBranch::Block(b)) => interrupt_spans_block(b, out),
                Some(ElseBranch::If(x)) => interrupt_spans(x, out),
                None => {}
            }
        }
        ExprKind::Match { scrutinee, arms, .. } => {
            interrupt_spans(scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    interrupt_spans(g, out);
                }
                match &arm.body {
                    MatchArmBody::Expr(x) => interrupt_spans(x, out),
                    MatchArmBody::Block(b) => interrupt_spans_block(b, out),
                }
            }
        }
        ExprKind::While { cond, body, .. } | ExprKind::WhileLet { scrutinee: cond, body, .. } => {
            interrupt_spans(cond, out);
            interrupt_spans_block(body, out);
        }
        ExprKind::For { iter, body, .. } => {
            interrupt_spans(iter, out);
            interrupt_spans_block(body, out);
        }
        ExprKind::Loop { body, .. } => interrupt_spans_block(body, out),
        _ => {}
    }
}

fn interrupt_spans_block(b: &Block, out: &mut Vec<crate::diag::Span>) {
    for s in &b.stmts {
        match s {
            Stmt::Expr(e) => interrupt_spans(e, out),
            Stmt::Throw { value, .. } => interrupt_spans(value, out),
            Stmt::Let(d) => interrupt_spans(&d.value, out),
            Stmt::Assign { target, value, .. } => {
                interrupt_spans(target, out);
                interrupt_spans(value, out);
            }
            Stmt::Return { value: Some(v), .. } => interrupt_spans(v, out),
            _ => {}
        }
    }
    if let Some(t) = &b.trailing {
        interrupt_spans(t, out);
    }
}

/// The op's own parameters are typed by the effect declaration (D61 §11);
/// they are not in the outer scope, and an outer name of the same sign must
/// not be seen. A parameter the declaration does not type stays unknown.
fn op_scope(
    scope: &HashMap<String, TypeRef>,
    env: &TypeCheckCtx,
    effect: &str,
    m: &crate::ast::HandlerMethod,
) -> HashMap<String, TypeRef> {
    let mut s = scope.clone();
    for (i, p) in m.params.iter().enumerate() {
        s.remove(&p.name);
        if let Some(ty) = declared_param_type(env, effect, &m.name, i) {
            s.insert(p.name.clone(), ty);
        }
    }
    s
}

fn declared_param_type(env: &TypeCheckCtx, effect: &str, op: &str, i: usize) -> Option<TypeRef> {
    let td = env.types_get_here(effect)?;
    let crate::ast::TypeDeclKind::Effect(methods) = &td.kind else { return None };
    methods.iter().find(|m| m.name == op)?.params.get(i).map(|p| p.ty.clone())
}

/// `Effect[E, IRT]` -> `IRT`; a bare `Effect[E]` is `Effect[E, never]` (D87).
fn declared_irt(tr: &TypeRef) -> Option<ResolvedType> {
    let TypeRef::Named { path, generics, .. } = tr else { return None };
    if path.last().map(String::as_str) != Some("Effect") {
        return None;
    }
    Some(match generics.as_slice() {
        [_e] => ResolvedType::Never,
        [_e, irt] => ResolvedType::from_type_ref(irt),
        _ => return None,
    })
}

/// `never` is the bottom type (D26) and `any` opts out (D87).
fn absorbs(t: &ResolvedType) -> bool {
    matches!(t.peel_view(), ResolvedType::Never | ResolvedType::Any)
}

fn type_name(t: &ResolvedType) -> String {
    match t.peel_view() {
        ResolvedType::Named { name, args, .. } if name == "Effect" && !args.is_empty() => {
            let inner: Vec<String> = args.iter().map(type_name).collect();
            format!("Effect[{}]", inner.join(", "))
        }
        ResolvedType::Named { name, args, .. } if args.is_empty() => name.clone(),
        ResolvedType::Named { name, .. } => format!("{name}[..]"),
        ResolvedType::Scalar { width: 64, signed: true, wide_default: true } => "int".into(),
        ResolvedType::Scalar { width: 64, signed: false, wide_default: true } => "uint".into(),
        ResolvedType::Scalar { width, signed, .. } => {
            format!("{}{}", if *signed { "i" } else { "u" }, width)
        }
        ResolvedType::Float { width } => format!("f{width}"),
        ResolvedType::Str => "str".into(),
        ResolvedType::Bool => "bool".into(),
        ResolvedType::Unit => "()".into(),
        ResolvedType::Never => "never".into(),
        ResolvedType::Any => "any".into(),
        ResolvedType::Array(inner) => format!("[]{}", type_name(inner)),
        _ => "<type>".into(),
    }
}

impl<'a> TypeCheckCtx<'a> {
    /// Every `interrupt v` of a handler literal. Empty = the literal never interrupts.
    fn interrupt_sites(
        &self,
        effect_name: &[String],
        methods: &[crate::ast::HandlerMethod],
        scope: &HashMap<String, TypeRef>,
    ) -> Sites {
        let mut out = Vec::new();
        let effect = effect_name.last().map(String::as_str).unwrap_or("");
        for m in methods {
            let s = op_scope(scope, self, effect, m);
            match &m.body {
                HandlerMethodBody::Expr(e) => sites(self, e, &s, &mut out),
                HandlerMethodBody::Block(b) => sites_block(self, b, &s, &mut out),
            }
        }
        out
    }

    /// D61 §6/§10, D87: `typeof(v)` must be compatible with the type `W` of
    /// the `with` block. Each site is reported where it is written.
    fn check_interrupt_with_type(
        &self,
        sites: &[(ResolvedType, crate::diag::Span)],
        w: &TypeRef,
        yields: &str,
        errors: &mut Vec<Diagnostic>,
    ) {
        if type_ref_is_never(w) {
            return;
        }
        let w_rt = ResolvedType::from_type_ref(w);
        if absorbs(&w_rt) {
            return;
        }
        // A `with` in statement position yields no value: there is nothing for
        // the `interrupt` to be the result of (`with Fail[E] = |_| interrupt (-1) { .. }`).
        if matches!(w_rt.peel_view(), ResolvedType::Unit) {
            return;
        }
        for (ty, span) in sites.iter().filter(|(t, _)| !absorbs(t)) {
            if !cat_compatible_rt(ty, &w_rt) {
                errors.push(Diagnostic::new(
                    format!(
                        "[E_INTERRUPT_WITH_TYPE] `interrupt` value has type `{}`, but {} \
                         `{}`. The value of `interrupt` is the result of the whole `with` \
                         block, not of the operation (D61 §6, D87).",
                        type_name(ty),
                        yields,
                        typeref_display(w)
                    ),
                    *span,
                ));
            }
        }
    }

    /// D87: several `interrupt` of one handler share one interrupt type.
    fn check_interrupt_join(&self, sites: &Sites, span: crate::diag::Span, errors: &mut Vec<Diagnostic>) {
        let Some(first) = sites.iter().map(|(t, _)| t).find(|t| !absorbs(t)) else { return };
        if sites.iter().any(|(t, _)| !absorbs(t) && !cat_compatible_rt(t, first)) {
            errors.push(Diagnostic::new(
                "[E_INTERRUPT_INCOMPATIBLE_TYPES] handler has incompatible interrupt types. \
                 Every `interrupt` of one handler is the result of the same `with` block, \
                 so they share one type (D87)."
                    .to_string(),
                span,
            ));
        }
    }

    /// The `with` arm: the handler of one binding against the body's type.
    pub(super) fn check_with_interrupt(
        &self,
        binding: &crate::ast::WithBinding,
        body: &Block,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(w) = self.with_body_type(body, scope) else { return };
        match &binding.handler.kind {
            // A literal: its own interrupt sites.
            ExprKind::HandlerLit { effect_name, methods } => {
                let sites = self.interrupt_sites(effect_name, methods, scope);
                self.check_interrupt_with_type(&sites, &w, WITH, errors);
            }
            // A lambda handler: its body is the one handler method.
            ExprKind::ClosureLight { body: cb, .. } => {
                let mut found = Vec::new();
                match cb {
                    ClosureBody::Expr(e) => sites(self, e, scope, &mut found),
                    ClosureBody::Block(b) => sites_block(self, b, scope, &mut found),
                }
                self.check_interrupt_with_type(&found, &w, WITH, errors);
            }
            _ => {
                // A value typed `Effect[E, IRT]`: the declaration speaks (D87, R1).
                // `never` says nothing about a literal behind the name: that
                // literal may interrupt (its own refusal is at the binding).
                let hty = self.infer_expr_type(&binding.handler, scope);
                let declared = hty.as_ref().and_then(declared_irt).filter(|t| !absorbs(t));
                if let Some(irt) = declared {
                    let span = binding.handler.span;
                    self.check_interrupt_with_type(&[(irt, span)], &w, WITH, errors);
                } else if let ExprKind::Ident(name) = &binding.handler.kind {
                    // `ro h = effect E { ... }` bound to a name: the literal's
                    // sites, while the name still refers to it.
                    let lit = self.handler_lit_bindings.borrow().iter().rev()
                        .find(|(n, _)| n == name).map(|(_, id)| *id);
                    if let Some(sites) = lit.and_then(|id| self.handler_lit_sites.borrow().get(&id).cloned()) {
                        self.check_interrupt_with_type(&sites, &w, WITH, errors);
                    }
                }
            }
        }
    }

    /// The type of the `with` block's body, or `None` when it is not a value
    /// position (no trailing expression) or its type is not known here.
    fn with_body_type(&self, body: &Block, scope: &HashMap<String, TypeRef>) -> Option<TypeRef> {
        let t = body.trailing.as_deref()?;
        self.infer_expr_type(t, &self.scope_with_block_lets(body, scope))
    }

    /// D523 §2: peel a handler value's type to the bare `fn` type it stands
    /// for -- a `TypeRef::Func`, a fn-pointer (`*fn(...)`, D216/D353), or a
    /// declared fn-newtype/alias chain (`type Handler = fn(int) -> str`),
    /// instantiated (`Handler[Io]`, D493 §2). `None` when the type is not
    /// (transitively) Func-shaped at all.
    fn peel_handler_fn_type(&self, tr: &TypeRef, depth: u32) -> Option<TypeRef> {
        if depth > 16 {
            return None;
        }
        match tr {
            TypeRef::Func { .. } => Some(tr.clone()),
            TypeRef::Readonly(inner, _)
            | TypeRef::Mut(inner, _)
            | TypeRef::Uninit(inner, _)
            | TypeRef::Ref(inner, _)
            | TypeRef::Pointer(inner, _) => self.peel_handler_fn_type(inner, depth + 1),
            TypeRef::Named { path, generics, span } if generics.is_empty() => {
                let n = path.last()?;
                match self.fn_type_decl_at(n, *span).map(|td| &td.kind) {
                    Some(TypeDeclKind::Newtype(inner)) | Some(TypeDeclKind::Alias(inner)) => {
                        self.peel_handler_fn_type(inner, depth + 1)
                    }
                    _ => None,
                }
            }
            // Plan 279 Э1.г (D493 §2): an instantiated fn-shaped named type.
            TypeRef::Named { .. } => {
                let f = self.fn_alias_expand(tr, depth)?;
                self.peel_handler_fn_type(&f, depth + 1)
            }
            _ => None,
        }
    }

    /// D523 §2: the handler value of a `with` binding that is neither a D31
    /// lambda nor a handler literal. One code per cause, in the order of the
    /// decision's table: TYPE, OP, SIG, INTERRUPT.
    pub(super) fn check_handler_value(
        &self,
        binding: &crate::ast::WithBinding,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        // Kill switch `NOVA_KILL_D523_HANDLER_VALUE=1` removes the check
        // whole (proof both ways, as NOVA_KILL_1409).
        if std::env::var_os("NOVA_KILL_D523_HANDLER_VALUE").is_some() {
            return;
        }
        // A lambda and a literal keep their own D31/D87 diagnostics.
        match &binding.handler.kind {
            ExprKind::ClosureLight { .. }
            | ExprKind::Lambda { .. }
            | ExprKind::HandlerLit { .. }
            | ExprKind::ProtocolLit { .. } => return,
            _ => {}
        }
        // `ro h = effect E { ... }` behind a name: judged by the literal's
        // own sites in `check_with_interrupt` (D87).
        if let ExprKind::Ident(name) = &binding.handler.kind {
            if self.handler_lit_bindings.borrow().iter().any(|(n, _)| n == name) {
                return;
            }
        }
        let hty = self.infer_expr_type(&binding.handler, scope);
        // A value typed `Effect[E]` / `Effect[E, IRT]` is used as is (D87, R1).
        if hty.as_ref().is_some_and(|t| declared_irt(t).is_some()) {
            return;
        }
        let Some(sig) = hty.as_ref().and_then(|t| self.peel_handler_fn_type(t, 0)) else {
            errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_VALUE_TYPE] the handler value has type `{}`, which is neither a \
                     lambda, nor a handler literal, nor `Effect[..]`, nor a function (D523). A \
                     `with` handler is one of: `|p| body` (D31), `effect E {{ .. }}`, a value of \
                     type `Effect[E]` / `Effect[E, IRT]` (D87), or a function value handling an \
                     effect with exactly one operation.",
                    hty.as_ref().map(typeref_display).unwrap_or_else(|| "<unknown>".into())
                ),
                binding.handler.span,
            ));
            return;
        };
        let TypeRef::Named { path, generics, .. } = &binding.effect else { return };
        let Some(eff) = path.last() else { return };
        let Some(td) = self.types_get_here(eff) else { return };
        let crate::ast::TypeDeclKind::Effect(methods) = &td.kind else { return };
        if methods.len() != 1 {
            errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_VALUE_OP] a function value handles an effect with exactly one \
                     operation; `{eff}` declares {} (D523). Use a handler literal \
                     `effect {eff} {{ .. }}`.",
                    methods.len()
                ),
                binding.handler.span,
            ));
            return;
        }
        let op = &methods[0];
        // The op's signature is declared over the effect's own generic
        // parameters; the binding instantiates them (`with Fail[int] = h`).
        let mut subst: HashMap<String, TypeRef> = HashMap::new();
        for (g, a) in td.generics.iter().zip(generics.iter()) {
            subst.insert(g.name.clone(), a.clone());
        }
        // An arg the binding did not instantiate stays a generic parameter:
        // `resolved_cat_of` collapses it to `Any`, so the pair stays permissive.
        let mut gs: crate::types::GenericScope = HashMap::new();
        for g in &td.generics {
            gs.insert(g.name.clone(), g.clone());
        }
        let op_params: Vec<TypeRef> =
            op.params.iter().map(|p| subst_typeref(&p.ty, &subst)).collect();
        let TypeRef::Func { params: fn_params, return_type: fn_ret, .. } = &sig else { return };
        if fn_params.len() != op_params.len() {
            errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_VALUE_SIG] the handler function takes {} parameter(s), but the \
                     operation `{eff}.{}` passes {} (D523).",
                    fn_params.len(),
                    op.name,
                    op_params.len()
                ),
                binding.handler.span,
            ));
            return;
        }
        for (i, (fp, opp)) in fn_params.iter().zip(op_params.iter()).enumerate() {
            let fcat = self.resolved_cat_of(fp, &gs);
            let ocat = self.resolved_cat_of(opp, &gs);
            if !cat_compatible_rt(&fcat, &ocat) {
                errors.push(Diagnostic::new(
                    format!(
                        "[E_HANDLER_VALUE_SIG] parameter {} of the handler function has type \
                         `{}`, but the operation `{eff}.{}` passes `{}` (D523).",
                        i + 1,
                        typeref_display(fp),
                        op.name,
                        typeref_display(opp)
                    ),
                    binding.handler.span,
                ));
                return;
            }
        }
        // The usual fn-type compatibility for results: `never` (the bottom,
        // D26) and `any` collapse to `Any` in `resolved_cat_of`, so a
        // never-returning handler fits any operation and vice versa.
        let unit = TypeRef::Unit(binding.handler.span);
        let f_ret = fn_ret.as_deref().unwrap_or(&unit);
        let o_ret = op.return_type.as_ref().map(|t| subst_typeref(t, &subst));
        let o_ret = o_ret.as_ref().unwrap_or(&unit);
        if !cat_compatible_rt(&self.resolved_cat_of(f_ret, &gs), &self.resolved_cat_of(o_ret, &gs)) {
            errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_VALUE_SIG] the handler function returns `{}`, but the operation \
                     `{eff}.{}` returns `{}` (D523).",
                    typeref_display(f_ret),
                    op.name,
                    typeref_display(o_ret)
                ),
                binding.handler.span,
            ));
            return;
        }
        // D523 §4: `interrupt` in the body of the precomputed function. The
        // body is judged where it is visible: the fn expression itself, or a
        // name it is bound to (via `note_handler_binding`).
        let spans = match &binding.handler.kind {
            ExprKind::ClosureFull(sb) => {
                let mut out = Vec::new();
                match &sb.body {
                    crate::ast::FnBody::Expr(e) => interrupt_spans(e, &mut out),
                    crate::ast::FnBody::Block(b) => interrupt_spans_block(b, &mut out),
                    crate::ast::FnBody::External => {}
                }
                out
            }
            ExprKind::Ident(name) => self.handler_fn_sites.borrow().iter().rev()
                .find(|(n, _)| n == name).map(|(_, s)| s.clone()).unwrap_or_default(),
            _ => Vec::new(),
        };
        if let Some(span) = spans.first() {
            errors.push(Diagnostic::new(
                "[E_INTERRUPT_IN_HANDLER_VALUE] `interrupt` in the body of a precomputed \
                 function used as a handler value (D523 §4): the function may be called \
                 outside the `with` block, and the resume point belongs to the block. Use a \
                 lambda or a handler literal for an interrupting handler."
                    .to_string(),
                *span,
            ));
        }
    }


    /// A handler literal in the return position of a factory: the declared
    /// `Effect[E]` / `Effect[E, IRT]` must cover what the literal interrupts with.
    pub(super) fn check_handler_factory(
        &self,
        value: &Expr,
        ret: &TypeRef,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let ExprKind::HandlerLit { effect_name, methods } = &value.kind else { return };
        let TypeRef::Named { generics, .. } = ret else { return };
        let Some(irt) = declared_irt(ret) else { return };
        let sites: Sites = self.interrupt_sites(effect_name, methods, scope)
            .into_iter()
            .filter(|(t, _)| !absorbs(t))
            .collect();
        let Some((first, span)) = sites.first() else { return };
        if matches!(irt.peel_view(), ResolvedType::Never) {
            errors.push(Diagnostic::new(
                format!(
                    "[E_EFFECT_NEVER_INTERRUPTS] handler interrupts with `{}`, but the \
                     function is declared `-> {}`. `Effect[E]` is `Effect[E, never]`: a \
                     handler that interrupts declares its interrupt type (D87).",
                    type_name(first),
                    typeref_display(ret)
                ),
                *span,
            ));
            return;
        }
        // The factory names the interrupt type: every `with` over this handler yields it.
        let [_, irt_ref] = generics.as_slice() else { return };
        self.check_interrupt_with_type(&sites, irt_ref, FACTORY, errors);
    }

    /// From the `HandlerLit` arm: a literal's interrupt sites, by its id.
    pub(super) fn note_handler_literal(
        &self,
        e: &Expr,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let ExprKind::HandlerLit { effect_name, methods } = &e.kind else { return };
        let sites = self.interrupt_sites(effect_name, methods, scope);
        if e.id.is_set() {
            self.handler_lit_sites.borrow_mut().insert(e.id, sites.clone());
        }
        // D87: several `interrupt` of one literal share one interrupt type,
        // wherever the literal is then used.
        self.check_interrupt_join(&sites, e.span, errors);
    }

    /// From the `let` statement: the name a handler literal is bound to.
    pub(super) fn note_handler_binding(
        &self,
        decl: &crate::ast::LetDecl,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(name) = pattern_simple_name(&decl.pattern) else { return };
        // `ro h = a`: the name refers to what `a` refers to.
        if let ExprKind::Ident(from) = &decl.value.kind {
            let lit = self.handler_lit_bindings.borrow().iter().rev()
                .find(|(n, _)| n == from).map(|(_, id)| *id);
            if let Some(lit) = lit {
                self.handler_lit_bindings.borrow_mut().push((name.clone(), lit));
            }
            // D523 §4: the name follows a precomputed fn the way it follows
            // a literal, so a `with` over the name judges the same body.
            let fn_sites = self.handler_fn_sites.borrow().iter().rev()
                .find(|(n, _)| n == from).cloned();
            if let Some((_, spans)) = fn_sites {
                self.handler_fn_sites.borrow_mut().push((name, spans));
            }
            return;
        }
        let ExprKind::HandlerLit { effect_name, methods } = &decl.value.kind else {
            // D523 §4: the `interrupt` sites of a precomputed fn bound to a
            // name, for the `with` that installs the name as a handler value.
            if let ExprKind::ClosureFull(sb) = &decl.value.kind {
                let mut spans = Vec::new();
                match &sb.body {
                    crate::ast::FnBody::Expr(e) => interrupt_spans(e, &mut spans),
                    crate::ast::FnBody::Block(b) => interrupt_spans_block(b, &mut spans),
                    crate::ast::FnBody::External => {}
                }
                self.handler_fn_sites.borrow_mut().push((name, spans));
            }
            return;
        };
        // `ro h Effect[E, T] = effect E { ... interrupt v ... }`: judged as a factory is.
        if let Some(irt) = decl.ty.as_ref().and_then(declared_irt) {
            if matches!(irt.peel_view(), ResolvedType::Never) {
                if let Some((ty, span)) = self.interrupt_sites(effect_name, methods, scope).into_iter().find(|(t, _)| !absorbs(t)) {
                    errors.push(Diagnostic::new(
                        format!(
                            "[E_EFFECT_NEVER_INTERRUPTS] handler interrupts with `{}`, but the \
                             binding is declared `{}`. `Effect[E]` is `Effect[E, never]`: a \
                             handler that interrupts declares its interrupt type (D87).",
                            type_name(&ty),
                            typeref_display(decl.ty.as_ref().unwrap())
                        ),
                        span,
                    ));
                }
            } else if !absorbs(&irt) {
                let TypeRef::Named { generics, .. } = decl.ty.as_ref().unwrap() else { return };
                let Some(irt_ref) = generics.get(1) else { return };
                let sites: Sites = self.interrupt_sites(effect_name, methods, scope)
                    .into_iter()
                    .filter(|(t, _)| !absorbs(t))
                    .collect();
                self.check_interrupt_with_type(&sites, irt_ref, BINDING, errors);
            }
        }
        if decl.value.id.is_set() {
            self.handler_lit_bindings.borrow_mut().push((name, decl.value.id));
        }
    }

    /// №2358, D61 §7: after `return v` or `interrupt v` in the same branch of a
    /// handler operation, code is refused. Each handler literal is judged once,
    /// here, where the checker reaches it.
    pub(super) fn check_handler_dead_code(&self, methods: &[crate::ast::HandlerMethod]) -> Vec<Diagnostic> {
        fn stmt_exits(s: &Stmt) -> bool {
            match s {
                Stmt::Return { .. } | Stmt::Throw { .. } => true,
                Stmt::Expr(e) => expr_diverges(e),
                _ => false,
            }
        }
        fn stmt_span(s: &Stmt) -> Option<crate::diag::Span> {
            match s {
                Stmt::Expr(e) => Some(e.span),
                Stmt::Let(d) => Some(d.value.span),
                Stmt::Return { span, .. } | Stmt::Throw { span, .. } => Some(*span),
                Stmt::Break { span, .. } | Stmt::Continue(span) => Some(*span),
                _ => None,
            }
        }
        fn block(b: &Block, out: &mut Vec<Diagnostic>) {
            for (i, s) in b.stmts.iter().enumerate() {
                if stmt_exits(s) {
                    let next = b.stmts.get(i + 1).and_then(stmt_span)
                        .or_else(|| b.trailing.as_deref().map(|t| t.span));
                    if let Some(span) = next {
                        out.push(Diagnostic::new(
                            "[E_HANDLER_DEAD_CODE] code after `return` or `interrupt` in the \
                             same branch of a handler operation is unreachable (D61 §7)."
                                .to_string(),
                            span,
                        ));
                    }
                    return;
                }
                match s {
                    Stmt::Expr(e) => expr(e, out),
                    Stmt::Throw { value, .. } => expr(value, out),
                    Stmt::Let(d) => expr(&d.value, out),
                    _ => {}
                }
            }
            if let Some(t) = &b.trailing {
                expr(t, out);
            }
        }
        fn expr(e: &Expr, out: &mut Vec<Diagnostic>) {
            match &e.kind {
                ExprKind::Block(b) => block(b, out),
                ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                    block(then, out);
                    match else_ {
                        Some(ElseBranch::Block(b)) => block(b, out),
                        Some(ElseBranch::If(x)) => expr(x, out),
                        None => {}
                    }
                }
                ExprKind::Match { arms, .. } => {
                    for arm in arms {
                        match &arm.body {
                            MatchArmBody::Expr(x) => expr(x, out),
                            MatchArmBody::Block(b) => block(b, out),
                        }
                    }
                }
                // A nested literal is judged by its own visit.
                ExprKind::HandlerLit { .. } | ExprKind::ProtocolLit { .. } => {}
                _ => {}
            }
        }
        let mut out = Vec::new();
        for m in methods {
            match &m.body {
                HandlerMethodBody::Expr(e) => expr(e, &mut out),
                HandlerMethodBody::Block(b) => block(b, &mut out),
            }
        }
        out
    }
}
