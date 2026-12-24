//! D515. Check callers with a fresh nominal type for each declaration, carrying
//! precisely the bound's methods and indexed by the declaration's type arguments.
//! Only the implementation pass sees the representation. Both passes use the
//! regular checker, so overload selection, Self, and generic substitution apply
//! before the emitter sees a signature. No protocol value is introduced.

use super::*;
use crate::sig_registry::SigRegistry;

/// Only the checker constructs this path. Its arguments survive normal
/// substitution, so a call through T's bound can be forwarded without
/// deciding which implementation of the requirement will run.
pub(crate) const PROJECTION: &str = "<gen-result>";

pub(super) fn project(receiver: &TypeRef, method: &str, result: TypeRef) -> TypeRef {
    let Some(bound) = result.gen_result_bound() else { return result };
    TypeRef::Named {
        path: vec![method.to_owned(), PROJECTION.to_owned()],
        generics: vec![receiver.clone(), bound.clone()],
        span: result.span(),
    }
}

pub(crate) fn projected_bound(ty: &TypeRef) -> Option<&TypeRef> {
    match ty {
        TypeRef::Named { path, generics, .. }
            if path.last().is_some_and(|s| s == PROJECTION) && generics.len() == 2 =>
        {
            generics.last()
        }
        _ => None,
    }
}

pub(super) fn remember_declarations<'a>(sig: &mut SigRegistry<'a>, source: &'a Module) {
    for item in &source.items {
        if let Item::Fn(f) = item {
            if f.return_type.as_ref().and_then(TypeRef::gen_result_bound).is_some() {
                sig.gen_declarations.insert(f.span, f);
            }
        }
    }
}

impl BoundCtx<'_, '_> {
    // D72 allows `any` through a bound. D515 also requires a concrete
    // representation after substitution, including for a forwarding body.
    pub(super) fn check_gen_specialization(
        &self,
        f: &FnDecl,
        bindings: &HashMap<String, TypeRef>,
        id: ExprId,
        span: Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        if !self.sig.gen_declarations.contains_key(&f.span) {
            return;
        }
        let Some(ret) = &f.return_type else { return };
        let ty = subst_typeref(ret, bindings);
        if matches!(ty.strip_modifiers(), TypeRef::Named { path, .. }
            if path.last().is_some_and(|n| n == "any"))
            || self.protocol_specs.get(&ty).is_some()
        {
            errors.push(invalid(span, "a hidden result cannot specialize to a dynamic type"));
        } else if id.is_set()
            && f.generics.iter().any(|g| g.origin == GenericOrigin::Receiver)
            && f.generics.iter().all(|g| bindings.contains_key(&g.name))
        {
            // A blanket method has no entry under the concrete receiver.
            // Reuse the call's checked input bindings, including anonymous
            // parameters, for both the public identity and the lowered ABI.
            let rt = TypeCheckCtx::mark_type_params(
                ResolvedType::from_type_ref(&ty),
                &*self.current_fn_gs.borrow(),
            );
            self.gen_method_results.borrow_mut().insert(id, rt);
        }
    }
}

pub(super) type Exits = Vec<(Span, Option<TypeRef>)>;

