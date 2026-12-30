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
            let ty = site_value_type(env, v, scope)
                .or_else(|| matches!(v.kind, ExprKind::UnitLit).then_some(TypeRef::Unit(v.span)))
                .map(|tr| ResolvedType::from_type_ref(&env.spell_through_aliases(&tr)))
                .unwrap_or(ResolvedType::Any);
            out.push((ty, e.span));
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
        ExprKind::Interrupt(None) => out.push((ResolvedType::Unit, e.span)),
        _ => {}
    }
}

/// The operation scope knows the receiver's type. Use the ordinary method
/// result channel for calls that expression inference cannot type.
fn site_value_type(
    env: &TypeCheckCtx,
    value: &Expr,
    scope: &HashMap<String, TypeRef>,
) -> Option<TypeRef> {
    env.infer_expr_type(value, scope)
        .or_else(|| env.infer_method_call_channel_type(value, scope, &GenericScope::new()))
}

fn sites_block(
    env: &TypeCheckCtx,
    b: &Block,
    scope: &HashMap<String, TypeRef>,
    out: &mut Sites,
) {
    let mut hidden = scope.clone();
    for s in &b.stmts {
        match s {
            Stmt::Expr(e) => sites(env, e, &hidden, out),
            Stmt::Throw { value, .. } => sites(env, value, &hidden, out),
            Stmt::Let(d) => {
                sites(env, &d.value, &hidden, out);
                let local = pattern_simple_name(&d.pattern).zip(
                    d.ty.clone().or_else(|| site_value_type(env, &d.value, &hidden)),
                );
                if let Some((name, ty)) = local {
                    hidden.insert(name, ty);
                } else {
                    env.infer_block_local(d, &mut hidden);
                }
            }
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

/// The op's own parameters are typed by the effect declaration (D61 §11);
/// they are not in the outer scope, and an outer name of the same sign must
/// not be seen. A parameter the declaration does not type stays unknown.
fn op_scope(
    scope: &HashMap<String, TypeRef>,
    env: &TypeCheckCtx,
    effect: &str,
    generics: &[TypeRef],
    m: &crate::ast::HandlerMethod,
) -> HashMap<String, TypeRef> {
    let mut s = scope.clone();
    for (i, p) in m.params.iter().enumerate() {
        s.remove(&p.name);
        if let Some(ty) = declared_param_type(env, effect, &m.name, i, generics) {
            s.insert(p.name.clone(), ty);
        }
    }
    s
}

fn declared_param_type(
    env: &TypeCheckCtx,
    effect: &str,
    op: &str,
    i: usize,
    generics: &[TypeRef],
) -> Option<TypeRef> {
    let td = env.types_get_here(effect)?;
    let crate::ast::TypeDeclKind::Effect(methods) = &td.kind else { return None };
    let declared = methods.iter().find(|m| m.name == op)?.params.get(i).map(|p| p.ty.clone())?;
    Some(instantiated(declared, &td.generics, generics))
}

/// The operation parameter as the literal instantiates the effect: a type
/// parameter of the declaration takes the literal's own argument for it --
/// `effect Fail[int] { fail(e) -> never { interrupt e } }` types `e` as `int`
/// (D61 §11). An argument the literal does not write leaves the type as
/// declared.
fn instantiated(
    ty: TypeRef,
    params: &[crate::ast::GenericParam],
    args: &[TypeRef],
) -> TypeRef {
    if params.is_empty() || args.is_empty() {
        return ty;
    }
    let subst: HashMap<String, TypeRef> = params
        .iter()
        .zip(args.iter())
        .map(|(p, a)| (p.name.clone(), a.clone()))
        .collect();
    super::subst_typeref(&ty, &subst)
}

/// `Effect[E, IRT]` -> `IRT`; a bare `Effect[E]` is `Effect[E, never]` (D87).
fn declared_irt(tr: &TypeRef) -> Option<ResolvedType> {
    let TypeRef::Named { path, generics, .. } = tr.strip_modifiers() else { return None };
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

/// A parameter of a lambda written as a handler, with the type it declares
/// (`None` in an untyped `|e|`).
struct LambdaParamRef<'a> {
    name: &'a str,
    ty: Option<&'a TypeRef>,
    span: crate::diag::Span,
}

/// The parameters of the three lambda forms; `None` for any other handler.
fn lambda_params(h: &Expr) -> Option<Vec<LambdaParamRef<'_>>> {
    let params = match &h.kind {
        ExprKind::ClosureLight { params, .. } => params.iter()
            .map(|p| LambdaParamRef { name: &p.name, ty: None, span: p.span })
            .collect::<Vec<_>>(),
        ExprKind::ClosureFull(sb) => sb.params.iter()
            .map(|p| LambdaParamRef { name: &p.name, ty: Some(&p.ty), span: p.span })
            .collect::<Vec<_>>(),
        ExprKind::Lambda { params, .. } => params.iter()
            .map(|p| LambdaParamRef { name: &p.name, ty: p.ty.as_ref(), span: p.span })
            .collect::<Vec<_>>(),
        _ => return None,
    };
    Some(params)
}

/// The return type a lambda declares: the `fn(..) -> R` form, or the old
/// typed lambda. `None` for an untyped `|e|`, whose type is its body's.
fn lambda_return(h: &Expr) -> Option<&TypeRef> {
    match &h.kind {
        ExprKind::ClosureFull(sb) => sb.return_type.as_ref(),
        ExprKind::Lambda { return_type, .. } => return_type.as_ref(),
        _ => None,
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn op_names(ops: &[crate::ast::EffectMethod]) -> String {
    ops.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Registry 221.1 №2562 (D523 §2a): whether a handler body reads one of the
/// operation's own parameters: the name is free in the body. A binding of the
/// same name inside it (`ro e = ..`, a nested closure's `|e|`) is not a read.
fn reads_param(free: &HashSet<String>, names: &[String]) -> Option<String> {
    names.iter().find(|n| free.contains(*n)).cloned()
}

fn free_names_block(b: &Block) -> HashSet<String> {
    let mut free = HashSet::new();
    super::capture_scan_block(b, &mut HashSet::new(), &mut free);
    free
}

fn free_names_expr(e: &Expr) -> HashSet<String> {
    let mut free = HashSet::new();
    super::capture_scan_expr(e, &mut HashSet::new(), &mut free);
    free
}

/// The first parameter a handler literal's operations read, when any.
fn literal_reads(methods: &[crate::ast::HandlerMethod]) -> Option<String> {
    for m in methods {
        let names: Vec<String> = m.params.iter().map(|p| p.name.clone()).collect();
        let free = match &m.body {
            HandlerMethodBody::Expr(e) => free_names_expr(e),
            HandlerMethodBody::Block(b) => free_names_block(b),
        };
        if let Some(p) = reads_param(&free, &names) {
            return Some(p);
        }
    }
    None
}

/// The first parameter an untyped `|e| body` reads, when any.
fn light_reads(params: &[crate::ast::ClosureLightParam], body: &crate::ast::ClosureBody) -> Option<String> {
    let names: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
    let free = match body {
        crate::ast::ClosureBody::Expr(e) => free_names_expr(e),
        crate::ast::ClosureBody::Block(b) => free_names_block(b),
    };
    reads_param(&free, &names)
}

/// `(value E)` -- the operation's parameters as declared.
fn op_signature(op: &crate::ast::EffectMethod) -> String {
    let params: Vec<String> = op.params.iter()
        .map(|p| format!("{} {}", p.name, typeref_display(&p.ty)))
        .collect();
    format!("({})", params.join(", "))
}

impl<'a> TypeCheckCtx<'a> {
    /// Keep a literal's checked interrupt contract when the value is bound
    /// locally, passed to another function, or returned from a factory.
    pub(super) fn inferred_handler_literal_type(&self, expr: &Expr) -> Option<TypeRef> {
        let ExprKind::HandlerLit { effect_name, generics, .. } = &expr.kind else { return None };
        let checked = self.handler_lit_sites.borrow();
        let sites = checked.get(&expr.id)?;
        let effect = TypeRef::Named {
            path: effect_name.clone(),
            generics: generics.clone(),
            span: expr.span,
        };
        let mut args = vec![effect];
        if let Some((ty, span)) = sites.iter().find(|(ty, _)| !matches!(ty.peel_view(), ResolvedType::Never)) {
            args.push(Self::resolved_to_typeref_tp(ty, *span)
                .unwrap_or_else(|| prim_ref("any", *span)));
        }
        Some(TypeRef::Named { path: vec!["Effect".into()], generics: args, span: expr.span })
    }

    /// Every `interrupt v` of a handler literal. Empty = the literal never interrupts.
    fn interrupt_sites(
        &self,
        effect_name: &[String],
        generics: &[TypeRef],
        methods: &[crate::ast::HandlerMethod],
        scope: &HashMap<String, TypeRef>,
    ) -> Sites {
        let mut out = Vec::new();
        let effect = effect_name.last().map(String::as_str).unwrap_or("");
        for m in methods {
            let s = op_scope(scope, self, effect, generics, m);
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
        let w = self.spell_through_aliases(w);
        let w_rt = ResolvedType::from_type_ref(&w);
        if absorbs(&w_rt) {
            return;
        }
        for (ty, span) in sites.iter().filter(|(t, _)| !absorbs(t)) {
            if !cat_compatible_rt(ty.peel_view(), w_rt.peel_view()) {
                errors.push(Diagnostic::new(
                    format!(
                        "[E_INTERRUPT_WITH_TYPE] `interrupt` value has type `{}`, but {} \
                         `{}`. The value of `interrupt` is the result of the whole `with` \
                         block, not of the operation (D61 §6, D87).",
                        type_name(ty),
                        yields,
                        typeref_display(&w)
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

    /// D61 §8 and D87: the normal tail and the handlers share one result.
    /// A divergent tail leaves the result to the interrupt paths.
    pub(super) fn check_with_result(
        &self,
        bindings: &[crate::ast::WithBinding],
        body_type: Option<TypeRef>,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<TypeRef> {
        let body_type = body_type?;
        let diverges = type_ref_is_never(&self.spell_through_aliases(&body_type));
        let mut interrupt_type = None;
        for binding in bindings {
            let sites = self.with_interrupt_sites(binding, scope);
            if diverges {
                for (ty, span) in sites {
                    if matches!(ty.peel_view(), ResolvedType::Never) {
                        continue;
                    }
                    if matches!(ty.peel_view(), ResolvedType::Any) {
                        return None;
                    }
                    if let Some(result) = &interrupt_type {
                        self.check_interrupt_with_type(&[(ty, span)], result, WITH, errors);
                    } else {
                        interrupt_type = Some(Self::resolved_to_typeref_tp(&ty, span)?);
                    }
                }
            } else {
                self.check_interrupt_with_type(&sites, &body_type, WITH, errors);
            }
        }
        Some(interrupt_type.unwrap_or(body_type))
    }

    fn with_interrupt_sites(
        &self,
        binding: &crate::ast::WithBinding,
        scope: &HashMap<String, TypeRef>,
    ) -> Sites {
        let named = self.header_named_payload(binding);
        let handler = &binding.handler;
        if let ExprKind::HandlerLit { effect_name, generics, methods } = &handler.kind {
            let bare = generics.is_empty() && effect_name.last().map(String::as_str) == Some("Fail");
            if bare && named.is_none() && literal_reads(methods).is_some() {
                // D523 §2a leaves call-origin payloads erased.
                return vec![(ResolvedType::Any, handler.span)];
            }
            let args = if bare { named.as_slice() } else { generics.as_slice() };
            return self.interrupt_sites(effect_name, args, methods, scope);
        }
        if let Some(params) = lambda_params(handler) {
            let mut local = scope.clone();
            let operation = Self::typeref_named_base(&binding.effect)
                .and_then(|effect| self.types_get_here(effect))
                .and_then(|td| match &td.kind {
                    TypeDeclKind::Effect(ops) if ops.len() == 1 => Some((td, &ops[0])),
                    _ => None,
                });
            for (index, param) in params.iter().enumerate() {
                local.remove(param.name);
                let ty = param.ty.cloned().or_else(|| {
                    let (td, op) = operation?;
                    let declared = &op.params.get(index)?.ty;
                    let TypeRef::Named { generics, .. } = &binding.effect else { return None };
                    let args = if generics.is_empty() { named.as_slice() } else { generics };
                    let ty = instantiated(declared.clone(), &td.generics, args);
                    let unbound: HashSet<_> = td.generics.iter().skip(args.len())
                        .map(|p| p.name.clone()).collect();
                    (!typeref_mentions_any(&ty, &unbound)).then_some(ty)
                });
                if let Some(ty) = ty {
                    local.insert(param.name.to_string(), ty);
                } else {
                    local.insert(local_shadow_key(param.name), TypeRef::Unit(param.span));
                }
            }
            let mut found = Vec::new();
            match &handler.kind {
                ExprKind::ClosureLight { body: ClosureBody::Expr(e), .. }
                | ExprKind::Lambda { body: e, .. } => sites(self, e, &local, &mut found),
                ExprKind::ClosureLight { body: ClosureBody::Block(b), .. } => {
                    sites_block(self, b, &local, &mut found);
                }
                ExprKind::ClosureFull(sb) => match &sb.body {
                    FnBody::Expr(e) => sites(self, e, &local, &mut found),
                    FnBody::Block(b) => sites_block(self, b, &local, &mut found),
                    FnBody::External => {}
                },
                _ => unreachable!("lambda_params only accepts lambda expressions"),
            }
            return found;
        }

        // An explicitly declared IRT speaks for an opaque handler value. A
        // locally bound literal can also contribute its own interrupt sites.
        let irt = self.handler_value_type(handler, scope).as_ref().and_then(declared_irt);
        if let ExprKind::Ident(name) = &handler.kind {
            if self.named_bare_literal_reads(binding).is_some() {
                return vec![(ResolvedType::Any, handler.span)];
            }
            let lit = self.handler_lit_bindings.borrow().iter().rev()
                .find(|(n, _)| n == name).map(|(_, id)| *id);
            if let Some(sites) = lit.and_then(|id| self.handler_lit_sites.borrow().get(&id).cloned()) {
                if irt.as_ref().filter(|ty| !absorbs(ty)).is_none_or(|ty| {
                    sites.iter().any(|(site, _)| site.peel_view() == ty.peel_view())
                        && sites.iter().all(|(site, _)| {
                            matches!(site.peel_view(), ResolvedType::Never)
                                || site.peel_view() == ty.peel_view()
                        })
                }) {
                    return sites;
                }
            }
        }
        irt.map(|irt| vec![(irt, handler.span)])
            .unwrap_or_else(|| vec![(ResolvedType::Any, handler.span)])
    }

    pub(super) fn with_body_type(&self, body: &Block, scope: &HashMap<String, TypeRef>) -> Option<TypeRef> {
        if with_body_exits(body) {
            return Some(prim_ref("never", body.span));
        }
        match body.trailing.as_deref() {
            Some(t) if matches!(t.kind, ExprKind::UnitLit) => Some(TypeRef::Unit(t.span)),
            Some(t) => self.infer_expr_type(t, scope),
            None => Some(TypeRef::Unit(body.span)),
        }
    }

    /// D523 §2: the handler value of a `with` binding that is neither a D31
    /// lambda nor a handler literal must be a value of type `Effect[..]`.
    /// Anything else is one refusal, before code generation: a value of
    /// another type, a function (one bound before the block, a fn-typed
    /// parameter, a type parameter -- D523 does not admit a function as a
    /// handler) and a value whose type was erased.
    pub(super) fn check_handler_value(
        &self,
        binding: &crate::ast::WithBinding,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        if matches!(&binding.effect, TypeRef::Named { path, .. }
            if path.last().is_some_and(|name| name == "Detach"))
        {
            errors.push(Diagnostic::new(
                "[E_DETACH_HANDLER_UNSUPPORTED] `with Detach` cannot install a handler: \
                 `Detach` is a static permission (D50, D414 §2).".to_string(),
                binding.handler.span,
            ));
            return;
        }

        // A lambda and a literal keep their own D31/D87 diagnostics. The
        // typed `fn(p) body` written here is a lambda too: code generation
        // desugars a ClosureFull on this spot into a handler literal, as it
        // does a ClosureLight.
        match &binding.handler.kind {
            ExprKind::ClosureLight { .. }
            | ExprKind::ClosureFull(_)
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
        let hty = self.handler_value_type(&binding.handler, scope);
        // A value typed `Effect[E]` / `Effect[E, IRT]` is used as is (D87, R1).
        if hty.as_ref().is_some_and(|t| declared_irt(t).is_some()) {
            return;
        }
        errors.push(Diagnostic::new(
            format!(
                "[E_HANDLER_VALUE_TYPE] the handler value has type `{}`, which is neither a \
                 lambda, nor a handler literal, nor `Effect[..]` (D523). A `with` handler is \
                 one of: `|p| body` (D31), `effect E {{ .. }}`, a value of type `Effect[E]` / \
                 `Effect[E, IRT]` (D87). A function is not a handler: write a handler literal \
                 and pass it as `Effect[E]`.",
                hty.as_ref().map(typeref_display).unwrap_or_else(|| "<unknown>".into())
            ),
            binding.handler.span,
        ));
    }

    /// D289: the header names an effect in its own scope, even when the
    /// handler's type refers to a declaration in another module.
    pub(super) fn check_with_effect_visibility(
        &self,
        effect: &TypeRef,
        errors: &mut Vec<Diagnostic>,
    ) -> bool {
        let TypeRef::Named { path, span, .. } = effect else { return true };
        let Some((name, qualifier)) = path.split_last() else { return true };
        let name = self.type_names.written_name(name, *span);
        if self.type_names.resolve(name, qualifier, *span).is_some()
            || (qualifier.is_empty()
                && (BUILTIN_EFFECT_NAMES.contains(&name)
                    || crate::strict_effects::MARKER_EFFECTS.contains(&name)
                    || self.type_names.prelude_type(name, qualifier, *span)
                        .is_some_and(|decl| matches!(decl.kind, TypeDeclKind::Effect(_)))))
        {
            return true;
        }

        let written = qualifier.iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join(".");
        errors.push(Diagnostic::new(
            format!(
                "[E_WITH_UNKNOWN_EFFECT] `{written}` is not a visible effect in this `with` header. \
                 Check the spelling, import the effect by name, or use its qualified name (D289).",
            ),
            *span,
        ));
        false
    }

    /// Registry 221.1 №2653: the handler of a `with` binding must be a handler
    /// of the effect the binding names -- `with Fail[int] = h` takes a
    /// `Fail[int]` handler. `check_handler_value` asks only whether it is
    /// some `Effect[..]`: a literal or a value of another effect and another
    /// instantiation of the same one all passed, and at run time `throw` ran
    /// a foreign operation body or read the payload as another type. A
    /// lambda is the effect's one operation and carries its parameters
    /// (D31): an effect of another operation count, another arity and
    /// another declared parameter type are refused here too.
    pub(super) fn check_handler_effect(
        &self,
        binding: &crate::ast::WithBinding,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let TypeRef::Named { path: want_path, generics: want_args, .. } = &binding.effect else { return };
        let Some(want) = want_path.last() else { return };
        let h = &binding.handler;
        // A literal written here, or a name bound to one: the literal's own effect.
        let literal = match &h.kind {
            ExprKind::HandlerLit { effect_name, generics, .. } => {
                Some((effect_name.clone(), generics.clone()))
            }
            ExprKind::Ident(name) => self.handler_lit_bindings.borrow().iter().rev()
                .find(|(n, _)| n == name)
                .and_then(|(_, id)| self.handler_lit_effects.borrow().get(id).cloned()),
            _ => None,
        };
        if let Some((got_path, got_args)) = literal {
            self.check_same_effect(want, want_args, &got_path, &got_args, h.span, errors);
            return;
        }
        if let Some(params) = lambda_params(h) {
            self.check_handler_lambda(want, want_args, &params, lambda_return(h), h.span, errors);
            return;
        }
        // A value: `Effect[E, ..]` is a handler of `E`.
        let Some(ty) = self.handler_value_type(h, scope) else { return };
        if declared_irt(&ty).is_none() { return; }
        let TypeRef::Named { generics, .. } = &ty else { return };
        let Some(TypeRef::Named { path: got_path, generics: got_args, .. }) = generics.first() else {
            return;
        };
        self.check_same_effect(want, want_args, got_path, got_args, h.span, errors);
    }

    /// D523 §2a: the payload a `Fail` binding's header names once its block is
    /// walked -- the argument it wrote, or, for a header that wrote none, what
    /// the block bound it to.
    fn header_named_payload(&self, binding: &crate::ast::WithBinding) -> Option<TypeRef> {
        let TypeRef::Named { path, generics, .. } = &binding.effect else { return None };
        if path.len() != 1 || path[0] != "Fail" {
            return None;
        }
        generics.first().cloned().or_else(|| self.bound_header_payload())
    }

    /// Registry 221.1 №2562 (D523 §2a): the handler is a name bound to a `Fail`
    /// literal that wrote no type argument and reads its payload. Such a literal
    /// is compiled where it is written: no header gives its parameter a type.
    /// The name and the parameter read.
    fn named_bare_literal_reads(&self, binding: &crate::ast::WithBinding) -> Option<(String, String)> {
        let ExprKind::Ident(name) = &binding.handler.kind else { return None };
        let lit = self.handler_lit_bindings.borrow().iter().rev()
            .find(|(n, _)| n == name).map(|(_, id)| *id)?;
        let bare = self.handler_lit_effects.borrow().get(&lit)
            .is_some_and(|(_, generics)| generics.is_empty());
        if !bare {
            return None;
        }
        let param = self.handler_lit_reads.borrow().get(&lit)?.first().cloned()?;
        Some((name.clone(), param))
    }

    /// `E_HANDLER_PAYLOAD_UNTYPED`: a handler reads a payload that has no type
    /// where the handler is compiled. `named` is the payload the header names,
    /// when it names one.
    fn refuse_payload_untyped(
        &self,
        what: &str,
        param: &str,
        named: Option<&TypeRef>,
        span: crate::diag::Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        let text = match named {
            // The header names no payload type, and a `throw` of the block named none.
            None => format!(
                "[E_HANDLER_PAYLOAD_UNTYPED] the {what} reads the payload `{param}`, but this `with` \
                 header names no payload type and a `throw` of its block names no declared type. \
                 Name the argument in the header (`with Fail[T] = ..`), or remove the read (D523)."
            ),
            // The header names it here; a literal bound to a name is compiled elsewhere.
            Some(t) => format!(
                "[E_HANDLER_PAYLOAD_UNTYPED] the {what} reads the payload `{param}`, but is written \
                 without a type argument: bound to a name, it is compiled where it is written, and \
                 only this `with` header names the type (`{t}`). Write the argument in the literal \
                 (`effect Fail[{t}] {{ .. }}`), or write the literal at the `with` (D523).",
                t = typeref_display(t),
            ),
        };
        errors.push(Diagnostic::new(text, span));
    }

    /// `E_HANDLER_EFFECT_MISMATCH`: under a header that names no payload type, a
    /// handler is written for one instantiation. At run time the header takes
    /// every value that reaches it, and the handler would read another type.
    fn refuse_instantiated_handler(
        &self,
        what: &str,
        want: &str,
        arg: &TypeRef,
        span: crate::diag::Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        errors.push(Diagnostic::new(
            format!(
                "[E_HANDLER_EFFECT_MISMATCH] {what} is written for `{want}[{arg}]`, but this `with` \
                 names `{want}` with no payload type and no direct failure in its block names one. Write \
                 the argument in the `with` (`with {want}[{arg}] = ..`), or write the handler for \
                 bare `{want}` and leave the payload unread (D523).",
                arg = typeref_display(arg),
            ),
            span,
        ));
    }

    /// Registry 221.1 №2562 (D523 §2a, D65 rule 2): the handler of a `Fail`
    /// binding against the payload its header names once the block is walked.
    /// A header that wrote its argument was judged before the block; what is
    /// left for it is a literal without an argument, bound to a name, that
    /// reads the payload. A header that wrote no argument is judged here only:
    /// its payload is what the block bound it to, and a handler written for
    /// another instantiation, or one that reads a payload nobody named, is
    /// refused. A handler that reads nothing is lawful unnamed (D523 §2a).
    pub(super) fn check_handler_after_block(
        &self,
        binding: &crate::ast::WithBinding,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let TypeRef::Named { path, generics: want_args, .. } = &binding.effect else { return };
        if path.len() != 1 || path[0] != "Fail" {
            return;
        }
        let want = "Fail";
        let h = &binding.handler;
        // The argument the header wrote, else what the block bound it to.
        let named = want_args.first().cloned().or_else(|| self.bound_header_payload());
        if let Some((name, param)) = self.named_bare_literal_reads(binding) {
            let what = format!("handler literal bound to `{name}`");
            self.refuse_payload_untyped(&what, &param, named.as_ref(), h.span, errors);
            return;
        }
        if !want_args.is_empty() {
            return;
        }
        // D523 §2a: a read of an unnamed payload is refused for a failure
        // written in the block itself. One that comes from a called function
        // is not read here: its type is the callee's row, which this step
        // does not infer from.
        let unnamed_failure = self.header_has_unnamed_direct_failure();
        let args: Vec<TypeRef> = named.iter().cloned().collect();
        // A literal written here, or a name bound to one: the literal's own effect.
        let literal = match &h.kind {
            ExprKind::HandlerLit { effect_name, generics, .. } => {
                Some((effect_name.clone(), generics.clone()))
            }
            ExprKind::Ident(name) => self.handler_lit_bindings.borrow().iter().rev()
                .find(|(n, _)| n == name)
                .and_then(|(_, id)| self.handler_lit_effects.borrow().get(id).cloned()),
            _ => None,
        };
        if let Some((got_path, got_args)) = literal {
            let same_effect = got_path.last().map(String::as_str) == Some(want);
            match (same_effect, named.as_ref(), got_args.first()) {
                (false, _, _) => self.check_same_effect(want, &args, &got_path, &got_args, h.span, errors),
                (true, Some(t), Some(_)) => {
                    self.check_same_effect(want, std::slice::from_ref(t), &got_path, &got_args, h.span, errors)
                }
                (true, None, Some(g)) => {
                    self.refuse_instantiated_handler("the handler", want, g, h.span, errors)
                }
                // A literal without an argument, written here: its parameter takes
                // the header's payload in code generation -- when one was named.
                (true, None, None) if unnamed_failure => {
                    let ExprKind::HandlerLit { methods, .. } = &h.kind else { return };
                    if let Some(param) = literal_reads(methods) {
                        self.refuse_payload_untyped("handler literal", &param, None, h.span, errors);
                    }
                }
                (true, None, None) => {}
                (true, Some(_), None) => {}
            }
            return;
        }
        if let Some(params) = lambda_params(h) {
            let untyped = match &h.kind {
                ExprKind::ClosureLight { params: lp, body, .. } => light_reads(lp, body),
                _ => None,
            };
            match named.as_ref() {
                Some(t) => self.check_handler_lambda(
                    want, std::slice::from_ref(t), &params, lambda_return(h), h.span, errors),
                None => match params.iter().find(|p| p.ty.is_some()) {
                    // A typed parameter is a written instantiation.
                    Some(p) => self.refuse_instantiated_handler(
                        &format!("the lambda's parameter `{}`", p.name), want,
                        p.ty.as_ref().unwrap(), p.span, errors),
                    None => match untyped.filter(|_| unnamed_failure) {
                        Some(param) => self.refuse_payload_untyped(
                            "lambda", &param, None, h.span, errors),
                        None => self.check_handler_lambda(
                            want, &args, &params, lambda_return(h), h.span, errors),
                    },
                },
            }
            return;
        }
        // A value: `Effect[E, ..]` is a handler of `E`.
        let Some(ty) = self.handler_value_type(h, scope) else { return };
        if declared_irt(&ty).is_none() { return; }
        let TypeRef::Named { generics, .. } = &ty else { return };
        let Some(TypeRef::Named { path: got_path, generics: got_args, .. }) = generics.first() else {
            return;
        };
        let same_effect = got_path.last().map(String::as_str) == Some(want);
        match (same_effect, named.as_ref(), got_args.first()) {
            (false, _, _) => self.check_same_effect(want, &args, got_path, got_args, h.span, errors),
            (true, Some(t), Some(_)) => {
                self.check_same_effect(want, std::slice::from_ref(t), got_path, got_args, h.span, errors)
            }
            (true, None, Some(g)) => {
                self.refuse_instantiated_handler("the handler", want, g, h.span, errors)
            }
            (true, _, None) => {}
        }
    }

    /// The type of a handler value, its type aliases spelled through:
    /// `type H alias Effect[E, IRT]` is `Effect[E, IRT]` (D523 §1, D87).
    fn handler_value_type(&self, h: &Expr, scope: &HashMap<String, TypeRef>) -> Option<TypeRef> {
        self.infer_expr_type(h, scope).map(|t| self.spell_through_aliases(&t))
    }

    /// `E_HANDLER_EFFECT_MISMATCH` when a handler written for `got` is
    /// installed by a `with` that names `want`. A side that writes no type
    /// arguments constrains nothing -- `Effect[Fail]` bare is how the
    /// checker's channel carries many a value -- so two instantiations are
    /// told apart only when both name their arguments.
    fn check_same_effect(
        &self,
        want: &str,
        want_args: &[TypeRef],
        got_path: &[String],
        got_args: &[TypeRef],
        span: crate::diag::Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(got) = got_path.last() else { return };
        if got != want {
            errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_EFFECT_MISMATCH] the handler is written for effect `{got}`, but this \
                     `with` names `{want}`. A `with` installs a handler of its own effect (D523): \
                     `{want}` takes a handler of `{want}`.",
                ),
                span,
            ));
            return;
        }
        if want_args.is_empty() || got_args.is_empty() { return; }
        let differs = want_args.len() != got_args.len()
            || want_args.iter().zip(got_args.iter()).any(|(w, g)| !self.same_written_type(w, g));
        if !differs { return; }
        let shown = |args: &[TypeRef]| {
            format!("[{}]", args.iter().map(typeref_display).collect::<Vec<_>>().join(", "))
        };
        errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_EFFECT_MISMATCH] the handler is written for `{got}{}`, but this `with` \
                     names `{want}{}`: another instantiation of the effect. Write the handler for \
                     `{want}{}`, or name `{got}{}` in the `with` (D523).",
                    shown(got_args),
                    shown(want_args),
                    shown(want_args),
                    shown(got_args),
                ),
                span,
            ));
    }

    /// D31: the lambda written as the handler is the effect's one operation,
    /// and its parameters are that operation's, as the header instantiates it.
    fn check_handler_lambda(
        &self,
        effect: &str,
        args: &[TypeRef],
        params: &[LambdaParamRef<'_>],
        ret: Option<&TypeRef>,
        span: crate::diag::Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(td) = self.types_get_here(effect) else { return };
        let crate::ast::TypeDeclKind::Effect(ops) = &td.kind else { return };
        let [op] = ops.as_slice() else {
            errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_LAMBDA_SIGNATURE] a lambda is the handler of an effect with exactly \
                     one operation, and `{effect}` has {}: {}. Write a handler literal: `effect \
                     {effect} {{ .. }}` (D31).",
                    ops.len(),
                    op_names(ops),
                ),
                span,
            ));
            return;
        };
        if op.params.len() != params.len() {
            errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_LAMBDA_SIGNATURE] the lambda has {} parameter{}, but `{effect}.{}` \
                     declares {} parameter{}: {}. The lambda's parameters are the operation's \
                     parameters (D31).",
                    params.len(),
                    plural(params.len()),
                    op.name,
                    op.params.len(),
                    plural(op.params.len()),
                    op_signature(op),
                ),
                span,
            ));
            return;
        }
        // A parameter the lambda types is the operation's. A header that
        // leaves the effect's own parameter unbound (`with Fail = fn(e T) ..`)
        // types the operation with that parameter, and nothing is compared.
        let unbound: HashSet<String> = td.generics.iter().map(|g| g.name.clone()).collect();
        for (p, declared) in params.iter().zip(op.params.iter()) {
            let Some(written) = p.ty else { continue };
            let declared = instantiated(declared.ty.clone(), &td.generics, args);
            if typeref_mentions_any(&declared, &unbound) || self.same_written_type(&declared, written) {
                continue;
            }
            errors.push(Diagnostic::new(
                format!(
                    "[E_HANDLER_LAMBDA_SIGNATURE] the lambda declares `{}` as `{}`, but `{effect}.{}` \
                     declares `{}`. The lambda's parameters are the operation's parameters (D31).",
                    p.name,
                    typeref_display(written),
                    op.name,
                    typeref_display(&declared),
                ),
                p.span,
            ));
        }
        // D31: the return type a typed lambda declares is the operation's too, by
        // the rule that holds for a handler literal (D434). The checker did not
        // read it: `nova check` was green and the build died in C on the two C
        // types. An operation with no return type resumes with `()`.
        if let Some(written) = ret {
            let declared = op.return_type.as_ref()
                .map(|t| instantiated(t.clone(), &td.generics, args));
            let same = match &declared {
                Some(d) => !typeref_mentions_any(d, &unbound) && self.same_written_type(written, d),
                None => matches!(written, TypeRef::Unit(_)),
            };
            if !same {
                errors.push(Diagnostic::new(
                    format!(
                        "[E_HANDLER_LAMBDA_SIGNATURE] the lambda declares return type `{}`, but \
                         `{effect}.{}` declares `{}`. The lambda's return type is the operation's \
                         (D31).",
                        typeref_display(written),
                        op.name,
                        declared.as_ref().map(typeref_display).unwrap_or_else(|| "()".to_string()),
                    ),
                    span,
                ));
            }
        }
    }

    /// Two written types are one type: nominal by the last name segment --
    /// the checker's own name for a type -- through their aliases, `[]T`
    /// being `Vec[T]`; anything else compares exactly.
    fn same_written_type(&self, a: &TypeRef, b: &TypeRef) -> bool {
        let a = self.spell_through_aliases(a);
        let b = self.spell_through_aliases(b);
        match (&a, &b) {
            (TypeRef::Array(x, _), TypeRef::Named { path, generics, .. })
            | (TypeRef::Named { path, generics, .. }, TypeRef::Array(x, _))
                if path.last().is_some_and(|s| s == "Vec") =>
            {
                let [elem] = generics.as_slice() else { return false };
                self.same_written_type(x, elem)
            }
            (TypeRef::Array(x, _), TypeRef::Array(y, _)) => self.same_written_type(x, y),
            (
                TypeRef::Named { path: pa, generics: ga, .. },
                TypeRef::Named { path: pb, generics: gb, .. },
            ) => {
                pa.last() == pb.last()
                    && ga.len() == gb.len()
                    && ga.iter().zip(gb.iter()).all(|(x, y)| self.same_written_type(x, y))
            }
            _ => typeref_equal(&a, &b),
        }
    }




    /// Retain the checked IRT alongside the literal's effect identity.
    fn publish_handler_irt(&self, handler: &Expr, irt: &TypeRef, gs: &GenericScope) {
        let irt = Self::mark_type_params(
            ResolvedType::from_type_ref(&self.spell_through_aliases(irt)), gs);
        if absorbs(&irt) {
            return;
        }
        if let Some(ResolvedType::Named { args, .. }) =
            self.resolved_types_buf.borrow_mut().get_mut(&handler.id)
        {
            args.truncate(1);
            args.push(irt);
        }
    }

    /// A handler literal in the return position of a factory: the declared
    /// `Effect[E]` / `Effect[E, IRT]` must cover what the literal interrupts with.
    pub(super) fn check_handler_factory(
        &self,
        value: &Expr,
        ret: &TypeRef,
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let ExprKind::HandlerLit { effect_name, generics: lit_generics, methods } = &value.kind else { return };
        // Through a type alias: `type H alias Effect[E, IRT]` is `Effect[E, IRT]`.
        let spelled = self.spell_through_aliases(ret);
        let ret = &spelled;
        let TypeRef::Named { generics, .. } = ret.strip_modifiers() else { return };
        let Some(irt) = declared_irt(ret) else { return };
        let sites = self.interrupt_sites(effect_name, lit_generics, methods, scope);
        if matches!(irt.peel_view(), ResolvedType::Never) {
            let Some((first, span)) = sites.iter()
                .find(|(t, _)| !matches!(t.peel_view(), ResolvedType::Never)) else { return };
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
        self.publish_handler_irt(value, irt_ref, gs);
    }

    /// From the `HandlerLit` arm: a literal's interrupt sites, by its id.
    pub(super) fn note_handler_literal(
        &self,
        e: &Expr,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let ExprKind::HandlerLit { effect_name, generics, methods } = &e.kind else { return };
        if effect_name.last().is_some_and(|name| name == "Detach") {
            errors.push(Diagnostic::new(
                "[E_DETACH_HANDLER_UNSUPPORTED] `effect Detach` cannot construct a handler: \
                 `Detach` is a static permission (D50, D414 §2).".to_string(),
                e.span,
            ));
            return;
        }
        if e.id.is_set() {
            self.handler_lit_effects.borrow_mut()
                .insert(e.id, (effect_name.clone(), generics.clone()));
        }
        // №2562 (D523 §2a): what a `Fail` literal that wrote no argument reads
        // of its parameters -- installed by a name, it has no type for them.
        if e.id.is_set() && generics.is_empty() && effect_name.last().map(String::as_str) == Some("Fail") {
            if let Some(param) = literal_reads(methods) {
                self.handler_lit_reads.borrow_mut().insert(e.id, vec![param]);
            }
        }
        let sites = self.interrupt_sites(effect_name, generics, methods, scope);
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
        gs: &GenericScope,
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
            return;
        }
        let ExprKind::HandlerLit { effect_name, generics: lit_generics, methods } = &decl.value.kind else { return };
        // `ro h Effect[E, T] = effect E { ... interrupt v ... }`: judged as a factory is.
        // Through a type alias: `type H alias Effect[E, IRT]` is `Effect[E, IRT]`.
        let spelled = decl.ty.as_ref().map(|t| self.spell_through_aliases(t));
        if let Some(irt) = spelled.as_ref().and_then(declared_irt) {
            if matches!(irt.peel_view(), ResolvedType::Never) {
                if let Some((ty, span)) = self.interrupt_sites(effect_name, lit_generics, methods, scope)
                    .into_iter().find(|(t, _)| !matches!(t.peel_view(), ResolvedType::Never))
                {
                    errors.push(Diagnostic::new(
                        format!(
                            "[E_EFFECT_NEVER_INTERRUPTS] handler interrupts with `{}`, but the \
                             binding is declared `{}`. `Effect[E]` is `Effect[E, never]`: a \
                             handler that interrupts declares its interrupt type (D87).",
                            type_name(&ty),
                            typeref_display(spelled.as_ref().unwrap())
                        ),
                        span,
                    ));
                }
            } else if !absorbs(&irt) {
                let TypeRef::Named { generics, .. } = spelled.as_ref().unwrap().strip_modifiers() else { return };
                let Some(irt_ref) = generics.get(1) else { return };
                let sites: Sites = self.interrupt_sites(effect_name, lit_generics, methods, scope)
                    .into_iter()
                    .filter(|(t, _)| !absorbs(t))
                    .collect();
                self.check_interrupt_with_type(&sites, irt_ref, BINDING, errors);
                self.publish_handler_irt(&decl.value, irt_ref, gs);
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
