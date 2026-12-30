// SPDX-License-Identifier: MIT OR Apache-2.0
//! D61 §8: an operation returning never cannot resume its caller.

use super::*;

// A return on one branch survives sequencing even when every other branch
// diverges in a later statement.
#[derive(Clone, Copy)]
struct Flow(u8);

impl Flow {
    const STOP: Self = Self(0);
    const NEXT: Self = Self(1);
    const RETURN: Self = Self(2);
    const BREAK: Self = Self(4);
    const THROW: Self = Self(8);
    const NEVER_CALL: Self = Self(16);

    fn has(self, edge: Self) -> bool {
        self.0 & edge.0 != 0
    }
    fn join(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    fn without(self, edge: Self) -> Self {
        Self(self.0 & !edge.0)
    }

    fn then(self, next: impl FnOnce() -> Self) -> Self {
        if self.has(Self::NEXT) {
            self.without(Self::NEXT).join(next())
        } else {
            self
        }
    }

    fn loop_body(self, can_skip: bool) -> Self {
        let exits = self.without(Self::NEXT.join(Self::BREAK));
        if can_skip || self.has(Self::BREAK) {
            exits.join(Self::NEXT)
        } else {
            exits
        }
    }
}

struct Check<'a>(&'a HashMap<ExprId, ResolvedType>);

