//! Registry 221.1 #1616 (D488): how a call passes an argument is decided by the function
//! the call resolved to, never by a same-named function of another module.
//!
//! Before: the call site read a free function's parameter conventions from two tables keyed
//! by the BARE name -- `free_fn_inout_params` (a `mut` parameter is passed by pointer) and
//! `free_fn_byref_params` (a large `ro` value by address, R3). The first was filled by every
//! forward declaration, the last one written winning: with `backups.stamp(ms int)` and
//! `respond.stamp(mut r Rec)` in one unit, `backups`'s own call `stamp(ms)` reached the right
//! C symbol and passed `&ms` -- the address of the argument as its value, a different result
//! on every run. The definition side was right all along: it reads its own parameters.
//!
//! The conventions are now recorded per DECLARATION (its span, the identity the checker's
//! `resolved_callees` channel carries), and a call takes those of the declaration it
//! resolved to. Without a channel entry the bare name is used only when every free function
//! of that name passes its arguments the same way; when they differ there is no right
//! guess, and the emitter stops with an internal error instead of choosing one.

use super::CEmitter;
use crate::ast::{ExprId, FnDecl};

impl CEmitter {
    /// Record a free function's `mut`-pointer flags under its declaration (all of them,
    /// all-`false` included: "this declaration passes nothing by pointer" is an answer).
    pub(super) fn record_free_fn_inout(&mut self, f: &FnDecl, flags: Vec<bool>) {
        let decls = self.free_fn_inout_params.entry(f.name.clone()).or_default();
        if let Some(slot) = decls.iter_mut().find(|(sp, _)| *sp == f.span) {
            slot.1 = flags;
        } else {
            decls.push((f.span, flags));
        }
    }

    /// The `mut`-pointer flags of the callee of this call: the resolved declaration's, or
    /// the name's when all its declarations agree. `None` -- nothing passed by pointer.
    pub(super) fn callee_inout_flags(&self, name: &str, call_id: ExprId) -> Option<Vec<bool>> {
        let decls = self.free_fn_inout_params.get(name)?;
        let flags = match self.resolved_callees.get(&call_id) {
            // The checker named the declaration: its flags, or none when the name's
            // entries are other functions (a generic callee, another unit's function).
            Some(decl) => decls.iter().find(|(sp, _)| sp == decl).map(|(_, f)| f.clone())?,
            None => Self::agreed(name, decls.iter().map(|(_, f)| f))?,
        };
        flags.iter().any(|b| *b).then_some(flags)
    }

    pub(super) fn build_sum_byref_map(&mut self, module: &crate::ast::Module) {
        for item in &module.items {
            let crate::ast::Item::Fn(f) = item else { continue };
            if f.is_external || !f.generics.is_empty() {
                continue;
            }
            let flags: Vec<_> = f.params.iter().map(|p| {
                let byref = !p.is_mut && !p.consume && !p.is_variadic && !p.is_const
                    && self.type_ref_to_c(&p.ty).is_ok_and(|ty| self.is_large_value_sum(&ty));
                (p.name.clone(), byref)
            }).collect();
            if flags.iter().any(|(_, byref)| *byref) {
                self.sum_byref_by_decl.insert(f.span, flags);
            }
        }
    }

    pub(super) fn sum_param_byref(&self, span: crate::diag::Span, index: usize) -> bool {
        self.sum_byref_by_decl.get(&span)
            .and_then(|flags| flags.get(index))
            .is_some_and(|(_, flag)| *flag)
    }

    /// The declaration supplies the sum convention even for an overloaded
    /// function or one taken as a value. Other types keep the existing map.
    pub(super) fn callee_byref_flags(&self, name: &str, call_id: ExprId) -> Option<Vec<(String, bool)>> {
        let resolved = self.resolved_callees.get(&call_id);
        let decl = resolved.or_else(|| {
            let decls = self.free_fn_inout_params.get(name)?;
            match decls.as_slice() {
                [(span, _)] => Some(span),
                _ => None,
            }
        });
        let mut flags = match (resolved, self.free_fn_byref_decl.get(name)) {
            (Some(decl), Some(own)) if decl != own => None,
            _ => self.free_fn_byref_params.get(name).cloned(),
        };
        if let Some(sum_flags) = decl.and_then(|span| self.sum_byref_by_decl.get(span)) {
            match &mut flags {
                Some(flags) => {
                    for ((_, flag), (_, sum_flag)) in flags.iter_mut().zip(sum_flags) {
                        *flag |= sum_flag;
                    }
                }
                None => flags = Some(sum_flags.clone()),
            }
        }
        flags
    }

