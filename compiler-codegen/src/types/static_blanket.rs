//! Registry 221.1 #895, second carrier: a STATIC type-set blanket
//! (`fn[T SignedInts] T.from_ordinal(i int) -> T`, the form D310 spells out as
//! `fn[T SignedInts] T.parse(...)`) called on a primitive (`i64.from_ordinal(3)`).
//!
//! The Path-call check returned early for every primitive receiver with fewer
//! than two own overloads, so the call was accepted without an answer: no
//! callee, no type in the channel. The blanket is registered under its typevar
//! (`"T"`), never under `"i64"`, and the emitter then died on
//! "Path call return type unknown". This resolves the candidate here, where the
//! set bound is known, and writes both answers into the channel; the emitter
//! mono's the callee the channel names.
//!
use super::*;
use crate::argbind::{bind_call_args, ArgBinding};

struct Candidate<'a> {
    decl: &'a FnDecl,
    subst: HashMap<String, TypeRef>,
    result: TypeRef,
}

impl<'a> TypeCheckCtx<'a> {
    /// Compare the result (or a formal parameter) using ordinary assignability.
    pub(super) fn static_type_accepts(&self, expected: &TypeRef, actual: &TypeRef, gs: &GenericScope) -> bool {
        if typeref_equal(expected, actual) {
            return true;
        }
        let name = String::from("$static_overload_operand");
        let probe = Expr::new(ExprKind::Ident(name.clone()), actual.span());
        let scope = HashMap::from([(name, actual.clone())]);
        let _probe = self.coerce_probe();
        matches!(self.assignable(&probe, expected, gs, gs, &scope), Compat::Ok)
    }

    fn static_blanket_dominates(
        &self, left: &Candidate<'_>, right: &Candidate<'_>, gs: &GenericScope,
    ) -> bool {
        let left_variadic = left.decl.params.last().is_some_and(|p| p.is_variadic);
        let right_variadic = right.decl.params.last().is_some_and(|p| p.is_variadic);
        if left_variadic != right_variadic {
            return !left_variadic;
        }
        let generic_names = |f: &FnDecl| f.generics.iter().map(|g| g.name.clone()).collect::<HashSet<_>>();
        let left_names = generic_names(left.decl);
        let right_names = generic_names(right.decl);
        let mut narrower = false;
        for (a, b) in left.decl.params.iter().zip(&right.decl.params) {
            let a_generic = typeref_mentions_any(&a.ty, &left_names);
            let b_generic = typeref_mentions_any(&b.ty, &right_names);
            if a_generic != b_generic {
                if a_generic { return false; }
                narrower = true;
                continue;
            }
            let a = subst_typeref(&a.ty, &left.subst);
            let b = subst_typeref(&b.ty, &right.subst);
            if !self.static_type_accepts(&b, &a, gs) { return false; }
            narrower |= !self.static_type_accepts(&a, &b, gs);
        }
        narrower && left.decl.params.len() == right.decl.params.len()
    }

