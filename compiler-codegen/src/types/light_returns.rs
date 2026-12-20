// SPDX-License-Identifier: MIT OR Apache-2.0
//! Result inference for unannotated light closures with explicit returns (#2612).
//! Collect values in F1 while local and pattern bindings are still in scope.
//! The caller suspends this collection at every nested function or task.

use super::*;

#[derive(Default)]
pub(super) struct LightReturns {
    values: Vec<(Span, ResolvedType, Option<i128>)>,
    unresolved: bool,
}

impl<'a> TypeCheckCtx<'a> {
    pub(super) fn light_exit(
        &self,
        value: Option<&Expr>,
        span: Span,
        scope: &HashMap<String, TypeRef>,
        gs: &GenericScope,
    ) {
        if self.light_returns.borrow().is_none() {
            return;
        }
        let ty = match value {
            Some(e) => self
                .infer_expr_type(e, scope)
                .filter(|ty| !typeref_mentions_any(ty, gs))
                .map(|ty| ResolvedType::from_type_ref(&ty)),
            None => Some(ResolvedType::Unit),
        };
        let mut exits = self.light_returns.borrow_mut();
        let Some(exits) = exits.as_mut() else { return };
        match ty {
            Some(ResolvedType::Never) => {}
            Some(rt) if Self::ctor_arg_concrete(&rt) => {
                exits
                    .values
                    .push((span, rt, value.and_then(loop_exit_const::exit_value)));
            }
            _ => exits.unresolved = true,
        }
    }

    pub(super) fn finish_light_returns(
        &self,
        b: &Block,
        scope: &HashMap<String, TypeRef>,
        gs: &GenericScope,
        errors: &mut Vec<Diagnostic>,
        first_use: bool,
    ) -> Option<ResolvedType> {
        let has_returns = self.light_returns.borrow().as_ref().is_some_and(|xs| {
            !xs.unresolved && (!xs.values.is_empty() || (first_use && b.trailing.is_some()))
        });
        if !has_returns {
            return None;
        }
        if !block_exits(b, ExitProof::Any) {
            let local = self.scope_with_block_lets(b, scope);
            let tail = b.trailing.as_deref();
            self.light_exit(tail, tail.map_or(b.span, |e| e.span), &local, gs);
        }
        let returns = self.light_returns.take()?;
        if returns.unresolved {
            return None;
        }
        match Self::join_branch_types(&returns.values) {
            Ok(ty) => ty,
            Err((first, other)) => {
                errors.push(
                    Diagnostic::new("[E7301] incompatible return types in closure", other)
                        .with_note_at("other return in this closure", first),
                );
                None
            }
        }
    }
}
