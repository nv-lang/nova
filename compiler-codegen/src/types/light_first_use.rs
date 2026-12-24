// SPDX-License-Identifier: MIT OR Apache-2.0
//! D22 first use of an unannotated, immutable light closure (#2621).
//! Argument types come from the caller. Body names come from the definition.
//! The local shadow marker identifies the binding even in nested blocks.

use super::*;

pub(super) struct LightBinding {
    span: Span,
    pending: Option<(Expr, HashMap<String, TypeRef>)>,
    signature: Option<TypeRef>,
    // Earlier references which introduced immutable aliases of this binding.
    aliases: Vec<ExprId>,
}

impl<'a> TypeCheckCtx<'a> {
    pub(super) fn remember_light(&self, value: &Expr, scope: &HashMap<String, TypeRef>) -> Span {
        // An immutable alias does not create a second inference variable.
        if let ExprKind::Ident(source) = &value.kind {
            if let Some(TypeRef::Unit(site)) = scope.get(&local_shadow_key(source)) {
                if !scope.contains_key(source) && value.id.is_set() {
                    if let Some(binding) = self
                        .light_bindings
                        .borrow_mut()
                        .iter_mut()
                        .rev()
                        .find(|b| b.span == *site)
                    {
                        if let Some(sig) = binding.signature.as_ref() {
                            self.resolved_types_buf
                                .borrow_mut()
                                .insert(value.id, ResolvedType::from_type_ref(sig));
                        } else {
                            binding.aliases.push(value.id);
                        }
                        return *site;
                    }
                }
            }
        }
        if value.id.is_set()
            && matches!(&value.kind, ExprKind::ClosureLight { params, .. } if !params.is_empty())
        {
            self.light_bindings.borrow_mut().push(LightBinding {
                span: value.span,
                pending: Some((value.clone(), scope.clone())),
                signature: None,
                aliases: Vec::new(),
            });
        }
        value.span
    }

    pub(super) fn bind_first_light_call(
        &self,
        func: &Expr,
        args: &[CallArg],
        gs: &GenericScope,
        scope: &mut HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        if self.light_bindings.borrow().is_empty() {
            return;
        }
        let ExprKind::Ident(name) = &func.kind else {
            return;
        };
        if scope.contains_key(name) {
            return;
        }
        let Some(TypeRef::Unit(site)) = scope.get(&local_shadow_key(name)) else {
            return;
        };
        let index = {
            let bindings = self.light_bindings.borrow();
            let Some(index) = bindings.iter().rposition(|b| b.span == *site) else {
                return;
            };
            let binding = &bindings[index];
            if let Some(sig) = binding.signature.as_ref() {
                scope.insert(name.clone(), sig.clone());
                return;
            }
            let Some((value, _)) = binding.pending.as_ref() else {
                return;
            };
            let ExprKind::ClosureLight { params, .. } = &value.kind else {
                return;
            };
            if args.iter().any(|a| !matches!(a, CallArg::Item(_))) {
                return;
            }
            if params.len() != args.len() {
                errors.push(Diagnostic::new(
                    format!(
                        "[E_FN_VALUE_CALL_ARITY] `{name}` expects {} argument{}, found {}",
                        params.len(),
                        if params.len() == 1 { "" } else { "s" },
                        args.len(),
                    ),
                    func.span,
                ));
                return;
            }
            index
        };
        let mut inputs = Vec::with_capacity(args.len());
        for arg in args {
            let Some(ty) = self.infer_expr_type(arg.expr(), scope) else {
                return;
            };
            if typeref_mentions_any(&ty, gs)
                || !Self::ctor_arg_concrete(&ResolvedType::from_type_ref(&ty))
            {
                return;
            }
            inputs.push(ty);
        }
        // Retain the binding when an enclosing closure has not been seeded
        // yet. Only take it when we can actually recheck the whole body.
        let Some((value, mut captured)) = self.light_bindings.borrow_mut()[index].pending.take()
        else {
            return;
        };
        let ExprKind::ClosureLight { params, .. } = &value.kind else {
            return;
        };
        for (p, ty) in params.iter().zip(inputs) {
            captured.insert(closure_seed_key(&p.name), TypeRef::Unit(value.span));
            captured.insert(p.name.clone(), ty);
        }
        // The first walk checked uses independent of the formals. Recheck with
        // the caller's types under the ordinary function boundary and retain
        // only newly determined errors. No body is emitted or executed here.
        let outer = self.first_light.replace(Some(value.id));
        let mut typed = Vec::new();
        self.f1_expr(&value, gs, &mut captured, &mut typed);
        self.first_light.set(outer);
        for d in typed {
            if !errors
                .iter()
                .any(|other| other.span == d.span && other.message == d.message)
            {
                errors.push(d);
            }
        }
        if let Some(sig) = self.closure_literal_fn_typeref(&value, &captured) {
            let mut bindings = self.light_bindings.borrow_mut();
            let binding = &mut bindings[index];
            binding.signature = Some(sig.clone());
            // The ABI of the earlier references is determined at this call,
            // too. Publish to the same channel that feeds ordinary typed aliases.
            let mut types = self.resolved_types_buf.borrow_mut();
            if let Some(ty) = types.get(&value.id).cloned() {
                for id in binding.aliases.drain(..) {
                    types.insert(id, ty.clone());
                }
            }
            scope.insert(name.clone(), sig);
        }
    }
}
