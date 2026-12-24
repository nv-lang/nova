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

impl BoundCtx<'_, '_> {
    /// Apply the type arguments of the selected declaration. A variable that
    /// occurs only in the callback result still needs inference from its body.
    pub(super) fn trailing_result(
        &self,
        call: &Expr,
        callee: Option<(&FnDecl, &[crate::argbind::ArgBinding])>,
        scope: &HashMap<String, TypeRef>,
        result: TypeRef,
    ) -> Option<TypeRef> {
        let Some((fd, supplied)) = callee else {
            return Some(result);
        };
        let mut names: HashSet<_> = fn_generic_scope(fd).into_keys().collect();
        if fd.receiver.is_some() {
            names.insert("Self".to_owned());
        }
        if !result.uses_any_type_param(&names) {
            return Some(result);
        }
        let ExprKind::Call { func, args, .. } = &call.kind else {
            return None;
        };
        let mut types = HashMap::new();
        if let ExprKind::TurboFish { type_args, .. } = &func.kind {
            for (gp, arg) in fd.explicit_generics().iter().zip(type_args) {
                types.insert(gp.name.clone(), arg.clone());
            }
        }
        for (param, binding) in fd.params.iter().zip(supplied) {
            let Some(name) = Self::param_generic_name(&param.ty, &fd.generics) else {
                continue;
            };
            if types.contains_key(&name) {
                continue;
            }
            if let Some(ty) = binding
                .supplied(args)
                .and_then(|a| self.bound_operand_type(a.expr(), scope))
            {
                types.insert(name, ty);
            }
        }
        names.retain(|n| !types.contains_key(n));
        (!result.uses_any_type_param(&names)).then(|| subst_typeref(&result, &types))
    }
}

impl<'a> TypeCheckCtx<'a> {
    /// A trailing block has a callback result even without a tail expression.
    /// Use the last bound parameter when concrete. Otherwise infer the result
    /// from explicit exits with the same collector as a light closure.
    pub(super) fn f1_trailing_block(
        &self,
        call: crate::ast::ExprId,
        b: &Block,
        gs: &GenericScope,
        scope: &mut HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let expected = self.trailing_results.borrow().get(&call).cloned();
        let outer = self.current_fn_return_ty.replace(expected.clone());
        match expected.as_ref().map(TypeRef::strip_modifiers) {
            Some(TypeRef::Unit(_)) => {
                self.unit_block_returns
                    .replace(Some(UnitBlockReturns::default()));
            }
            None => {
                self.light_returns.replace(Some(LightReturns::default()));
            }
            Some(_) => {}
        }
        self.f1_block(b, gs, scope, errors);
        self.current_fn_return_ty.replace(outer);
        if let Some(ret) = expected {
            if let Some(pending) = self.unit_block_returns.take() {
                errors.extend(pending.diagnostics);
            } else {
                let local = self.scope_with_block_lets(b, scope);
                self.check_return_compat_in_block(b, &ret, gs, &local, errors);
                self.check_return_compat_tail_block(b, &ret, gs, &local, errors);
            }
        } else if let Some(ty) = self.finish_light_returns(b, scope, gs, errors, true) {
            if let Some(ret) = Self::resolved_to_typeref(&ty, b.span).filter(|_| call.is_set()) {
                self.trailing_results.borrow_mut().insert(call, ret);
            }
        }
    }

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
