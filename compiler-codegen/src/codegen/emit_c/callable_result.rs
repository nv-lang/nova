//! Signature of a function returned by another invocation (#53, #90, #2606).
//! The expression being called is the source of truth for both inference and
//! dispatch. A bare factory name can refer to different declarations in two
//! modules and is unavailable after the first step of a chain.

use super::*;

impl CEmitter {
    pub(super) fn returned_callback_sig(&self, value: &Expr) -> Option<(Vec<String>, String)> {
        use crate::types::ResolvedType as R;

        // D102 normalization wraps the call in an evaluation-order block.
        // Its trailing call retains the outer expression id. Never strip a
        // user block (its tail has a distinct id), or emit its tail alone.
        fn callee(expr: &Expr) -> Option<&Expr> {
            let call = match &expr.kind {
                ExprKind::Block(block) if expr.id.is_set() => {
                    block.trailing.as_deref().filter(|tail| tail.id == expr.id)?
                }
                _ => expr,
            };
            match &call.kind {
                ExprKind::Call { func, .. } => Some(func),
                _ => None,
            }
        }

        let func = callee(value)?;
        let mut current = value;
        let mut calls = 0;
        while let Some(earlier) = callee(current) {
            // The checker may only know the first result of make()()().
            // Peel one returned function per intervening invocation.
            if current.id.is_set() {
                let result = self.resolved_types.get(&current.id).and_then(|ty| {
                    (0..calls).try_fold(ty, |ty, _| match ty {
                        R::Func { ret, .. } => Some(ret.as_ref()),
                        _ => None,
                    })
                });
                if let Some(sig) = result.and_then(|ty| self.fn_value_sig_from_rt(ty)) {
                    return Some(sig);
                }
            }
            current = earlier;
            calls += 1;
        }
        // Keep declaration-based resolution for a named function type or
        // a result which cannot be reconstructed from the expression.
        for id in [value.id, func.id] {
            if id.is_set() {
                if let Some(sig) = self.resolved_callees.get(&id)
                    .and_then(|span| self.fn_returns_fn_sig_by_decl.get(span))
                {
                    return Some(sig.clone());
                }
            }
        }
        // Generic free functions bypass ordinary forward declaration. A
        // factory parameterized only by effects has a fixed closure ABI.
        if let ExprKind::Ident(name) = &func.unwrap_turbofish().kind {
            if !self.resolved_callee_is_concrete(name, Some(value.id)) {
                if let Some(decl) = self.mono_fn_decl_for_call(value.span.file_id, name, Some(value.id)) {
                    if !decl.generics.is_empty()
                        && decl.generics.iter().all(|param| param.effects_bound || !param.forbid.is_empty())
                    {
                        if let Some(ret) = &decl.return_type {
                            let previous = self.current_ref_file.replace(Some(decl.span.file_id));
                            let sig = self.fn_value_sig_from_rt(&R::from_type_ref(ret));
                            self.current_ref_file.set(previous);
                            if sig.is_some() {
                                return sig;
                            }
                        }
                    }
                }
            }
        }
        let name = match &func.unwrap_turbofish().kind {
            ExprKind::Ident(n) => n,
            ExprKind::Path(parts) if parts.len() == 1 => parts.first()?,
            ExprKind::Member { name, .. } if !name.starts_with('@') => name,
            _ => return None,
        };
        self.callable_return_sig(name).cloned()
    }
}