impl Check<'_> {
    fn block(&self, block: &Block) -> Flow {
        block
            .stmts
            .iter()
            .fold(Flow::NEXT, |flow, stmt| {
                flow.then(|| match stmt {
                    Stmt::Return { .. } => Flow::RETURN,
                    Stmt::Throw { value, .. } => self.expr(value).then(|| Flow::THROW),
                    Stmt::Break { value, .. } => self.optional(value.as_ref()).then(|| Flow::BREAK),
                    Stmt::Continue(_) => Flow::STOP,
                    Stmt::Expr(e) => self.expr(e),
                    Stmt::Let(d) => self.expr(&d.value),
                    Stmt::Assign { target, value, .. } => {
                        self.expr(target).then(|| self.expr(value))
                    }
                    Stmt::TupleAssign { lhs, rhs, .. } => self.sequence(rhs.iter().chain(lhs)),
                    Stmt::ConsumeScope { init, body, .. } => {
                        self.expr(init).then(|| self.block(body))
                    }
                    _ => Flow::NEXT,
                })
            })
            .then(|| self.optional(block.trailing.as_deref()))
    }

    fn optional(&self, expr: Option<&Expr>) -> Flow {
        expr.map_or(Flow::NEXT, |e| self.expr(e))
    }

    fn sequence<'a>(&self, exprs: impl IntoIterator<Item = &'a Expr>) -> Flow {
        exprs
            .into_iter()
            .fold(Flow::NEXT, |flow, e| flow.then(|| self.expr(e)))
    }

    fn otherwise(&self, branch: Option<&ElseBranch>) -> Flow {
        match branch {
            Some(ElseBranch::Block(b)) => self.block(b),
            Some(ElseBranch::If(e)) => self.expr(e),
            None => Flow::NEXT,
        }
    }

    fn expr(&self, e: &Expr) -> Flow {
        match &e.kind {
            ExprKind::Interrupt(value) => self.optional(value.as_deref()).then(|| Flow::STOP),
            ExprKind::Throw(value) => self.expr(value).then(|| Flow::THROW),
            ExprKind::Block(b)
            | ExprKind::Forbid { body: b, .. }
            | ExprKind::Realtime { body: b, .. } => self.block(b),
            ExprKind::If { cond, then, else_ } => self.expr(cond).then(|| match cond.kind {
                ExprKind::BoolLit(true) => self.block(then),
                ExprKind::BoolLit(false) => self.otherwise(else_.as_ref()),
                _ => self.block(then).join(self.otherwise(else_.as_ref())),
            }),
            ExprKind::IfLet {
                scrutinee,
                guard,
                then,
                else_,
                ..
            } => self.expr(scrutinee).then(|| {
                self.optional(guard.as_deref())
                    .then(|| self.block(then))
                    .join(self.otherwise(else_.as_ref()))
            }),
            ExprKind::Match { scrutinee, arms } => self.expr(scrutinee).then(|| {
                if arms.is_empty() {
                    return Flow::NEXT;
                }
                arms.iter().fold(Flow::STOP, |paths, arm| {
                    paths.join(self.optional(arm.guard.as_ref()).then(|| match &arm.body {
                        MatchArmBody::Expr(e) => self.expr(e),
                        MatchArmBody::Block(b) => self.block(b),
                    }))
                })
            }),
            ExprKind::Loop { body, .. } => self.block(body).loop_body(false),
            ExprKind::While { cond, body, .. } => self.expr(cond).then(|| match cond.kind {
                ExprKind::BoolLit(false) => Flow::NEXT,
                ExprKind::BoolLit(true) => self.block(body).loop_body(false),
                _ => self.block(body).loop_body(true),
            }),
            ExprKind::WhileLet {
                scrutinee,
                guard,
                body,
                ..
            } => self.expr(scrutinee).then(|| {
                self.optional(guard.as_deref())
                    .then(|| self.block(body))
                    .loop_body(true)
            }),
            ExprKind::For { iter, body, .. } => {
                self.expr(iter).then(|| self.block(body).loop_body(true))
            }
            ExprKind::Select { arms } => arms.iter().fold(Flow::STOP, |paths, arm| {
                let setup = match &arm.op {
                    SelectOp::Recv { chan, .. } => self.expr(chan),
                    SelectOp::Send { chan, value } => self.expr(chan).then(|| self.expr(value)),
                    SelectOp::Default => Flow::NEXT,
                };
                paths.join(
                    setup
                        .then(|| self.optional(arm.guard.as_ref()))
                        .then(|| self.block(&arm.body)),
                )
            }),
            ExprKind::With { bindings, body } => {
                self.sequence(bindings.iter().map(|b| &b.handler)).then(|| {
                    let body = self.block(body);
                    // Installed arms own their exits. The body can recover an
                    // effect through one of those arms and reach the next statement.
                    let can_recover = |b: &WithBinding| {
                        if b.local_handler_cannot_interrupt {
                            return false;
                        }
                        match &b.handler.kind {
                            ExprKind::HandlerLit { .. }
                            | ExprKind::ClosureLight { .. }
                            | ExprKind::ClosureFull(_)
                            | ExprKind::Lambda { .. } => {
                                crate::number_exprs::contains_interrupt(&b.handler)
                            }
                            _ => true,
                        }
                    };
                    let mut may_interrupt = bindings.iter().filter(|b| can_recover(b));
                    if may_interrupt.any(|b| {
                        body.has(Flow::NEVER_CALL)
                            || (body.has(Flow::THROW)
                                && has_fail_effect(std::slice::from_ref(&b.effect)))
                    }) {
                        body.join(Flow::NEXT)
                    } else {
                        body
                    }
                })
            }
            ExprKind::Supervised {
                body,
                cancel,
                deadline,
                on_timeout,
            } => self
                .sequence(cancel.iter().chain(on_timeout).map(Box::as_ref))
                .then(|| self.optional(deadline.as_ref().map(|d| d.expr.as_ref())))
                .then(|| {
                    let flow = self.block(body);
                    if on_timeout.is_some() {
                        flow.join(Flow::NEXT)
                    } else {
                        flow
                    }
                }),
            ExprKind::Call { func, args, .. } => self
                .expr(func)
                .then(|| self.sequence(args.iter().map(|arg| arg.expr())))
                .then(|| {
                    if matches!(self.0.get(&e.id), Some(ResolvedType::Never)) {
                        Flow::NEVER_CALL
                    } else {
                        Flow::NEXT
                    }
                }),
            ExprKind::Try(value) => self.expr(value).then(|| Flow::NEXT.join(Flow::RETURN)),
            ExprKind::CoalesceReturnFallback(_) => Flow::RETURN,
            ExprKind::Coalesce(left, right) => {
                self.expr(left).then(|| Flow::NEXT.join(self.expr(right)))
            }
            ExprKind::Binary { op, left, right } => self.expr(left).then(|| {
                let rhs = self.expr(right);
                if matches!(op, BinOp::And | BinOp::Or) {
                    rhs.join(Flow::NEXT)
                } else {
                    rhs
                }
            }),
            ExprKind::Unary { operand, .. }
            | ExprKind::Bang(operand)
            | ExprKind::As(operand, _)
            | ExprKind::Is(operand, _)
            | ExprKind::RefArg(operand)
            | ExprKind::Member { obj: operand, .. }
            | ExprKind::PtrDeref { obj: operand, .. }
            | ExprKind::TurboFish { base: operand, .. } => self.expr(operand),
            ExprKind::Index { obj, index } => self.expr(obj).then(|| self.expr(index)),
            ExprKind::TupleLit(values) => self.sequence(values),
            ExprKind::ArrayLit(values) => self.sequence(values.iter().map(|item| match item {
                ArrayElem::Item(e) | ArrayElem::Spread(e) => e,
            })),
            ExprKind::RecordLit { fields, .. } => {
                self.sequence(fields.iter().filter_map(|f| f.value.as_ref()))
            }
            ExprKind::InterpolatedStr { parts } => {
                self.sequence(parts.iter().filter_map(|part| match part {
                    InterpStrPart::Expr { expr, .. } => Some(expr.as_ref()),
                    _ => None,
                }))
            }
            // A closure, handler literal, or task body has its own return target.
            _ => Flow::NEXT,
        }
    }
}

