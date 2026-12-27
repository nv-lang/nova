//! Requirements of the handler operation selected at a concrete invocation.
//! D414 grants Detach permission, D63 checks prohibitions, and D493 checks
//! owner and exclusivity requirements at execution boundaries.

use super::{effect_name, effect_named, CapState, CapabilityCtx, ScopeBinding};
use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::from_items::{self, Ctx, Visit};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone)]
struct Candidate {
    expression: Rc<Expr>,
    capture_scopes: Rc<Vec<HashMap<String, ScopeBinding>>>,
}

// An empty set leaves the operation unresolved. Its use is revisited in the
// callee body once a call supplies a concrete handler, rather than assigning
// a launch (or a proof of purity) to an unknown operation.
#[derive(Clone, Default)]
pub(super) struct HandlerValue {
    candidates: Vec<Candidate>,
    callables: Vec<Span>,
    fields: HashMap<String, HandlerValue>,
}

impl HandlerValue {
    fn merge(&mut self, other: Self) {
        self.candidates.extend(other.candidates);
        self.callables.extend(other.callables);
        for (name, value) in other.fields {
            self.fields.entry(name).or_default().merge(value);
        }
    }

    fn known(&self) -> bool {
        !self.candidates.is_empty()
            || !self.callables.is_empty()
            || self.fields.values().any(Self::known)
    }

