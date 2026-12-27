//! D414 §2: a handler operation borrows the Detach permission at dispatch.
//! Probe the resolved operation and its callees with the installed handlers;
//! only the operation invocation consumes the resulting permission.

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
    fields: HashMap<String, HandlerValue>,
}

impl HandlerValue {
    fn merge(&mut self, other: Self) {
        self.candidates.extend(other.candidates);
        for (name, value) in other.fields {
            self.fields.entry(name).or_default().merge(value);
        }
    }

    fn known(&self) -> bool {
        !self.candidates.is_empty() || self.fields.values().any(Self::known)
    }

    fn origins(&self, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, Span)>) {
        out.extend(
            self.candidates
                .iter()
                .map(|candidate| (path.clone(), candidate.expression.span)),
        );
        let mut fields: Vec<_> = self.fields.iter().collect();
        fields.sort_by(|(left, _), (right, _)| left.cmp(right));
        for (name, field) in fields {
            path.push(name.clone());
            field.origins(path, out);
            path.pop();
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Requirement {
    launch: bool,
    forbidden: bool,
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

    pub(super) fn record_launch(&self, forbidden: bool) -> bool {
        self.record(Requirement {
            launch: true,
            forbidden,
        })
    }

    fn record(&self, requirement: Requirement) -> bool {
        if let Some(record) = &self.requirement {
            let previous = record.get();
            record.set(Requirement {
                launch: previous.launch || requirement.launch,
                forbidden: previous.forbidden || requirement.forbidden,
            });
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
    pub(super) fn forbids_detach(&self) -> bool {
        self.forbidden_stack
            .iter()
            .any(|effects| effects.contains("Detach"))
    }
}

impl CapabilityCtx<'_> {
    pub(super) fn detach_handler_value(&self, expr: &Expr, state: &CapState) -> HandlerValue {
        self.find_handler_value(expr, state, &mut Vec::new())
    }

    pub(super) fn record_detach_assignment(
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
        let value = self.detach_handler_value(value, state);
        let Some(binding) = state
            .scopes
            .iter_mut()
            .rev()
            .find_map(|frame| frame.get_mut(name))
        else {
            return;
        };
        let mut destination = &mut binding.detach_handler;
        for field in fields.into_iter().rev() {
            destination = destination.fields.entry(field.clone()).or_default();
        }
        if state.detach_conditional {
            destination.merge(value);
        } else {
            *destination = value;
        }
    }

    pub(super) fn detach_relay_value(&self, value: &Expr, state: &CapState) -> Option<Span> {
        let ExprKind::Ident(name) = &value.unwrap_turbofish().kind else {
            return None;
        };
        if let Some(binding) = self.lookup_binding(name, state) {
            return binding.detach_relay;
        }
        let [function] = self.sig.bare_fn_decls(name, value.span)?.as_slice() else {
            return None;
        };
        Some(function.span)
    }

    fn detach_callee_decl(&self, call: &Expr, state: &CapState) -> Option<&FnDecl> {
        let ExprKind::Call { func, .. } = &call.kind else {
            return None;
        };
        if let ExprKind::Ident(name) = &func.unwrap_turbofish().kind {
            if let Some(binding) = self.lookup_binding(name, state) {
                return self
                    .declarations_by_span
                    .get(&binding.detach_relay?)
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
                fields: HashMap::new(),
            },
            ExprKind::Ident(name) => self
                .lookup_binding(name, state)
                .map(|binding| binding.detach_handler.clone())
                .unwrap_or_default(),
            ExprKind::RecordLit { fields, .. } => {
                let mut value = HandlerValue::default();
                for field in fields {
                    let field_value = match &field.value {
                        Some(expr) => self.find_handler_value(expr, state, factories),
                        None => self
                            .lookup_binding(&field.name, state)
                            .map(|binding| binding.detach_handler.clone())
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
                let Some(factory) = self.detach_callee_decl(expr, state) else {
                    return HandlerValue::default();
                };
                if !factory
                    .return_type
                    .as_ref()
                    .is_some_and(|ty| self.is_handler_type(ty))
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
                            if !self.is_handler_type(&param.ty) {
                                return None;
                            }
                            let argument = binding.supplied(args)?;
                            let value = self.find_handler_value(argument.expr(), state, factories);
                            Some((
                                param.name.clone(),
                                ScopeBinding {
                                    detach_handler: value,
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

    fn is_handler_type(&self, ty: &TypeRef) -> bool {
        fn contains(ctx: &CapabilityCtx<'_>, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
            // A read-only view changes access, not the contracts of the fields.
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

    fn report_operation_launch(
        &self,
        label: &str,
        span: Span,
        state: &CapState,
        requirement: Requirement,
        errors: &mut Vec<Diagnostic>,
    ) {
        if !requirement.launch || state.detach_operations.record(requirement) {
            return;
        }
        if requirement.forbidden && !state.forbids_detach() {
            errors.push(Diagnostic::new(
                format!("function `{label}` requires effect `Detach`, forbidden by a `forbid Detach` block in the invoked handler operation (D63, D414 §2)."),
                span,
            ));
            return;
        }
        let detach = TypeRef::Named {
            path: vec!["Detach".into()],
            generics: Vec::new(),
            span,
        };
        let row = std::slice::from_ref(&detach);
        self.check_callee_effect_rows(label, row, row, state, span, errors);
    }

    pub(super) fn check_detach_operation(
        &self,
        effect: &str,
        operation: &str,
        span: Span,
        state: &CapState,
        errors: &mut Vec<Diagnostic>,
    ) {
        let ambient;
        let handler = if let Some((_, handler)) = state
            .detach_operations
            .handlers
            .iter()
            .rev()
            .find(|(name, _)| name == effect)
        {
            handler
        } else if let Some(factory) = self.detach_default_handlers.get(effect) {
            if factory
                .effects
                .iter()
                .any(|effect| effect_named(effect, "Detach"))
            {
                self.report_operation_launch(
                    &format!("{effect}.{operation}"),
                    span,
                    state,
                    Requirement {
                        launch: true,
                        forbidden: state.forbids_detach(),
                    },
                    errors,
                );
                return;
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
            let requirement = self.probe_detach(state, origin, &[], |probe, discarded| {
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
            self.report_operation_launch(
                &format!("{effect}.{operation}"),
                span,
                state,
                requirement,
                errors,
            );
            if requirement.forbidden || (requirement.launch && !state.detach_allowed) {
                break;
            }
        }
    }

    pub(super) fn check_detach_operation_relay(
        &self,
        call: &Expr,
        state: &CapState,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(callee) = self.detach_callee_decl(call, state) else {
            return;
        };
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
                let value = self.detach_handler_value(argument.expr(), state);
                (value.known() && (!value.fields.is_empty() || self.is_handler_type(&param.ty)))
                    .then(|| (param.name.clone(), value))
            })
            .collect();
        let dispatches_installed_effect =
            callee.effects.iter().filter_map(effect_name).any(|effect| {
                state
                    .detach_operations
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
        let requirement = self.probe_detach(state, callee.span, &arguments, |probe, discarded| {
            probe.scopes.clear();
            self.walk_fn_body_with_detach_arguments(callee, probe, discarded, &arguments);
        });
        self.report_operation_launch(&callee.name, call.span, state, requirement, errors);
    }

    fn probe_detach(
        &self,
        state: &CapState,
        origin: Span,
        arguments: &[(String, HandlerValue)],
        walk: impl FnOnce(&mut CapState, &mut Vec<Diagnostic>),
    ) -> Requirement {
        let invocation = state.detach_operations.invocation(origin, arguments);
        if state.detach_operations.active.contains(&invocation) {
            return Requirement::default();
        }
        let mut probe = state.clone();
        let requirement = Rc::new(Cell::new(Requirement::default()));
        probe.detach_operations.active.push(invocation);
        probe.detach_operations.requirement = Some(Rc::clone(&requirement));
        probe.detach_conditional = false;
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
                        detach_handler: value,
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