    fn is_large_value_sum(&self, ty: &str) -> bool {
        self.value_sum_layouts.get(ty).is_some_and(|(size, _)| {
            *size > super::value_abi::VALUE_BYREF_THRESHOLD_BYTES
        })
    }

    pub(super) fn closure_param_byref(&self, ty: &str) -> bool {
        self.is_large_value_sum(ty) || self.value_param_is_large(ty)
    }

    pub(super) fn closure_param_c(&self, ty: &str) -> String {
        if self.closure_param_byref(ty) {
            format!("{ty}*")
        } else {
            ty.to_string()
        }
    }

    pub(super) fn closure_param_decl(&self, index: usize, name: &str, ty: &str) -> String {
        if self.closure_param_byref(ty) {
            format!("{ty}* _nova_closure_arg_{index}")
        } else {
            format!("{ty} {}", Self::mangle_field_name(name))
        }
    }

    pub(super) fn emit_closure_param_bindings<'a>(
        &mut self, names: impl Iterator<Item = &'a str>, param_tys: &[String],
    ) {
        for (index, (name, ty)) in names.zip(param_tys).enumerate() {
            if self.closure_param_byref(ty) {
                self.line(&format!("{ty} {} = *_nova_closure_arg_{index};", Self::mangle_field_name(name)));
            }
        }
    }

    pub(super) fn emit_closure_argument(
        &mut self, arg: &crate::ast::CallArg, ty: Option<&String>,
    ) -> Result<String, String> {
        use crate::ast::ExprKind;
        let expr = arg.expr();
        let mut arg = self.emit_expr(expr)?;
        let Some(ty) = ty.filter(|ty| self.closure_param_byref(ty)) else { return Ok(arg); };
        if matches!(expr.kind, ExprKind::RefArg(_)) {
            return Ok(arg);
        }
        if self.is_fluent_value_ptr_for_target(expr, ty) {
            arg = format!("(*({arg}))");
        } else if self.byref_arg_direct_addr_ok(expr) {
            return Ok(format!("(&({arg}))"));
        }
        let temp = self.fresh_tmp();
        self.line(&format!("{ty} {temp} = {arg};"));
        Ok(format!("(&{temp})"))
    }

    /// One convention for every declaration of `name`, or `None` when none passes
    /// anything specially; two that differ are an internal error -- no guess is right.
    fn agreed<'f>(name: &str, mut all: impl Iterator<Item = &'f Vec<bool>>) -> Option<Vec<bool>> {
        let first = all.next()?.clone();
        for other in all {
            if *other != first {
                panic!(
                    "internal compiler error (registry 221.1 #1616): a call to `{name}` has no \
                     resolved callee, and the free functions named `{name}` in this compile \
                     unit pass their parameters differently (a `mut` parameter by pointer in \
                     one, by value in another). Choosing either would pass the argument the \
                     wrong way for the other; the call must take its callee from the \
                     checker's resolved-callee channel."
                );
            }
        }
        Some(first)
    }
}

#[cfg(test)]
mod tests {
    use super::CEmitter;

    #[test]
    fn declarations_that_agree_give_their_convention() {
        let a = vec![false, true];
        let b = vec![false, true];
        assert_eq!(CEmitter::agreed("f", [&a, &b].into_iter()), Some(vec![false, true]));
        assert_eq!(CEmitter::agreed("f", std::iter::empty()), None);
    }

    #[test]
    #[should_panic(expected = "#1616")]
    fn declarations_that_differ_are_no_guess() {
        let by_value = vec![false];
        let by_pointer = vec![true];
        CEmitter::agreed("stamp", [&by_value, &by_pointer].into_iter());
    }
}