impl TypeCheckCtx<'_> {
    /// A protocol value erases the receiver, so it cannot select a hidden
    /// return representation. A bounded type parameter keeps the receiver.
    pub(super) fn check_gen_member(
        &self,
        ty: &TypeRef,
        name: &str,
        span: Span,
        is_call: bool,
        errors: &mut Vec<Diagnostic>,
    ) -> bool {
        let ty = ty.strip_modifiers();
        let bound = ty.gen_result_bound().or_else(|| projected_bound(ty));
        let TypeRef::Named { path, .. } = bound.unwrap_or(ty) else { return false };
        let Some(td) = path.last().and_then(|n| self.types_get_here(n)) else { return false };
        if !matches!(td.kind, TypeDeclKind::Protocol { .. }) {
            return false;
        }
        let method = self.protocol_declared_method(td, name);
        if bound.is_some() {
            if !is_call || method.is_none() {
                errors.push(invalid(span, format!("hidden result does not expose `{name}`")));
            }
            return true;
        }
        if method.and_then(|m| m.return_type.as_ref()).and_then(TypeRef::gen_result_bound).is_some() {
            errors.push(invalid(
                span,
                "a hidden result requires a statically known receiver. Use a generic bound on the receiver",
            ));
            return true;
        }
        false
    }

    pub(super) fn check_gen_call(&self, call: &Expr, errors: &mut Vec<Diagnostic>) {
        let Some(span) = self.resolved_callees.borrow().get(&call.id).copied() else { return };
        let Some(f) = self.sig.gen_declarations.get(&span) else { return };
        let ExprKind::Call { func, .. } = &call.kind else { return };
        if let ExprKind::TurboFish { type_args, .. } = &func.kind {
            // D514 already checks an excess argument at its own span for
            // inline inputs and slice methods. D515 owns the remaining
            // cases, including methods of nominal carriers.
            if f.has_gen_inputs() || f.slice_element().is_some() {
                return;
            }
            if type_args.len() > f.explicit_generics().len() {
                errors.push(invalid(func.span, "a hidden result has no explicit type argument"));
            }
        }
    }

    pub(super) fn check_gen_result_bound(
        &self,
        bound: &TypeRef,
        gs: &GenericScope,
        errors: &mut Vec<Diagnostic>,
    ) {
        self.bound_walk_depth.set(self.bound_walk_depth.get() + 1);
        self.walk_typeref(bound, gs, errors);
        self.bound_walk_depth.set(self.bound_walk_depth.get() - 1);
        if !matches!(bound, TypeRef::Named { path, .. } if path.last().and_then(|n| self.types_get_here(n))
            .is_some_and(|td| matches!(td.kind, TypeDeclKind::Protocol { .. })))
        {
            errors.push(invalid(bound.span(), "a hidden result requires a protocol bound"));
        }
    }

    /// Explicit returns enter here while their locals are still in scope.
    /// Split tails too: the ordinary join type can already have erased a
    /// difference between arms. Nested callables have a separate return scope.
    pub(super) fn note_gen_exit(&self, e: &Expr, scope: &HashMap<String, TypeRef>) {
        if self.gen_exits.borrow().is_none() {
            return;
        }
        let block = |b: &Block| {
            if let Some(t) = &b.trailing {
                self.note_gen_exit(t, scope);
            }
        };
        match &e.kind {
            ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                block(then);
                match else_ {
                    Some(ElseBranch::Block(b)) => block(b),
                    Some(ElseBranch::If(e)) => self.note_gen_exit(e, scope),
                    None => {}
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    match &arm.body {
                        MatchArmBody::Expr(e) => self.note_gen_exit(e, scope),
                        MatchArmBody::Block(b) => block(b),
                    }
                }
            }
            ExprKind::Block(b) => block(b),
            _ if expr_diverges(e) => {}
            _ => {
                let t = self
                    .resolved_types_buf
                    .borrow()
                    .get(&e.id)
                    .and_then(|rt| Self::resolved_to_typeref_tp(rt, e.span))
                    .or_else(|| self.infer_expr_type(e, scope))
                    .or_else(|| {
                        matches!(e.kind, ExprKind::SelfAccess).then(|| scope.get("@").cloned()).flatten()
                    });
                if t.as_ref().is_some_and(type_ref_is_never) {
                    return;
                }
                let t = t.map(|t| self.spell_through_aliases(&t));
                self.gen_exits.borrow_mut().as_mut().unwrap().push((e.span, t));
            }
        }
    }
}

/// The public pass sees a protocol projection. A private implementation is
/// visible in the producer's module, but must not become an extension method
/// on every value of that concrete type in the caller's module.
#[derive(Default)]
pub(crate) enum MethodAccess {
    #[default]
    None,
    Abstract {
        producers: HashMap<String, Span>,
        uses: std::cell::RefCell<HashSet<(Span, Span, Span)>>,
    },
    Concrete(HashSet<(Span, Span)>),
}

