//! Receiver-bound substitutions and specialization of blanket method calls.

use super::{impl_spec_base_name, CEmitter};
use crate::ast::{CallArg, Expr, ExprId, FnDecl, GenericOrigin, ReceiverKind, TypeRef};
use crate::types::ResolvedType;

impl CEmitter {
    /// Honor the checked declaration for a direct call, or the checked
    /// protocol witness when a generic body materializes its receiver.
    pub(super) fn emit_checked_blanket_call(
        &mut self, obj: &Expr, name: &str, args: &[CallArg], id: ExprId,
    ) -> Result<Option<String>, String> {
        let chosen = self.resolved_callees.get(&id)
            .and_then(|span| self.mono_method_decls_by_span.get(span))
            .filter(|f| f.receiver.as_ref().is_some_and(|r| r.kind == ReceiverKind::Instance
                && f.generics.iter().any(|g| g.name == r.type_name)));
        let recv_ty = self.recv_c_type_materialized(obj).unwrap_or_default();
        let witness = if chosen.is_none() {
            self.materialized_blanket_witness(obj, name)
        } else {
            None
        };
        let decl = chosen.or_else(|| witness
            .and_then(|w| self.mono_method_decls_by_span.get(&w.declaration)));
        let Some(f) = decl.cloned() else { return Ok(None) };
        let Some(receiver) = f.receiver.as_ref() else { return Ok(None) };
        let extra = witness.map(|w| {
            w.bindings.iter().filter(|(slot, _)| *slot != &receiver.type_name && *slot != "Self")
                .map(|(name, ty)| self.type_ref_to_c(ty).map(|c| (name.clone(), c)))
                .collect::<Result<Vec<_>, _>>()
        }).transpose()?.unwrap_or_default();
        self.emit_blanket_instance_with_bindings(&f, &receiver.type_name, obj, &recv_ty, args, id, extra)
    }

    fn materialized_blanket_witness(
        &self, obj: &Expr, method: &str,
    ) -> Option<&crate::types::BlanketBoundWitness> {
        let witnesses = self.blanket_bound_witnesses.get(method)?;
        let runtime = self.resolved_types.get(&obj.id)?;
        let param = match runtime {
            ResolvedType::TypeParam(name) => name,
            ResolvedType::Named { name, args, .. } if args.is_empty() => name,
            _ => return None,
        };
        let bounds = &self.current_fn_generics.iter().find(|g| &g.name == param)?.bounds;
        let concrete = self.current_type_subst.get(param)?;
        let mut applicable = witnesses.iter().filter(|w| bounds.iter().any(|bound| {
            matches!(bound, TypeRef::Named { path, .. }
                if path.last().is_some_and(|p| p == &w.protocol))
        }) && (
            &w.receiver == concrete || matches!(concrete, ResolvedType::Raw(c)
                if self.resolved_type_to_c(&w.receiver).ok().as_ref() == Some(c)
                    && match &w.receiver {
                        ResolvedType::Named { name, .. } => !self.type_aliases.contains_key(name),
                        _ => true,
                    })
        ));
        let first = applicable.next()?;
        applicable.all(|other| other.declaration == first.declaration).then_some(first)
    }

    /// Share the receiver ABI for both checked and inferred blanket calls.
    pub(super) fn emit_blanket_instance(
        &mut self, f: &FnDecl, key: &str, obj: &Expr, obj_ty: &str, args: &[CallArg], id: ExprId,
    ) -> Result<Option<String>, String> {
        self.emit_blanket_instance_with_bindings(f, key, obj, obj_ty, args, id, Vec::new())
    }

    fn emit_blanket_instance_with_bindings(
        &mut self, f: &FnDecl, key: &str, obj: &Expr, obj_ty: &str, args: &[CallArg], id: ExprId,
        extra: Vec<(String, String)>,
    ) -> Result<Option<String>, String> {
        let concrete = obj_ty.trim_end_matches('*').trim();
        if concrete.is_empty() || concrete == "void" { return Ok(None); }
        let Some(recv) = &f.receiver else { return Ok(None) };
        // #2553: strip the pointer only in the symbol, never in the binding.
        let mut subst = vec![(key.to_string(), obj_ty.to_string())];
        subst.extend(extra);
        for (name, ty) in self.blanket_bound_elem_bindings(f, key, obj_ty, id) {
            if !subst.iter().any(|(slot, _)| slot == &name) {
                subst.push((name, ty));
            }
        }
        let name = self.specialize_blanket_inputs(f, args, &mut subst, concrete, &f.name, id)?;
        self.register_mono_method_instance(f, subst, &name, key);
        let mut value = self.emit_expr(obj)?;
        let forced = Self::recv_forced_ptr_decl(f);
        if recv.mutable || forced {
            value = self.prepare_method_recv_for(&value, obj_ty, recv.mutable, forced, Some(obj));
        }
        let mut rendered = vec![value];
        for a in args {
            rendered.push(self.emit_expr(a.expr())?);
        }
        Ok(Some(format!("{}({})", name, rendered.join(", "))))
    }

