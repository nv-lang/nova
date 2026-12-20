//! Receiver-bound substitutions and specialization of blanket method calls.

use super::{impl_spec_base_name, CEmitter};
use crate::ast::{CallArg, ExprId, FnDecl, GenericOrigin, TypeRef};

impl CEmitter {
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