impl MethodAccess {
    pub(crate) fn permits(&self, method: &FnDecl, at: Span) -> bool {
        match self {
            Self::Abstract { producers, uses } if method.compiler_generated => {
                let Some(producer) = method.receiver.as_ref().and_then(|r| producers.get(&r.type_name))
                else { return false };
                uses.borrow_mut().insert((*producer, method.span, at));
                true
            }
            Self::Concrete(sites) => !sites.is_empty() && sites.contains(&(method.span, at)),
            _ => false,
        }
    }
}

struct AbstractResult<'a> {
    bound: &'a TypeRef,
    name: String,
    params: Vec<GenericParam>,
}

impl AbstractResult<'_> {
    fn args(&self) -> Vec<TypeRef> {
        self.params.iter().map(|p| prim_ref(&p.name, p.span)).collect()
    }

    fn ty(&self) -> TypeRef {
        TypeRef::Named { path: vec![self.name.clone()], generics: self.args(), span: self.bound.span() }
    }

    fn declare(&self, module: &mut Module, proto: &TypeDecl, methods: &[EffectMethod]) {
        module.items.push(Item::Type(TypeDecl {
            name: self.name.clone(),
            generics: self.params.clone(),
            span: self.bound.span(),
            kind: TypeDeclKind::Record(vec![]),
            ..Default::default()
        }));
        let bindings = protocol_arguments(proto, self.bound);
        for m in methods {
            let mut params = m.params.clone();
            for p in &mut params {
                p.ty = subst_typeref(&p.ty, &bindings);
            }
            module.items.push(Item::Fn(FnDecl {
                name: m.name.clone(),
                compiler_generated: true,
                params,
                generics: m.generics.clone(),
                effects: m.effects.iter().map(|t| subst_typeref(t, &bindings)).collect(),
                return_type: m.return_type.as_ref().map(|t| subst_typeref(t, &bindings)),
                return_isolated: m.return_isolated,
                receiver: Some(Receiver {
                    type_name: self.name.clone(),
                    generics: self.args(),
                    carrier_bounds: vec![],
                    receiver_ty: None,
                    kind: if m.is_static { ReceiverKind::Static } else { ReceiverKind::Instance },
                    mutable: m.receiver_mut,
                    consume: m.receiver_consume,
                    span: m.span,
                }),
                span: m.span,
                ..Default::default()
            }));
        }
    }
}

pub(super) fn invalid(span: Span, why: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::new(format!("[E_GEN_RESULT] {why}"), span)
}

