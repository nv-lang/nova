//! D514: a call on a tuple receiver (`fn (gen[T], gen[U]) @swap()`, called as
//! `p.swap()`) is lowered to a static specialization. The receiver's elements
//! fix the declaration's parameters; two receivers with different elements get
//! two C functions. The declaration is chosen by matching its element types
//! against the receiver's, never by the order the module declared them in, so
//! `(gen[T], int)` answers before `(gen[T], gen[U])` and that one before a
//! blanket on any receiver. Nothing is boxed: the parameter is the tuple
//! struct itself and the result is the tuple struct of the declared result.
//!
//! Lives beside `slice_recv_dispatch`; `emit_c.rs` only calls in.

use crate::ast::{Expr, FnDecl, ReceiverKind, TypeRef, tuple_receiver_key};
use crate::ast::{CallArg, ExprId};

/// The receiver's spelling in a C symbol: `Tuple_2_8_nova_int_8_nova_str`.
fn symbol_receiver(tuple_c: &str) -> String {
    tuple_c.trim_start_matches('_').to_string()
}

impl super::CEmitter {
    /// The C type of a tuple literal whose elements are all written types and
    /// none is a local's name: the tuple type a static method is called on.
    pub(super) fn written_tuple_c(&self, types: &[TypeRef]) -> Option<String> {
        let mut elems = Vec::with_capacity(types.len());
        for ty in types {
            let TypeRef::Named { path, generics, .. } = ty else { return None };
            let name = path.last()?;
            if !generics.is_empty() || self.var_types.contains_key(name) { return None; }
            elems.push(self.type_ref_to_c(ty).ok()?);
        }
        Some(self.register_mono_tuple(&elems))
    }

    /// One overload choice for inference and lowering. A receiver may be
    /// hoisted to a temporary after checking, so the call ID is authoritative.
    fn checked_tuple_call(
        &self,
        id: ExprId,
        name: &str,
    ) -> Option<(&FnDecl, &crate::types::TupleCallChoice)> {
        let choice = self.tuple_call_choices.get(&id)?;
        let decl = self.mono_method_decls_by_span.get(&choice.declaration)?;
        (decl.name == name && decl.receiver.as_ref()?.tuple_arity().is_some()).then_some((decl, choice))
    }

    /// The declaration order determines the substitution order, including
    /// dependent parameters the receiver binds in the method's own list.
    fn tuple_receiver_c_bindings(
        &self,
        decl: &FnDecl,
        subst: &std::collections::HashMap<String, TypeRef>,
    ) -> Option<Vec<(String, String)>> {
        decl.generics.iter().filter_map(|g| subst.get(&g.name).map(|t| (&g.name, t)))
            .map(|(name, ty)| self.type_ref_to_c(ty).ok().map(|c| (name.clone(), c)))
            .collect()
    }

    fn materialized_tuple_call(
        &self, obj: &Expr, method: &str,
    ) -> Result<Option<(&FnDecl, std::collections::HashMap<String, TypeRef>)>, String> {
        // The call in a generic body was checked against its protocol.
        // Specialization materializes the receiver; use its checked witness.
        let Some(witnesses) = self.tuple_bound_witnesses.get(method) else { return Ok(None) };
        if self.current_type_subst.is_empty() {
            return Ok(None);
        }
        let Some(recv_c) = self.recv_c_type_materialized(obj) else { return Ok(None) };
        let mut matching = witnesses.iter()
            .filter(|w| self.type_ref_to_c(&w.receiver).ok().as_deref() == Some(&recv_c));
        let Some(witness) = matching.next() else { return Ok(None) };
        if matching.any(|other| other.declaration != witness.declaration) {
            return Err(format!("Conflicting implementations of method `{method}` for tuple `{recv_c}`."));
        }
        let Some(decl) = self.mono_method_decls_by_span.get(&witness.declaration) else {
            return Ok(None);
        };
        Ok(crate::types::tuple_receiver::tuple_receiver_subst(decl, &witness.receiver)
            .map(|bindings| (decl, bindings)))
    }

