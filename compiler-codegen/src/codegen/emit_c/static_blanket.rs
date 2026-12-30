//! Registry 221.1 #895, second carrier: emitting a STATIC type-set blanket
//! call on a primitive (`i64.from_ordinal(3)` against
//! `fn[T SignedInts] T.from_ordinal(i int) -> T`).
//!
//! The blanket is registered under its typevar (`("T", "from_ordinal")`), so the
//! Path-form static dispatch, keyed by the receiver (`("i64", ..)`), never saw it
//! and fell through to "Path call return type unknown". The checker now names
//! the callee in `resolved_callees` (`types/static_blanket.rs`, where the set
//! bound is judged); this reads that answer and mono's the declaration for
//! `T := <primitive>` — the static twin of the instance blanket dispatch
//! (`Nova_<concrete>_method_<m>`), named `Nova_<prim>_static_<m>`.

use super::CEmitter;

impl CEmitter {
    pub(super) fn try_static_set_blanket_call(
        &mut self,
        recv_seg: &str,
        method: &str,
        args: &[crate::ast::CallArg],
        call_id: crate::ast::ExprId,
    ) -> Result<Option<String>, String> {
        let Some(prim_c) = Self::primitive_name_to_c(recv_seg) else { return Ok(None) };
        let Some(span) = self.resolved_callees.get(&call_id).copied() else { return Ok(None) };
        let Some(fn_decl) = self.mono_method_decls_by_span.get(&span).filter(|decl| {
            decl.name == method && decl.receiver.as_ref().is_some_and(|recv| {
                matches!(recv.kind, crate::ast::ReceiverKind::Static)
                    && decl.generics.iter().any(|g| g.name == recv.type_name)
            })
        }).cloned() else { return Ok(None) };
        let recv = fn_decl.receiver.as_ref().expect("checked static blanket receiver");
        let mut type_subst = vec![(recv.type_name.clone(), prim_c.to_string())];
        let mono_name = self.specialize_blanket_inputs(
            &fn_decl, args, &mut type_subst, recv_seg, method, call_id,
        )?;
        self.register_mono_method_instance(&fn_decl, type_subst, &mono_name, recv_seg);
        let mut arg_strs = Vec::with_capacity(args.len());
        for a in args {
            arg_strs.push(self.emit_expr(a.expr())?);
        }
        Ok(Some(format!("{}({})", mono_name, arg_strs.join(", "))))
    }
}