    /// D514: different input types on the same receiver need different C
    /// symbols. Reuse method inference with the receiver binding already set.
    pub(super) fn specialize_blanket_inputs(
        &mut self, f: &FnDecl, args: &[CallArg], subst: &mut Vec<(String, String)>,
        receiver: &str, method: &str, call_id: ExprId,
    ) -> Result<String, String> {
        let kind = if f.receiver.as_ref().is_some_and(|r| r.kind == crate::ast::ReceiverKind::Static) {
            "static"
        } else {
            "method"
        };
        let base = format!("Nova_{receiver}_{kind}_{method}");
        // D355: visibility can select different blanket declarations for the
        // same concrete receiver in different modules. Qualify before applying
        // substitutions, so both calls and the instance registry use the
        // selected declaration's identity regardless of traversal order.
        let is_blanket = |decl: &FnDecl| decl.receiver.as_ref().is_some_and(|recv| {
            decl.generics.iter().any(|g| g.name == recv.type_name)
        });
        let competing_blanket = is_blanket(f) && self.mono_method_decls_by_span.values().any(|other| {
            other.span != f.span && other.name == f.name && is_blanket(other)
                && other.receiver.as_ref().map(|recv| &recv.kind)
                    == f.receiver.as_ref().map(|recv| &recv.kind)
        });
        let base = if competing_blanket {
            format!("{base}__ov{}_{}", f.span.file_id, f.span.start)
        } else {
            base
        };
        if (!f.has_gen_inputs() && !self.node_substs.contains_key(&call_id))
            || f.generics.iter().all(|g| subst.iter().any(|(n, _)| n == &g.name)) {
            return Ok(base);
        }
        let mut extra = self.resolve_method_level_subst(f, args, subst, method, call_id)?;
        extra.retain(|(n, _)| !subst.iter().any(|(bound, _)| bound == n));
        let name = Self::compute_mono_name(&base, &extra);
        subst.extend(extra);
        Ok(name)
    }

    /// Bindings of a blanket's bound typevars from the receiver `recv_c`, CHAINED
    /// through sibling bounds: `fn[C Iter[I], I Next[T]] C @collect()` binds `I` from
    /// `C`'s `@iter()` and then `T` from `I`'s `@next()` (registry 221.1 #1403 -- the
    /// three call sites each copied the one-level half, `T` stayed free and every
    /// `[]X.collect()` typed `Vec[nova_int]`: a `[]Rec` sorted with the int stride).
    /// Per bound: the generic-instance `@<proto>()` return (Option payload), else the
    /// receiver's own `#impl(Proto[<elem>])` spec, for a CONCRETE implementor like
    /// `CharsIter` with no type-args ([M-next-collect-value-record]).
    pub(super) fn blanket_bound_elem_bindings(
        &self, fd: &FnDecl, recv_tv: &str, recv_c: &str, call_id: ExprId,
    ) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        // D355 can introduce a type variable in the receiver bound without
        // allocating an explicit argument slot. Use the checked witness for
        // those variables before the legacy convention-based binding.
        if fd.generics.iter().any(|g| g.origin == GenericOrigin::Receiver) {
            if let Some(channel) = self.node_substs.get(&call_id) {
                for (name, ty) in channel {
                    if name == "Self" || fd.generics.iter().any(|g| &g.name == name) {
                        continue;
                    }
                    if let Ok(c) = self.resolved_type_to_c(ty) {
                        if !c.is_empty() && c != "void*" {
                            out.push((name.clone(), c));
                        }
                    }
                }
            }
        }
        let mut work = vec![(recv_tv.to_string(), recv_c.to_string())];
        while let Some((tv, c)) = work.pop() {
            let Some(g) = fd.generics.iter().find(|g| g.name == tv) else { continue };
            let key = self.recv_key_from_c(&c);
            let base = key.find("____").map_or(key.as_str(), |i| &key[..i]);
            for bound in &g.bounds {
                let TypeRef::Named { path: bpath, generics: bgens, .. } = bound else { continue };
                let proto = bpath.last().cloned().unwrap_or_default();
                let elem = self.infer_mono_method_ret_with_args(&c, &proto.to_lowercase(), &[]).or_else(|| {
                    let specs = self.type_impl_protocols.get(&key).or_else(|| self.type_impl_protocols.get(base))?;
                    let s = specs.iter().find(|s| impl_spec_base_name(s) == proto.as_str())?;
                    let arg = s[s.find('[')? + 1..s.rfind(']')?].split(',').next()?.trim().to_string();
                    let tr = TypeRef::Named { path: vec![arg], generics: vec![], span: crate::diag::Span::dummy() };
                    self.type_ref_to_c(&tr).ok().filter(|c| !c.is_empty() && c != "void*")
                });
                let Some(elem) = elem.map(|r| r.strip_prefix("NovaOpt_").map_or(r.clone(), str::to_string)) else { continue };
                for bg in bgens {
                    let TypeRef::Named { path: gp, generics: gg, .. } = bg else { continue };
                    let Some(v) = gp.last().filter(|v| gg.is_empty() && v.len() <= 2 && v.chars().all(|c| c.is_ascii_uppercase())) else { continue };
                    if v != recv_tv && !out.iter().any(|(t, _)| t == v) {
                        out.push((v.clone(), elem.clone()));
                        work.push((v.clone(), elem.clone()));
                    }
                }
            }
        }
        out
    }
}
