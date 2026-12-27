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

#[derive(Clone)]
pub(super) struct HandlerValue {
    candidates: Vec<Candidate>,
    opaque: bool,
}

impl Default for HandlerValue {
    fn default() -> Self {
        Self {
            candidates: Vec::new(),
            opaque: true,
        }
    }
}

impl HandlerValue {
    fn merge(&mut self, other: Self) {
        self.candidates.extend(other.candidates);
        self.opaque |= other.opaque;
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

    fn invocation(&self, origin: Span) -> Invocation {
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
        Invocation {
            origin,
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
                opaque: false,
            },
            ExprKind::Ident(name) => self
                .lookup_binding(name, state)
                .map(|binding| binding.detach_handler.clone())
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
        let mut current = ty;
        let mut seen = std::collections::HashSet::new();
        while let Some(name) = effect_name(current) {
            if name == "Effect" {
                return true;
            }
            if !seen.insert(name.clone()) {
                break;
            }
            let Some(decl) = self.type_decls.get(&name) else {
                break;
            };
            let TypeDeclKind::Alias(target) = &decl.kind else {
                break;
            };
            current = target;
        }
        false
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
        if handler.opaque {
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
            if !state.detach_allowed || state.forbids_detach() {
                return;
            }
        }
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
            let requirement = self.probe_detach(state, origin, |probe, discarded| {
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
        if state.detach_operations.handlers.is_empty() {
            return;
        }
        let Some(callee) = self.detach_callee_decl(call, state) else {
            return;
        };
        if callee
            .effects
            .iter()
            .any(|effect| effect_named(effect, "Detach"))
            || !callee.effects.iter().filter_map(effect_name).any(|effect| {
                state
                    .detach_operations
                    .handlers
                    .iter()
                    .any(|(name, _)| *name == effect)
            })
        {
            return;
        }
        let requirement = self.probe_detach(state, callee.span, |probe, discarded| {
            probe.scopes.clear();
            self.walk_fn_body(callee, probe, discarded);
        });
        self.report_operation_launch(&callee.name, call.span, state, requirement, errors);
    }

    fn probe_detach(
        &self,
        state: &CapState,
        origin: Span,
        walk: impl FnOnce(&mut CapState, &mut Vec<Diagnostic>),
    ) -> Requirement {
        let invocation = state.detach_operations.invocation(origin);
        if state.detach_operations.active.contains(&invocation) {
            return Requirement::default();
        }
        let mut probe = state.clone();
        let requirement = Rc::new(Cell::new(Requirement::default()));
        probe.detach_operations.active.push(invocation);
        probe.detach_operations.requirement = Some(Rc::clone(&requirement));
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