    /// The caller has already checked ordinary methods of the concrete receiver.
    /// Record the choice only after applicability and structural specificity agree.
    pub(super) fn record_static_set_blanket_call(
        &self,
        concrete: &str,
        method: &str,
        at: Span,
        call_id: ExprId,
        args: &[CallArg],
        explicit: &[TypeRef],
        expected: Option<&TypeRef>,
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) -> bool {
        let receiver = prim_ref(concrete, at);
        let mut seen = HashSet::new();
        let mut candidates = Vec::new();
        let mut found = false;
        let mut failed_bounds = Vec::new();
        for overloads in self.sig.method_table.values().filter_map(|methods| methods.get(method)) {
            for &f in overloads {
                let Some(recv) = &f.receiver else { continue };
                if recv.kind != ReceiverKind::Static || !self.sig.method_visible_at(f, at)
                    || !seen.insert(f.span)
                {
                    continue;
                }
                let Some(recv_g) = f.generics.iter().find(|g| g.name == recv.type_name) else { continue };
                if !recv_g.bounds.iter().any(|bound| self.set_accepts(bound, concrete, &mut HashSet::new()).is_some()) {
                    continue;
                }
                found = true;
                let Ok(bindings) = bind_call_args(&f.params, args) else { continue };
                let slots = f.explicit_generics().iter().filter(|g| g.name != recv.type_name);
                if explicit.len() > slots.clone().count() { continue; }
                let mut subst = HashMap::from([
                    (recv.type_name.clone(), receiver.clone()),
                    ("Self".into(), receiver.clone()),
                ]);
                subst.extend(slots.zip(explicit).map(|(g, ty)| (g.name.clone(), ty.clone())));
                let mut keyword_errors = Vec::new();
                BoundCtx::check_keyword_only(&f.params, args, &bindings, method, &mut keyword_errors);
                if !keyword_errors.is_empty() { continue; }
                for (param, binding) in f.params.iter().zip(&bindings) {
                    let operands = match binding {
                        ArgBinding::Positional(i) | ArgBinding::Named(i) => std::slice::from_ref(i),
                        ArgBinding::Variadic(indices) | ArgBinding::StaticPack(indices) => indices,
                        ArgBinding::Default => &[],
                    };
                    for &index in operands {
                        let arg = &args[index];
                        let formal = if param.is_variadic && !arg.is_spread() {
                            param.ty.slice_inner().unwrap_or(&param.ty)
                        } else {
                            &param.ty
                        };
                        if let Some(actual) = BoundCtx::infer_arg_ty(arg.expr(), scope)
                            .or_else(|| self.infer_expr_type(arg.expr(), scope))
                        {
                            BoundCtx::bind_bound_operand(formal, &f.generics, actual, &mut subst);
                        }
                    }
                }
                if let (Some(ret), Some(expected)) = (&f.return_type, expected) {
                    BoundCtx::bind_bound_operand(ret, &f.generics, expected.clone(), &mut subst);
                }
                if self.overload_applicability_with_subst(f, args, gs, scope, Some(&subst), false) != Some(true) {
                    continue;
                }
                let mut rejected = Vec::new();
                for g in &f.generics {
                    let Some(actual) = subst.get(&g.name) else { continue };
                    for bound in &g.bounds {
                        let bound = subst_typeref(bound, &subst);
                        match Self::typeref_named_base(actual)
                            .and_then(|name| self.set_accepts(&bound, name, &mut HashSet::new()))
                        {
                            Some(true) => {}
                            Some(false) => rejected.push(Diagnostic::new(format!(
                                "[E_BOUND_NOT_SATISFIED] type `{}` does not satisfy `{}`.",
                                render_type_ref(actual), render_type_ref(&bound),
                            ), at)),
                            None => {
                                let checker = self.static_blanket_bounds.get_or_init(||
                                    BoundCtx::build(self.type_names.module(), self.sig));
                                checker.current_fn_gs.replace(gs.clone());
                                checker.check_satisfaction(actual, &bound, &g.name, method, at, &mut rejected);
                            }
                        }
                    }
                }
                if !rejected.is_empty() {
                    failed_bounds.extend(rejected.into_iter().map(|error| error.message));
                    continue;
                }
                let callee_gs = fn_generic_scope(f);
                let _probe = self.coerce_probe();
                let mut applicable = true;
                for (param, binding) in f.params.iter().zip(&bindings) {
                    let ty = subst_typeref(&param.ty, &subst);
                    if let ArgBinding::Variadic(indices) = binding {
                        for i in indices {
                            let arg = &args[*i];
                            let against = if arg.is_spread() { Some(&ty) } else { ty.slice_inner() };
                            applicable &= against.is_some_and(|against| matches!(
                                self.assignable(arg.expr(), against, gs, &callee_gs, scope),
                                Compat::Ok | Compat::Unknown
                            ));
                        }
                    } else if let Some(arg) = binding.supplied(args) {
                        applicable &= (!param.is_mut || self.expr_mode_axis_mutable_place(arg.expr()))
                            && (!param.consume || self.expr_mode_axis_consume_eligible(arg.expr()))
                            && matches!(self.assignable(arg.expr(), &ty, gs, &callee_gs, scope),
                                Compat::Ok | Compat::Unknown);
                    }
                }
                let result = f.return_type.as_ref().map(|ty| subst_typeref(ty, &subst))
                    .unwrap_or(TypeRef::Unit(at));
                if applicable && expected.is_none_or(|ty| self.static_type_accepts(ty, &result, gs)) {
                    candidates.push(Candidate { decl: f, subst, result });
                }
            }
        }
        if !found { return false; }

        let call = format!("{concrete}.{method}");
        if candidates.is_empty() {
            failed_bounds.sort();
            let message = failed_bounds.into_iter().next().unwrap_or_else(||
                format!("[E_NO_MATCHING_OVERLOAD] no overload of `{call}` matches the call"));
            errors.push(Diagnostic::new(message, at));
            return true;
        }
        let mut best = candidates.iter().filter(|candidate| !candidates.iter().any(|other|
            candidate.decl.span != other.decl.span && self.static_blanket_dominates(other, candidate, gs)
        )).collect::<Vec<_>>();
        if best.len() > 1 {
            let declarations = best.iter().map(|candidate| candidate.decl).collect::<Vec<_>>();
            if let ModeAxisVerdict::Winner(span) = self.mode_axis_tiebreak(None, &declarations, args) {
                best.retain(|candidate| candidate.decl.span == span);
            }
        }
        let [chosen] = best.as_slice() else {
            // A repeated signature on one set is already diagnosed on the
            // declaration. Reserve call-site ambiguity for distinct overloads.
            if best.iter().enumerate().any(|(index, candidate)| {
                let set = self.type_names.set_receiver(candidate.decl);
                best[index + 1..].iter().any(|other| {
                    set.zip(self.type_names.set_receiver(other.decl))
                        .is_some_and(|(left, right)| left.span == right.span)
                        && duplicate_decls::same_set_overload_sig(candidate.decl, other.decl)
                })
            }) {
                return true;
            }
            let modules = self.file_modules.borrow();
            let mut descriptions = best.iter().map(|candidate| {
                let f = candidate.decl;
                let module = modules.get(&f.span.file_id).map(|path| path.join(".")).unwrap_or_default();
                let bounds = f.generics.iter().map(|g| {
                    let bounds = g.bounds.iter().map(render_type_ref).collect::<Vec<_>>().join(" + ");
                    format!("{} {}", g.name, bounds).trim_end().to_owned()
                }).collect::<Vec<_>>().join(", ");
                format!("{module}::gen[{bounds}] {} -> {}",
                    mode_axis_candidate_desc(f), render_type_ref(&candidate.result))
            }).collect::<Vec<_>>();
            descriptions.sort();
            errors.push(Diagnostic::new(format!(
                "[E_OVERLOAD_AMBIGUOUS] no overload of `{call}` dominates after checking type-set constraints (D464). Candidates: {}.",
                descriptions.join("; ")
            ), at));
            return true;
        };
        if call_id.is_set() {
            self.resolved_callees.borrow_mut().insert(call_id, chosen.decl.span);
            self.resolved_types_buf.borrow_mut().insert(
                call_id, Self::mark_type_params(ResolvedType::from_type_ref(&chosen.result), gs),
            );
            let slots = chosen.decl.generics.iter().filter_map(|g| {
                chosen.subst.get(&g.name).map(|ty| {
                    (g.name.clone(), Self::mark_type_params(ResolvedType::from_type_ref(ty), gs))
                })
            }).collect();
            self.record_inferred_substs(call_id, slots, &chosen.subst);
        }
        true
    }
}