pub(super) fn prepare(
    module: &Module,
    sig_table: Option<&crate::imports::ModuleSigTable>,
    record_expr_types: bool,
    env: &mut ModuleEnv,
    errors: &mut Vec<Diagnostic>,
) -> Option<Module> {
    let results = &mut env.gen_results;
    let hidden = module
        .items
        .iter()
        .filter_map(|item| {
            let Item::Fn(f) = item else { return None };
            Some((f, f.return_type.as_ref()?.gen_result_bound()?))
        })
        .collect::<Vec<_>>();
    if hidden.is_empty() {
        return None;
    }

    let mut public = module.clone();
    let protocols = BoundProtocols::new(module);
    let mut decls = HashMap::new();
    for (f, bound) in hidden {
        let Some((proto, methods)) = protocols.get(bound) else {
            errors.push(invalid(bound.span(), "a hidden result requires a protocol bound"));
            continue;
        };
        if !matches!(bound, TypeRef::Named { generics, .. } if generics.len() == proto.generics.len()) {
            errors.push(invalid(bound.span(), "wrong number of protocol arguments in hidden result"));
            continue;
        }
        let mut params = fn_generic_scope(f).into_values().collect::<Vec<_>>();
        params.sort_by_key(|g| g.span.start);
        let result = AbstractResult {
            name: format!(
                "gen[{}] of {}#{}.{}",
                render_type_ref(bound),
                f.name,
                f.span.file_id,
                f.span.start
            ),
            bound,
            params,
        };
        result.declare(&mut public, proto, methods);
        decls.insert(f.span, result);
    }
    if !errors.is_empty() {
        return None;
    }
    lower(&mut public, &decls.iter().map(|(&s, r)| (s, r.ty())).collect());
    let mut sig = SigRegistry::build_base(&public);
    remember_declarations(&mut sig, module);
    sig.gen_access = MethodAccess::Abstract {
        producers: decls.iter().map(|(sp, r)| (r.name.clone(), *sp)).collect(),
        uses: Default::default(),
    };
    for builtin in crate::codegen::external_registry::builtin_sig_modules() {
        sig.merge_module_fns(builtin);
    }
    let arena = FnDeclArena::new();
    let mut ctx = match sig_table {
        Some(st) => TypeCheckCtx::build_with_sig_table(&public, &arena, st.clone(), &sig),
        None => TypeCheckCtx::build(&public, &arena, &sig),
    };
    ctx.record_expr_types = record_expr_types;
    let bounds = BoundCtx::build(&public, &sig);
    bounds.check_declared_bounds(&public, errors);
    ctx.gen_method_results = bounds.gen_method_results.take();
    let _module_guard = CurrentModuleGuard::set(&ctx, module.name.clone());
    for pf in &module.peer_files {
        ctx.file_modules.borrow_mut().insert(pf.file_id, pf.module_name.clone());
    }
    for item in public.items.iter().take(module.items.len()) {
        match item {
            Item::Fn(f) if !ctx.is_shadowed_import_method(f) => {
                let Some(result) = decls.get(&f.span) else {
                    ctx.f1_check_fn(f, errors);
                    continue;
                };
                ctx.gen_exits.replace(Some(Vec::new()));
                ctx.f1_check_fn(f, errors);
                let exits = ctx.gen_exits.take().unwrap();
                let _file = ctx.enter_file(f.span.file_id);
                if let Some(span) = missing_fn_result(&f.body, false) {
                    errors.push(invalid(span, "a path through this function has no result"));
                    continue;
                }
                let Some((first, Some(ty))) = exits.first() else {
                    errors.push(invalid(
                        result.bound.span(),
                        "cannot infer a concrete result from the implementation",
                    ));
                    continue;
                };
                let expected = ResolvedType::from_type_ref(ty);
                for (span, other) in exits.iter().skip(1) {
                    if other.as_ref().map(ResolvedType::from_type_ref).as_ref() != Some(&expected) {
                        errors.push(
                            invalid(*span, "all returning paths must have the same concrete type")
                                .with_note_at(
                                    format!("first result has type `{}`", render_type_ref(ty)),
                                    *first,
                                ),
                        );
                    }
                }
                let gs = fn_generic_scope(f);
                ctx.check_gen_result_bound(result.bound, &gs, errors);
                if let Some(promised) = projected_bound(ty) {
                    if ResolvedType::from_type_ref(promised) != ResolvedType::from_type_ref(result.bound) {
                        errors.push(invalid(
                            *first,
                            "the forwarded method does not guarantee the declared result bound",
                        ));
                    }
                    results.insert(f.span, ty.clone());
                    continue;
                }
                if !concrete(&ctx, ty, &gs) {
                    errors.push(invalid(
                        *first,
                        "the implementation must return a concrete type, not a dynamic value",
                    ));
                    continue;
                }
                bounds.current_fn_gs.replace(gs);
                bounds.check_satisfaction(ty, result.bound, "result", &f.name, *first, errors);
                results.insert(f.span, ty.clone());
            }
            Item::Test(t) => {
                let _test = TestBlockGuard::enter(&ctx, t.test_access.clone());
                let _file = ctx.enter_file(t.span.file_id);
                ctx.f1_block(&t.body, &GenericScope::new(), &mut HashMap::new(), errors);
            }
            Item::Let(_) | Item::Const(_) => ctx.f1_check_module_value(item, errors),
            _ => {}
        }
    }
    env.expr_types = ctx.expr_types_buf.take();
    // D511 reads the same pre-lowering types by expression id.
    env.all_expr_types = ctx.all_expr_types_buf.take();
    if !errors.is_empty() {
        return None;
    }

    // A hidden function can forward the result of another declaration.
    // Substitute its specialization and stop cycles before lowering.
    let by_name: HashMap<_, _> = decls.iter().map(|(s, d)| (&d.name, (s, d))).collect();
    let templates = std::mem::take(results);
    let mut origins = HashMap::new();
    for (&span, ty) in &templates {
        let mut current = ty.clone();
        let mut origin = span;
        let mut seen = HashSet::new();
        while let TypeRef::Named { path, generics, .. } = &current {
            let Some(&(key, decl)) = path.last().and_then(|n| by_name.get(n)) else { break };
            if !seen.insert(key) {
                errors.push(invalid(decl.bound.span(), "recursive hidden result has no concrete type"));
                break;
            }
            let Some(template) = templates.get(key) else {
                errors.push(invalid(decl.bound.span(), "cannot resolve the forwarded hidden result"));
                break;
            };
            let bindings =
                decl.params.iter().zip(generics).map(|(p, t)| (p.name.clone(), t.clone())).collect();
            current = subst_typeref(template, &bindings);
            origin = *key;
        }
        origins.insert(span, origin);
        results.insert(span, current);
    }
    drop(_module_guard);
    drop(ctx);
    drop(bounds);
    // Resolve only the declared requirement, in the module that produced
    // the representation. A forwarding function need not see that type.
    if let MethodAccess::Abstract { uses, .. } = std::mem::take(&mut sig.gen_access) {
        for (producer, requirement, at) in uses.into_inner() {
            let Some(ty) = results.get(&producer) else { continue };
            let Some(name) = TypeCheckCtx::typeref_named_base(ty) else { continue };
            let bound = decls[&producer].bound;
            let Some((proto, methods)) = protocols.get(bound) else { continue };
            let Some(req) = methods.iter().find(|m| m.span == requirement) else { continue };
            let Some(group) = sig.method_overloads(name, &req.name) else { continue };
            let args = protocol_arguments(proto, bound);
            for f in group {
                if sig.method_visible_from(f, origins[&producer].file_id)
                    && structural_method_matches(sig.declared_method(f), req, ty, &args)
                {
                    env.gen_witness_sites.insert((f.span, at));
                }
            }
        }
    }
    public.items.truncate(module.items.len());
    lower(&mut public, results);
    Some(public)
}

fn concrete(ctx: &TypeCheckCtx<'_>, ty: &TypeRef, gs: &GenericScope) -> bool {
    match ty {
        TypeRef::Named { path, generics, .. } => path.last().is_some_and(|n| {
            gs.contains_key(n)
                || PRIMITIVE_TYPE_NAMES.contains(&n.as_str())
                || ctx.types_get_here(n).is_some_and(|d| {
                    d.generics.len() == generics.len()
                        && !matches!(
                            d.kind,
                            TypeDeclKind::Protocol { .. } | TypeDeclKind::Effect(_) | TypeDeclKind::Alias(_)
                        )
                })
        }),
        TypeRef::Array(..) => true,
        _ => false,
    }
}

/// Apply exactly the checker's template before normal substitution in every
/// emitter (forward declaration, free function, receiver and method mono).
pub(super) fn lower(module: &mut Module, results: &HashMap<Span, TypeRef>) {
    if results.is_empty() {
        return;
    }
    for item in
        module.items.iter_mut().chain(module.peer_files.iter_mut().flat_map(|p| p.items_here.iter_mut()))
    {
        if let Item::Fn(f) = item {
            if let Some(ty) = results.get(&f.span) {
                f.return_type = Some(ty.clone());
            }
        }
    }
}
