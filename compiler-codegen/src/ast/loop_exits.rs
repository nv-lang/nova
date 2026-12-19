//! D485 lexical break targets, shared by branch typing and C lowering.
use super::*;

impl Block {
    pub(crate) fn has_loop_break(&self) -> bool {
        LoopWalk(|_: Option<&Expr>| true).block(self)
    }

    pub(crate) fn any_loop_break<'a>(
        &'a self,
        visit: impl FnMut(Option<&'a Expr>) -> bool,
    ) -> bool {
        LoopWalk(visit).block(self)
    }
}

struct LoopWalk<F>(F);

impl<F> LoopWalk<F> {
    fn stmt<'a>(&mut self, s: &'a Stmt) -> bool
    where
        F: FnMut(Option<&'a Expr>) -> bool,
    {
        match s {
            Stmt::Break { value, .. } => (self.0)(value.as_ref()),
            Stmt::Expr(e)
            | Stmt::Throw { value: e, .. }
            | Stmt::Defer { body: e, .. }
            | Stmt::AssertStatic { expr: e, .. }
            | Stmt::Assume { expr: e, .. } => self.expr(e),
            Stmt::Let(l) => self.expr(&l.value),
            Stmt::Const(c) => self.expr(&c.value),
            Stmt::Assign { target, value, .. } => self.expr(target) || self.expr(value),
            Stmt::Return { value, .. } => value.as_ref().map(|x| self.expr(x)).unwrap_or(false),
            // Continue belongs to enclosing loop scope but does not
            // break out — does NOT count as break.
            Stmt::ConsumeReceiver(_) | Stmt::Continue(_) => false,
            // ConsumeScope opens new block-scope but same loop scope —
            // a break inside still targets enclosing loop.
            Stmt::ConsumeScope { init, body, .. } => self.expr(init) || self.block(body),
            // Ghost / unused-here statement kinds — no break possible.
            Stmt::Apply { .. } | Stmt::Calc { .. } | Stmt::Reveal { .. } => false,
            // Plan 136: tuple destructuring — check all lhs + rhs.
            Stmt::TupleAssign { lhs, rhs, .. } => {
                lhs.iter().any(|x| self.expr(x)) || rhs.iter().any(|x| self.expr(x))
            }
        }
    }

    fn block<'a>(&mut self, b: &'a Block) -> bool
    where
        F: FnMut(Option<&'a Expr>) -> bool,
    {
        for s in &b.stmts {
            if self.stmt(s) {
                return true;
            }
        }
        if let Some(t) = b.trailing.as_ref() {
            if self.expr(t) {
                return true;
            }
        }
        false
    }

    fn expr<'a>(&mut self, e: &'a Expr) -> bool
    where
        F: FnMut(Option<&'a Expr>) -> bool,
    {
        match &e.kind {
            // Control-flow descents within same loop scope:
            ExprKind::If { cond, then, else_ } => {
                if self.expr(cond) {
                    return true;
                }
                if self.block(then) {
                    return true;
                }
                match else_ {
                    Some(ElseBranch::Block(b)) => self.block(b),
                    Some(ElseBranch::If(e)) => self.expr(e),
                    None => false,
                }
            }
            ExprKind::IfLet {
                scrutinee,
                then,
                else_,
                ..
            } => {
                if self.expr(scrutinee) {
                    return true;
                }
                if self.block(then) {
                    return true;
                }
                match else_ {
                    Some(ElseBranch::Block(b)) => self.block(b),
                    Some(ElseBranch::If(e)) => self.expr(e),
                    None => false,
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                if self.expr(scrutinee) {
                    return true;
                }
                arms.iter().any(|a| match &a.body {
                    MatchArmBody::Expr(e) => self.expr(e),
                    MatchArmBody::Block(b) => self.block(b),
                })
            }
            ExprKind::Block(b) => self.block(b),
            ExprKind::Select { arms } => arms.iter().any(|arm| self.block(&arm.body)),
            ExprKind::With { body, .. }
            | ExprKind::Forbid { body, .. }
            | ExprKind::Realtime { body, .. }
            | ExprKind::Supervised { body, .. } => self.block(body),
            ExprKind::Detach(_) | ExprKind::Blocking(_) | ExprKind::Spawn(_) => false,
            // Compositional expressions — recurse into sub-exprs:
            ExprKind::Throw(inner) | ExprKind::Try(inner) | ExprKind::Bang(inner) => {
                self.expr(inner)
            }
            ExprKind::Coalesce(a, b) => self.expr(a) || self.expr(b),
            ExprKind::As(inner, _) | ExprKind::Is(inner, _) => self.expr(inner),
            ExprKind::Binary { left, right, .. } => self.expr(left) || self.expr(right),
            ExprKind::Unary { operand, .. } => self.expr(operand),
            ExprKind::Member { obj, .. } => self.expr(obj),
            ExprKind::Index { obj, index } => self.expr(obj) || self.expr(index),
            ExprKind::TurboFish { base, .. } => self.expr(base),
            ExprKind::Call { func, args, .. } => {
                if self.expr(func) {
                    return true;
                }
                args.iter().any(|a| self.expr(a.expr()))
            }
            ExprKind::Interrupt(inner) => inner.as_ref().map(|e| self.expr(e)).unwrap_or(false),
            ExprKind::TupleLit(elems) => elems.iter().any(|x| self.expr(x)),
            // ArrayLit/MapLit/RecordLit value positions — break could
            // appear inside e.g. `[if c { break } else { x }]`, so recurse.
            ExprKind::ArrayLit(elems) => elems.iter().any(|el| match el {
                ArrayElem::Item(e) | ArrayElem::Spread(e) => self.expr(e),
            }),
            ExprKind::RecordLit { fields, .. } => fields
                .iter()
                .any(|f| f.value.as_ref().is_some_and(|v| self.expr(v))),
            ExprKind::MapLit { elems, .. } => elems.iter().any(|elem| match elem {
                MapElem::Pair(k, v) => self.expr(k) || self.expr(v),
                MapElem::Spread(v) => self.expr(v),
            }),
            ExprKind::Range { start, end, .. } => start.iter().chain(end).any(|e| self.expr(e)),
            ExprKind::InterpolatedStr { parts } => parts.iter().any(|part| {
                matches!(part,
                InterpStrPart::Expr { expr, .. } if self.expr(expr))
            }),
            // **STOP**: nested loop bodies — their breaks target inner
            // scope, not ours. Conservative: do NOT descend.
            ExprKind::Loop { .. }
            | ExprKind::While { .. }
            | ExprKind::WhileLet { .. }
            | ExprKind::For { .. }
            | ExprKind::ParallelFor { .. } => false,
            // **STOP**: closure/handler bodies — different scope.
            ExprKind::Lambda { .. }
            | ExprKind::ClosureLight { .. }
            | ExprKind::ClosureFull(_)
            | ExprKind::HandlerLit { .. }
            | ExprKind::ProtocolLit { .. } => false,
            // Everything else — literals, idents, paths, range, ghost
            // quantifiers, tagged templates, etc. — cannot contain a
            // break targeting the enclosing loop.
            _ => false,
        }
    }
}