    fn origins(&self, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, Span)>) {
        out.extend(
            self.candidates
                .iter()
                .map(|candidate| (path.clone(), candidate.expression.span)),
        );
        out.extend(self.callables.iter().map(|origin| (path.clone(), *origin)));
        let mut fields: Vec<_> = self.fields.iter().collect();
        fields.sort_by(|(left, _), (right, _)| left.cmp(right));
        for (name, field) in fields {
            path.push(name.clone());
            field.origins(path, out);
            path.pop();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    Detach,
    SameThread,
    MainThread,
    Exclusive,
}

impl Effect {
    const ALL: [Self; 4] = [
        Self::Detach,
        Self::SameThread,
        Self::MainThread,
        Self::Exclusive,
    ];

    pub(super) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|effect| effect.name() == name)
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Detach => "Detach",
            Self::SameThread => "SameThread",
            Self::MainThread => "MainThread",
            Self::Exclusive => "Exclusive",
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Effects(u8);

impl Effects {
    fn insert(&mut self, effect: Effect) {
        self.0 |= 1 << (effect as u8);
    }

    pub(super) fn contains(self, effect: Effect) -> bool {
        self.0 & (1 << (effect as u8)) != 0
    }

    fn iter(self) -> impl Iterator<Item = Effect> {
        Effect::ALL
            .into_iter()
            .filter(move |effect| self.contains(*effect))
    }

    fn union(&mut self, other: Self) {
        self.0 |= other.0;
    }

    fn is_empty(self) -> bool {
        self.0 == 0
    }
}

#[derive(Clone, Copy, Default)]
struct Requirement {
    effects: Effects,
    forbidden: Effects,
    callback_forbidden: Effects,
    caller_markers: Effects,
    unsafe_markers: Effects,
}

impl Requirement {
    fn merge(&mut self, other: Self) {
        self.effects.union(other.effects);
        self.forbidden.union(other.forbidden);
        self.callback_forbidden.union(other.callback_forbidden);
        self.caller_markers.union(other.caller_markers);
        self.unsafe_markers.union(other.unsafe_markers);
    }
}

#[derive(Clone, Copy, Default)]
pub(super) enum Placement {
    #[default]
    Caller,
    Same,
    Main,
    New,
    Unstable,
}

impl Placement {
    fn task(self, mode: Option<TaskPlacement>) -> Self {
        match mode {
            Some(TaskPlacement::Main) => Self::Main,
            Some(TaskPlacement::Same) => match self {
                Self::Caller => Self::Same,
                Self::Unstable => Self::New,
                known => known,
            },
            Some(TaskPlacement::New) => Self::New,
            Some(TaskPlacement::Pool) | None => Self::Unstable,
        }
    }

    fn project(self, request: &mut Requirement, synthetic_operation: bool) {
        let markers = request.caller_markers;
        request.caller_markers = Effects::default();
        for effect in markers.iter() {
            match (self, effect) {
                (Self::Caller, _) | (Self::Same, Effect::MainThread) => {
                    request.caller_markers.insert(effect);
                }
                (Self::Same | Self::Main | Self::New, Effect::SameThread)
                | (Self::Main, Effect::MainThread) => {}
                _ if synthetic_operation => request.unsafe_markers.insert(effect),
                // The normal fiber pass judges physical calls in their own bodies.
                _ => {}
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Invocation {
    origin: Span,
    handlers: Vec<(String, Vec<Span>)>,
    arguments: Vec<(Vec<String>, Span)>,
}

#[derive(Clone, Default)]
pub(super) struct Scope {
    handlers: Vec<(String, HandlerValue)>,
    active: Vec<Invocation>,
    requirement: Option<Rc<Cell<Requirement>>>,
    in_handler_operation: bool,
    pub(super) placement: Placement,
}

impl Scope {
    pub(super) fn handler_count(&self) -> usize {
        self.handlers.len()
    }

    pub(super) fn install(&mut self, effect: String, handler: HandlerValue) {
        self.handlers.push((effect, handler));
    }

    pub(super) fn uninstall_to(&mut self, count: usize) {
        self.handlers.truncate(count);
    }

    pub(super) fn is_probing(&self) -> bool {
        self.requirement.is_some()
    }

    pub(super) fn enter_task(&mut self, mode: Option<TaskPlacement>) -> Placement {
        let previous = self.placement;
        self.placement = previous.task(mode);
        previous
    }

    fn record(&self, mut requirement: Requirement, synthetic_operation: bool) -> bool {
        if let Some(record) = &self.requirement {
            self.placement
                .project(&mut requirement, synthetic_operation);
            let mut previous = record.get();
            previous.merge(requirement);
            record.set(previous);
            return true;
        }
        false
    }

    fn invocation(&self, origin: Span, arguments: &[(String, HandlerValue)]) -> Invocation {
        // Only the innermost handler for each effect affects dispatch.
        let mut handlers = std::collections::BTreeMap::new();
        for (effect, value) in &self.handlers {
            handlers.insert(
                effect.clone(),
                value
                    .candidates
                    .iter()
                    .map(|candidate| candidate.expression.span)
                    .collect(),
            );
        }
        let mut origins = Vec::new();
        for (parameter, value) in arguments {
            value.origins(&mut vec![parameter.clone()], &mut origins);
        }
        let mut seen = std::collections::HashSet::new();
        origins.retain(|entry| seen.insert(entry.clone()));
        Invocation {
            origin,
            arguments: origins,
            handlers: handlers.into_iter().collect(),
        }
    }
}

impl CapState {
    pub(super) fn forbids_effect(&self, effect: Effect) -> bool {
        self.forbidden_stack.iter().any(|names| {
            names.contains(effect.name())
                || (effect == Effect::MainThread && names.contains("SameThread"))
        })
    }

    fn operation_effect(&self, effect: Effect) -> Requirement {
        let mut requirement = Requirement::default();
        requirement.effects.insert(effect);
        if self.forbids_effect(effect) {
            requirement.forbidden.insert(effect);
        }
        if effect != Effect::Detach {
            requirement.caller_markers.insert(effect);
        }
        requirement
    }

    pub(super) fn record_operation_effect(&self, effect: Effect) -> bool {
        let requirement = if self.operation_scope.in_handler_operation {
            self.operation_effect(effect)
        } else if self.forbids_effect(effect) {
            let mut requirement = Requirement::default();
            requirement.callback_forbidden.insert(effect);
            requirement
        } else {
            return false;
        };
        self.operation_scope.record(requirement, false)
    }
}

impl CapabilityCtx<'_> {
    pub(super) fn known_operation_callable_effects(
        &self,
        value: &Expr,
        state: &CapState,
    ) -> Vec<TypeRef> {
        self.handler_operation_value(value, state)
            .callables
            .into_iter()
            .filter_map(|origin| self.declarations_by_span.get(&origin))
            .flat_map(|callee| callee.effects.iter())
            .filter(|ty| effect_name(ty).is_some_and(|name| Effect::named(&name).is_some()))
            .cloned()
            .collect()
    }

    pub(super) fn handler_operation_value(&self, expr: &Expr, state: &CapState) -> HandlerValue {
        self.find_handler_value(expr, state, &mut Vec::new())
    }

    pub(super) fn record_operation_assignment(
        &self,
        target: &Expr,
        value: &Expr,
        state: &mut CapState,
    ) {
        let mut place = target;
        let mut fields = Vec::new();
        while let ExprKind::Member { obj, name } = &place.kind {
            fields.push(name);
            place = obj;
        }
        let ExprKind::Ident(name) = &place.kind else {
            return;
        };
        let value = self.handler_operation_value(value, state);
        let Some(binding) = state
            .scopes
            .iter_mut()
            .rev()
            .find_map(|frame| frame.get_mut(name))
        else {
            return;
        };
        let mut destination = &mut binding.operation_handler;
        for field in fields.into_iter().rev() {
            destination = destination.fields.entry(field.clone()).or_default();
        }
        if state.operation_conditional {
            destination.merge(value);
        } else {
            *destination = value;
        }
    }

    pub(super) fn operation_relay_value(&self, value: &Expr, state: &CapState) -> Option<Span> {
        let ExprKind::Ident(name) = &value.unwrap_turbofish().kind else {
            return None;
        };
        if let Some(binding) = self.lookup_binding(name, state) {
            return binding.operation_relay;
        }
        let [function] = self.sig.bare_fn_decls(name, value.span)?.as_slice() else {
            return None;
        };
        Some(function.span)
    }

    fn operation_callee_decl(&self, call: &Expr, state: &CapState) -> Option<&FnDecl> {
        let ExprKind::Call { func, .. } = &call.kind else {
            return None;
        };
        if let ExprKind::Ident(name) = &func.unwrap_turbofish().kind {
            if let Some(binding) = self.lookup_binding(name, state) {
                return self
                    .declarations_by_span
                    .get(&binding.operation_relay?)
                    .copied();
            }
        }
        self.static_callee_decl(call, state)
    }

    fn find_handler_value(
        &self,
        expr: &Expr,
        state: &CapState,
        factories: &mut Vec<Span>,
    ) -> HandlerValue {
        match &expr.kind {
            ExprKind::HandlerLit { .. }
            | ExprKind::Lambda { .. }
            | ExprKind::ClosureFull(_)
            | ExprKind::ClosureLight { .. } => HandlerValue {
                candidates: vec![Candidate {
                    expression: Rc::new(expr.clone()),
                    capture_scopes: Rc::new(state.scopes.clone()),
                }],
                ..Default::default()
            },
            ExprKind::Ident(name) => {
                if let Some(binding) = self.lookup_binding(name, state) {
                    return binding.operation_handler.clone();
                }
                HandlerValue {
                    callables: self
                        .operation_relay_value(expr, state)
                        .into_iter()
                        .collect(),
                    ..Default::default()
                }
            }
            ExprKind::RecordLit { fields, .. } => {
                let mut value = HandlerValue::default();
                for field in fields {
                    let field_value = match &field.value {
                        Some(expr) => self.find_handler_value(expr, state, factories),
                        None => self
                            .lookup_binding(&field.name, state)
                            .map(|binding| binding.operation_handler.clone())
                            .unwrap_or_default(),
                    };
                    if field.is_spread {
                        value.fields.extend(field_value.fields);
                    } else {
                        value.fields.insert(field.name.clone(), field_value);
                    }
                }
                value
            }
            ExprKind::Member { obj, name } => self
                .find_handler_value(obj, state, factories)
                .fields
                .remove(name)
                .unwrap_or_default(),
            ExprKind::As(value, _) => self.find_handler_value(value, state, factories),
            ExprKind::Block(block) => self.find_handler_block(block, state, factories),
            ExprKind::If { then, else_, .. } => {
                let mut value = self.find_handler_block(then, state, factories);
                value.merge(match else_ {
                    Some(ElseBranch::Block(block)) => {
                        self.find_handler_block(block, state, factories)
                    }
                    Some(ElseBranch::If(other)) => self.find_handler_value(other, state, factories),
                    None => HandlerValue::default(),
                });
                value
            }
            ExprKind::Match { arms, .. } => arms
                .iter()
                .map(|arm| match &arm.body {
                    MatchArmBody::Expr(value) => self.find_handler_value(value, state, factories),
                    MatchArmBody::Block(block) => self.find_handler_block(block, state, factories),
                })
                .reduce(|mut left, right| {
                    left.merge(right);
                    left
                })
                .unwrap_or_default(),
            ExprKind::Call { .. } => {
                let Some(factory) = self.operation_callee_decl(expr, state) else {
                    return HandlerValue::default();
                };
                if !factory
                    .return_type
                    .as_ref()
                    .is_some_and(|ty| self.carries_operation_values(ty))
                    || factories.contains(&factory.span)
                {
                    return HandlerValue::default();
                }
                let mut scope = CapState::default();
                let ExprKind::Call { args, .. } = &expr.kind else {
                    unreachable!()
                };
                if let Ok(bindings) = crate::argbind::bind_call_args(&factory.params, args) {
                    let frame = factory
                        .params
                        .iter()
                        .zip(bindings.iter())
                        .filter_map(|(param, binding)| {
                            if !self.carries_operation_values(&param.ty) {
                                return None;
                            }
                            let argument = binding.supplied(args)?;
                            let value = self.find_handler_value(argument.expr(), state, factories);
                            Some((
                                param.name.clone(),
                                ScopeBinding {
                                    operation_handler: value,
                                    ..Default::default()
                                },
                            ))
                        })
                        .collect();
                    scope.scopes.push(frame);
                }
                self.find_handler_factory(factory, &scope, factories)
            }
            _ => HandlerValue::default(),
        }
    }

    fn carries_operation_values(&self, ty: &TypeRef) -> bool {
        fn contains(ctx: &CapabilityCtx<'_>, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
            // A callback can dispatch an operation, including through a captured
            // handler. Its type alone does not establish that dispatch.
            if matches!(ty.strip_readonly(), TypeRef::Func { .. }) {
                return true;
            }
            let Some(name) = effect_name(ty.strip_readonly()) else {
                return false;
            };
            if name == "Effect" {
                return true;
            }
            if seen.contains(&name) {
                return false;
            }
            let Some(decl) = ctx.type_decls.get(&name) else {
                return false;
            };
            seen.push(name);
            let found = match &decl.kind {
                TypeDeclKind::Alias(target) => contains(ctx, target, seen),
                TypeDeclKind::Record(fields) => {
                    fields.iter().any(|field| contains(ctx, &field.ty, seen))
                }
                _ => false,
            };
            seen.pop();
            found
        }
        contains(self, ty, &mut Vec::new())
    }

    fn find_handler_factory(
        &self,
        factory: &FnDecl,
        state: &CapState,
        factories: &mut Vec<Span>,
    ) -> HandlerValue {
        if factories.contains(&factory.span) {
            return HandlerValue::default();
        }
        factories.push(factory.span);
        let value = match &factory.body {
            FnBody::Expr(body) => self.find_handler_value(body, state, factories),
            FnBody::Block(body) => self.find_handler_block(body, state, factories),
            FnBody::External => HandlerValue::default(),
        };
        factories.pop();
        value
    }

    fn find_handler_block(
        &self,
        block: &Block,
        state: &CapState,
        factories: &mut Vec<Span>,
    ) -> HandlerValue {
        let mut returns = HandlerReturns {
            ctx: self,
            state: state.clone(),
            factories,
            depth: 0,
            value: None,
        };
        from_items::w_block(&mut returns, &mut block.clone(), Ctx::plain());
        returns.value.unwrap_or_default()
    }

    fn report_operation_requirements(
        &self,
        label: &str,
        span: Span,
        state: &CapState,
        requirement: Requirement,
        errors: &mut Vec<Diagnostic>,
    ) {
        if state.operation_scope.record(requirement, true) {
            return;
        }
        for effect in requirement.callback_forbidden.iter() {
            if state.forbids_effect(effect) {
                let row = [TypeRef::Named {
                    path: vec![effect.name().into()],
                    generics: Vec::new(),
                    span,
                }];
                self.check_callee_effect_rows(label, &row, &row, state, span, errors);
            } else {
                errors.push(Diagnostic::new(
                    format!("function `{label}` requires effect `{}`, forbidden by a lexical `forbid` block in the invoked callback (D63).", effect.name()),
                    span,
                ));
            }
        }
        if requirement.effects.is_empty() {
            return;
        }
        if !requirement.caller_markers.is_empty() {
            self.required_operation_markers
                .borrow_mut()
                .entry(span)
                .or_default()
                .union(requirement.caller_markers);
        }
        for effect in requirement.unsafe_markers.iter() {
            errors.push(Diagnostic::new(
                format!("[E_FIBER_UNSAFE_CALL] operation reached by `{label}` requires `{}` inside a task boundary that does not satisfy it (D493, D517).", effect.name()),
                span,
            ));
        }
        let mut row = Vec::new();
        for effect in requirement.effects.iter() {
            if requirement.forbidden.contains(effect) && !state.forbids_effect(effect) {
                let prohibition = if effect == Effect::Detach {
                    "a `forbid Detach` block"
                } else {
                    "a lexical `forbid` block"
                };
                errors.push(Diagnostic::new(
                    format!("function `{label}` requires effect `{}`, forbidden by {prohibition} in the invoked handler operation (D63, D414 §2).", effect.name()),
                    span,
                ));
            } else {
                row.push(TypeRef::Named {
                    path: vec![effect.name().into()],
                    generics: Vec::new(),
                    span,
                });
            }
        }
        self.check_callee_effect_rows(label, &row, &row, state, span, errors);
    }

    pub(super) fn check_handler_operation(
        &self,
        effect: &str,
        operation: &str,
        span: Span,
        state: &CapState,
        errors: &mut Vec<Diagnostic>,
    ) {
        let ambient;
        let mut requirements = Requirement::default();
        let handler = if let Some((_, handler)) = state
            .operation_scope
            .handlers
            .iter()
            .rev()
            .find(|(name, _)| name == effect)
        {
            handler
        } else if let Some(factory) = self.operation_default_handlers.get(effect) {
            for effect in factory
                .effects
                .iter()
                .filter_map(effect_name)
                .filter_map(|name| Effect::named(&name))
            {
                requirements.merge(state.operation_effect(effect));
            }
            ambient = self.find_handler_factory(factory, &CapState::default(), &mut Vec::new());
            &ambient
        } else {
            return;
        };
        for candidate in &handler.candidates {
            let (origin, body) = match &candidate.expression.kind {
                ExprKind::HandlerLit { methods, .. } => {
                    let Some(method) = methods.iter().find(|method| method.name == operation)
                    else {
                        continue;
                    };
                    (
                        method.span,
                        match &method.body {
                            HandlerMethodBody::Expr(expr) => Body::Expr(expr),
                            HandlerMethodBody::Block(block) => Body::Block(block),
                        },
                    )
                }
                ExprKind::ClosureLight { body, .. } => (
                    candidate.expression.span,
                    match body {
                        ClosureBody::Expr(expr) => Body::Expr(expr),
                        ClosureBody::Block(block) => Body::Block(block),
                    },
                ),
                ExprKind::Lambda { body, .. } => (candidate.expression.span, Body::Expr(body)),
                ExprKind::ClosureFull(sig) => {
                    (candidate.expression.span, Body::Function(&sig.body))
                }
                _ => continue,
            };
            let requirement =
                self.probe_operation_requirements(state, origin, &[], |probe, discarded| {
                    // Only executing a selected handler body makes physical
                    // effects part of an operation contract. Relay probes
                    // can discover such dispatch, but their ordinary calls
                    // are judged separately by D493.
                    probe.operation_scope.in_handler_operation = true;
                    probe.scopes = (*candidate.capture_scopes).clone();
                    match body {
                        Body::Expr(expr) | Body::Function(FnBody::Expr(expr)) => {
                            self.walk_expr(expr, probe, discarded)
                        }
                        Body::Block(block) | Body::Function(FnBody::Block(block)) => {
                            self.walk_block(block, probe, discarded)
                        }
                        Body::Function(FnBody::External) => {}
                    }
                });
            requirements.merge(requirement);
        }
        self.report_operation_requirements(
            &format!("{effect}.{operation}"),
            span,
            state,
            requirements,
            errors,
        );
    }

    pub(super) fn check_operation_relay(
        &self,
        call: &Expr,
        state: &CapState,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(callee) = self.operation_callee_decl(call, state) else {
            return;
        };
        self.record_inferred_call(callee, call.span, state);
        let ExprKind::Call { args, .. } = &call.kind else {
            return;
        };
        let arguments: Vec<_> = crate::argbind::bind_call_args(&callee.params, args)
            .ok()
            .into_iter()
            .flatten()
            .zip(&callee.params)
            .filter_map(|(binding, param)| {
                let argument = binding.supplied(args)?;
                let value = self.handler_operation_value(argument.expr(), state);
                (value.known() && (!value.fields.is_empty() || self.carries_operation_values(&param.ty)))
                    .then(|| (param.name.clone(), value))
            })
            .collect();
        let dispatches_installed_effect =
            callee.effects.iter().filter_map(effect_name).any(|effect| {
                state
                    .operation_scope
                    .handlers
                    .iter()
                    .any(|(name, _)| *name == effect)
            });
        if arguments.is_empty()
            && (!dispatches_installed_effect
                || callee
                    .effects
                    .iter()
                    .any(|effect| effect_named(effect, "Detach")))
        {
            return;
        }
        let requirement = self.probe_operation_requirements(
            state,
            callee.span,
            &arguments,
            |probe, discarded| {
                probe.scopes.clear();
                self.walk_fn_body_with_operation_arguments(callee, probe, discarded, &arguments);
            },
        );
        self.report_operation_requirements(&callee.name, call.span, state, requirement, errors);
    }

    fn probe_operation_requirements(
        &self,
        state: &CapState,
        origin: Span,
        arguments: &[(String, HandlerValue)],
        walk: impl FnOnce(&mut CapState, &mut Vec<Diagnostic>),
    ) -> Requirement {
        let invocation = state.operation_scope.invocation(origin, arguments);
        if state.operation_scope.active.contains(&invocation) {
            return Requirement::default();
        }
        let mut probe = state.clone();
        let requirement = Rc::new(Cell::new(Requirement::default()));
        probe.operation_scope.active.push(invocation);
        probe.operation_scope.requirement = Some(Rc::clone(&requirement));
        probe.operation_scope.placement = Placement::Caller;
        probe.operation_conditional = false;
        probe.effect_root = false;
        probe.is_export = false;
        walk(&mut probe, &mut Vec::new());
        requirement.get()
    }
}

/// Resolve result values without treating any nested callable body as part of
/// the factory. A return inside a nested statement block still belongs to it.
struct HandlerReturns<'ctx, 'module> {
    ctx: &'ctx CapabilityCtx<'module>,
    state: CapState,
    factories: &'ctx mut Vec<Span>,
    depth: usize,
    value: Option<HandlerValue>,
}

impl HandlerReturns<'_, '_> {
    fn result(&mut self, expr: &Expr) {
        let value = self
            .ctx
            .find_handler_value(expr, &self.state, self.factories);
        match &mut self.value {
            Some(previous) => previous.merge(value),
            None => self.value = Some(value),
        }
    }
}

impl Visit for HandlerReturns<'_, '_> {
    fn fn_block(&mut self, _: &mut FnDecl) -> bool {
        true
    }

    fn sig(&mut self, _: &mut FnSigBody) -> bool {
        true
    }

    fn let_decl(&mut self, decl: &mut LetDecl) -> bool {
        if let Pattern::Ident { name, .. } = &decl.pattern {
            let value = if decl.mutable {
                HandlerValue::default()
            } else {
                self.ctx
                    .find_handler_value(&decl.value, &self.state, self.factories)
            };
            if let Some(frame) = self.state.scopes.last_mut() {
                frame.insert(
                    name.clone(),
                    ScopeBinding {
                        operation_handler: value,
                        ..Default::default()
                    },
                );
            }
        }
        false
    }

    fn pre_block(&mut self) {
        self.depth += 1;
        self.state.scopes.push(HashMap::new());
    }

    fn post_block(&mut self, block: &mut Block, _: Ctx) {
        if self.depth == 1 {
            if let Some(tail) = &block.trailing {
                self.result(tail);
            }
        }
        self.state.scopes.pop();
        self.depth -= 1;
    }

    fn stmt(&mut self, stmt: &mut Stmt, _: Ctx) -> bool {
        if let Stmt::Return {
            value: Some(value), ..
        } = stmt
        {
            self.result(value);
            return true;
        }
        false
    }

    fn expr(&mut self, expr: &mut Expr) -> bool {
        matches!(
            expr.kind,
            ExprKind::Lambda { .. }
                | ExprKind::ClosureFull(_)
                | ExprKind::ClosureLight { .. }
                | ExprKind::HandlerLit { .. }
                | ExprKind::ProtocolLit { .. }
        )
    }
}

enum Body<'a> {
    Expr(&'a Expr),
    Block(&'a Block),
    Function(&'a FnBody),
}