impl TypeCheckCtx<'_> {
    pub(super) fn check_never_methods(
        &self,
        path: &[String],
        args: &[TypeRef],
        methods: &[HandlerMethod],
        span: Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        let decl = self.select_type_decl_at(path, span);
        for method in methods {
            let effect = match decl {
                Some(decl) => {
                    let TypeDeclKind::Effect(ops) = &decl.kind else {
                        continue;
                    };
                    let Some(op) = ops.iter().find(|op| op.name == method.name) else {
                        continue;
                    };
                    if !self.operation_returns_never(decl, op, args, span) {
                        continue;
                    }
                    decl.name.as_str()
                }
                // Freestanding compiler inputs may omit the prelude.
                None if path.len() == 1 && path[0] == "Fail" && method.name == "fail" => "Fail",
                None => continue,
            };
            let types = self.resolved_types_buf.borrow();
            let check = Check(&types);
            let flow = match &method.body {
                HandlerMethodBody::Expr(e) => check.expr(e),
                HandlerMethodBody::Block(b) => check.block(b),
            };
            check_exit(flow, effect, &method.name, method.span, errors);
        }
    }

    pub(super) fn check_never_lambda(&self, binding: &WithBinding, errors: &mut Vec<Diagnostic>) {
        let TypeRef::Named {
            path,
            generics,
            span,
        } = &binding.effect
        else {
            return;
        };
        let Some(decl) = self.select_type_decl_at(path, *span) else {
            if has_fail_effect(std::slice::from_ref(&binding.effect)) {
                self.check_never_lambda_body(&binding.handler, "Fail", "fail", errors);
            }
            return;
        };
        let TypeDeclKind::Effect(ops) = &decl.kind else {
            return;
        };
        if let [op] = ops.as_slice() {
            if self.operation_returns_never(decl, op, generics, *span) {
                self.check_never_lambda_body(&binding.handler, &decl.name, &op.name, errors);
            }
        }
    }

    fn operation_returns_never(
        &self,
        decl: &TypeDecl,
        op: &EffectMethod,
        args: &[TypeRef],
        at: Span,
    ) -> bool {
        let Some(ret) = &op.return_type else {
            return false;
        };
        let mut subst = HashMap::new();
        for (index, param) in decl.generics.iter().enumerate() {
            let arg = args
                .get(index)
                .map(|arg| self.spell_through_aliases_in(arg, Some(at.file_id)))
                .or_else(|| {
                    param.default.as_ref().map(|def| {
                        let def = subst_typeref(def, &subst);
                        self.spell_through_aliases_in(&def, Some(decl.span.file_id))
                    })
                });
            if let Some(arg) = arg {
                subst.insert(param.name.clone(), arg);
            }
        }
        let ret = subst_typeref(ret, &subst);
        type_ref_is_never(&self.spell_through_aliases_in(&ret, Some(decl.span.file_id)))
    }

    fn check_never_lambda_body(
        &self,
        handler: &Expr,
        effect: &str,
        op: &str,
        errors: &mut Vec<Diagnostic>,
    ) {
        let types = self.resolved_types_buf.borrow();
        let check = Check(&types);
        let flow = match &handler.kind {
            ExprKind::ClosureLight { body, .. } => match body {
                ClosureBody::Expr(e) => check.expr(e),
                ClosureBody::Block(b) => check.block(b),
            },
            ExprKind::ClosureFull(f) => match &f.body {
                FnBody::Expr(e) => check.expr(e),
                FnBody::Block(b) => check.block(b),
                FnBody::External => return,
            },
            ExprKind::Lambda { body, .. } => check.expr(body),
            _ => return,
        };
        check_exit(flow, effect, op, handler.span, errors);
    }
}

fn check_exit(flow: Flow, effect: &str, op: &str, span: Span, errors: &mut Vec<Diagnostic>) {
    if !flow.has(Flow::NEXT.join(Flow::RETURN)) {
        return;
    }
    let message = if effect == "Fail" && op == "fail" {
        "[E_FAIL_HANDLER_RETURN] a Fail handler cannot return normally because Fail.fail returns never. Use `interrupt value` to supply the result of `with`, or rethrow the error.".to_string()
    } else {
        format!("[E_NEVER_HANDLER_RETURN] a handler for {effect}.{op} cannot return normally because the operation returns never. Use `interrupt value` to supply the result of `with`, or end the path without returning.")
    };
    errors.push(Diagnostic::new(message, span));
}
