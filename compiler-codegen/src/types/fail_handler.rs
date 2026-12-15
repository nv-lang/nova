// SPDX-License-Identifier: MIT OR Apache-2.0
//! D31 / D61: Fail.fail returns never. Inline handlers are lowered to
//! handler methods only during emission, after the handler-literal pass.

use super::*;

/// A return ends a function, but is precisely the invalid path in a
/// never-operation handler. Keep it separate from falling through to the
/// next statement, including when only one arm returns.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Flow {
    Diverges,
    FallsThrough,
    Returns,
}

use Flow::*;

struct Check<'a>(&'a HashMap<ExprId, ResolvedType>);

impl Check<'_> {
    fn block(&self, b: &Block) -> Flow {
        for s in &b.stmts {
            let flow = match s {
                Stmt::Return { .. } => Returns,
                Stmt::Throw { .. } => Diverges,
                Stmt::Expr(e) => self.expr(e),
                Stmt::Let(d) => self.expr(&d.value),
                Stmt::Assign { value, .. } => self.expr(value),
                Stmt::ConsumeScope { body, .. } => self.block(body),
                _ => FallsThrough,
            };
            if flow != FallsThrough {
                return flow;
            }
        }
        b.trailing.as_deref().map_or(FallsThrough, |e| self.expr(e))
    }

    fn expr(&self, e: &Expr) -> Flow {
        match &e.kind {
            ExprKind::Interrupt(_) | ExprKind::Throw(_) => Diverges,
            ExprKind::Block(b) => self.block(b),
            ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                self.block(then).max(match else_ {
                    Some(ElseBranch::Block(b)) => self.block(b),
                    Some(ElseBranch::If(e)) => self.expr(e),
                    None => FallsThrough,
                })
            }
            ExprKind::Match { arms, .. } => arms
                .iter()
                .map(|arm| match &arm.body {
                    MatchArmBody::Expr(e) => self.expr(e),
                    MatchArmBody::Block(b) => self.block(b),
                })
                .max()
                .unwrap_or(FallsThrough),
            ExprKind::Call { .. } if expr_diverges(e) => Diverges,
            // F1 has already resolved never-returning calls and marked
            // non-exiting loops (including the break check, #1384).
            _ if matches!(self.0.get(&e.id), Some(ResolvedType::Never)) => Diverges,
            _ => FallsThrough,
        }
    }
}

pub(super) fn check(
    binding: &WithBinding,
    types: &HashMap<ExprId, ResolvedType>,
    errors: &mut Vec<Diagnostic>,
) {
    if !has_fail_effect(std::slice::from_ref(&binding.effect)) {
        return;
    }
    let check = Check(types);
    let flow = match &binding.handler.kind {
        ExprKind::ClosureLight { body, .. } => match body {
            ClosureBody::Expr(e) => check.expr(e),
            ClosureBody::Block(b) => check.block(b),
        },
        ExprKind::ClosureFull(f) => match &f.body {
            FnBody::Expr(e) => check.expr(e),
            FnBody::Block(b) => check.block(b),
            FnBody::External => return,
        },
        _ => return,
    };
    if flow != Diverges {
        errors.push(Diagnostic::new(
            "[E_FAIL_HANDLER_RETURN] a Fail handler cannot return normally because Fail.fail returns never. Use `interrupt value` to supply the result of `with`, or rethrow the error.".to_string(),
            binding.handler.span,
        ));
    }
}