    pub(super) fn tuple_call_ret_c(
        &self, expr: &Expr, obj: &Expr, method: &str,
    ) -> Option<String> {
        let (decl, bindings) = self.checked_tuple_call(expr.id, method)
            .map(|(decl, choice)| (decl, choice.bindings.clone()))
            .or_else(|| self.materialized_tuple_call(obj, method).ok().flatten())?;
        let concrete = crate::types::subst_typeref(decl.return_type.as_ref()?, &bindings);
        let c = self.type_ref_to_c(&concrete).ok()?;
        (!c.is_empty() && c != "void*").then_some(c)
    }

    /// The call lowered to its specialization, or `None` when the receiver is
    /// not a tuple or no declaration of the method fits it. A static method is
    /// written on the types themselves, `(int, str).make(1, "x")`.
    pub(super) fn emit_tuple_receiver_call(
        &mut self,
        obj: &Expr,
        method: &str,
        args: &[CallArg],
        call_id: ExprId,
    ) -> Result<Option<String>, String> {
        let checked = self.checked_tuple_call(call_id, method)
            .map(|(decl, choice)| (decl, choice.bindings.clone()));
        let Some((decl, bindings)) = (match checked {
            Some(choice) => Some(choice),
            None => self.materialized_tuple_call(obj, method)?,
        }) else { return Ok(None) };
        let decl = decl.clone();
        let statics = decl.receiver.as_ref().is_some_and(|r| r.kind == ReceiverKind::Static);
        let subst = &bindings;
        let Some(TypeRef::Tuple(elements, _)) = subst.get("Self") else { return Ok(None) };
        let mut elems = Vec::with_capacity(elements.len());
        for ty in elements {
            elems.push(self.type_ref_to_c(ty).map_err(|e| self.err_no_int_fallback(
                &format!("method `.{method}` on a tuple"), &e))?);
        }
        let tuple_c = self.register_mono_tuple(&elems);
        let key = tuple_receiver_key(elems.len());
        let Some(mut type_subst) = self.tuple_receiver_c_bindings(&decl, subst) else {
            return Ok(None);
        };
        // Two declarations of one method on receivers of one arity and kind are
        // told apart by their number, as every other overload is.
        let same_shape = |f: &FnDecl| {
            f.name == method && f.receiver.as_ref().zip(decl.receiver.as_ref()).is_some_and(|(r, d)| {
                r.kind == d.kind && r.tuple_arity() == d.tuple_arity()
            })
        };
        let mut siblings: Vec<crate::diag::Span> = self.mono_method_decls_by_span.values()
            .filter(|f| same_shape(f)).map(|f| f.span).collect();
        siblings.sort_by_key(|sp| (sp.file_id, sp.start));
        let overload_index = siblings.iter().position(|sp| *sp == decl.span).unwrap_or(0);
        // The receiver parameter itself, and `Self` in the signature and body.
        type_subst.push((key.clone(), tuple_c.clone()));
        type_subst.push(("Self".to_string(), tuple_c.clone()));
        let mono_name = self.specialize_blanket_inputs(
            &decl,
            args,
            &mut type_subst,
            &symbol_receiver(&tuple_c),
            method,
            call_id,
        )?;
        let mono_name = if overload_index > 0 { format!("{mono_name}__ov{overload_index}") } else { mono_name };
        self.register_mono_method_instance(&decl, type_subst, &mono_name, &key);
        let mut arg_strs = Vec::new();
        if !statics {
            arg_strs.push(self.emit_expr(obj)?);
        }
        for a in args {
            arg_strs.push(self.emit_expr(a.expr())?);
        }
        Ok(Some(format!("{}({})", mono_name, arg_strs.join(", "))))
    }
}
