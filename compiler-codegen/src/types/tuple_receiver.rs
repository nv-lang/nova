//! D514. A tuple receiver (`fn (gen[T], gen[U]) @swap()`) shares one table
//! entry per arity with every other receiver of that arity. A call picks its
//! declaration by matching the element types structurally; the entry's order
//! never decides anything.
use super::*;
use crate::ast::{GenericOrigin, tuple_receiver_key};

/// Element bindings of `f`'s receiver parameters for a receiver `recv`.
/// `None` when the arity, a concrete element or a repeated parameter differs.
pub(crate) fn tuple_receiver_subst(f: &FnDecl, recv: &TypeRef) -> Option<HashMap<String, TypeRef>> {
    let declared = f.receiver.as_ref()?.receiver_ty.as_ref()?;
    if !matches!((declared, recv), (TypeRef::Tuple(..), TypeRef::Tuple(..))) {
        return None;
    }
    structural_receiver_subst(f, declared, recv)
}

pub(super) fn slice_receiver_subst(f: &FnDecl, recv: &TypeRef) -> Option<HashMap<String, TypeRef>> {
    f.slice_element()?;
    let declared = f.receiver.as_ref()?.receiver_ty.as_ref()?;
    // The existing slice adaptation accepts fixed storage at the outer layer.
    let adapted;
    let recv = if let TypeRef::FixedArray(_, item, span) = recv {
        adapted = TypeRef::Array(item.clone(), *span);
        &adapted
    } else {
        recv
    };
    structural_receiver_subst(f, declared, recv)
}

fn structural_receiver_subst(
    f: &FnDecl, declared: &TypeRef, recv: &TypeRef,
) -> Option<HashMap<String, TypeRef>> {
    // A dependent element may refer to a parameter of the explicit list,
    // e.g. `(gen[T Source[K]], K) @read[K]`. Its occurrence here fixes K.
    let names: HashSet<String> = f
        .generics
        .iter()
        .filter(|g| matches!(g.origin, GenericOrigin::Receiver | GenericOrigin::SliceElement | GenericOrigin::List))
        .map(|g| g.name.clone())
        .collect();
    let mut subst = HashMap::new();
    use crate::const_fn_trampoline::{canonicalize_array_to_vec, unify_type};
    // D239: []T and Vec[T] may be nested inside a receiver. Fixed arrays
    // retain their lengths and must not match a Vec.
    unify_type(&canonicalize_array_to_vec(declared), &canonicalize_array_to_vec(recv), &names, &mut subst).ok()?;
    if f.generics.iter().any(|g| matches!(g.origin, GenericOrigin::Receiver | GenericOrigin::SliceElement) && !subst.contains_key(&g.name)) {
        return None;
    }
    subst.insert("Self".to_string(), recv.clone());
    Some(subst)
}

/// The key a receiver of this arity is looked up under, or `None` when the
/// receiver is not a tuple.
pub(crate) fn tuple_receiver_key_of(ty: &TypeRef) -> Option<String> {
    match ty {
        TypeRef::Tuple(elements, _) => Some(tuple_receiver_key(elements.len())),
        _ => None,
    }
}

/// How many receiver elements are fixed types. `(gen[T], int)` is more
/// specific than `(gen[T], gen[U])`, which is more specific than a blanket
/// on any receiver (D355: the concrete form wins).
pub(super) fn tuple_receiver_specificity(f: &FnDecl) -> usize {
    let names: HashSet<&str> = f.generics.iter().map(|g| g.name.as_str()).collect();
    fn fixed(ty: &TypeRef, names: &HashSet<&str>) -> usize {
        match ty {
            TypeRef::Named { path, generics, .. } => {
                let own = if path.len() == 1 && names.contains(path[0].as_str()) { 0 } else { 1 };
                own + generics.iter().map(|g| fixed(g, names)).sum::<usize>()
            }
            TypeRef::Tuple(items, _) => items.iter().map(|t| fixed(t, names)).sum(),
            TypeRef::Array(inner, _) | TypeRef::FixedArray(_, inner, _) => 1 + fixed(inner, names),
            _ => 0,
        }
    }
    f.receiver
        .as_ref()
        .and_then(|r| r.receiver_ty.as_ref())
        .map_or(0, |ty| fixed(ty, &names))
}

/// The one most specific declaration among `matched`, or `None` when two
/// share the top score. Declarations below the top never decide.
pub(crate) fn most_specific<'a>(matched: &[&'a FnDecl]) -> Option<&'a FnDecl> {
    let top = matched.iter().map(|f| tuple_receiver_specificity(f)).max()?;
    let mut best = matched.iter().copied().filter(|f| tuple_receiver_specificity(f) == top);
    let chosen = best.next()?;
    best.next().is_none().then_some(chosen)
}

/// The receiver as written, for a diagnostic.
pub(super) fn spell_receiver(f: &FnDecl) -> String {
    f.receiver
        .as_ref()
        .and_then(|r| r.receiver_ty.as_ref())
        .map_or_else(|| f.receiver.as_ref().map_or(String::new(), |r| r.type_name.clone()), render_type_ref)
}

/// A parameter named in both the tuple and the explicit list has one
/// binding. A call may confirm it but may not replace its type.
pub(super) fn argument_error(
    f: &FnDecl, subst: &HashMap<String, TypeRef>, explicit: Option<&[TypeRef]>,
) -> Option<Diagnostic> {
    let written = explicit?;
    let declared = f.explicit_generics();
    if let Some(extra) = written.get(declared.len()) {
        return Some(extra_gen_argument(f, extra.span()));
    }
    let receiver = &f.receiver.as_ref()?.type_name;
    for (g, ty) in declared.iter().zip(written) {
        let Some(actual) = subst.get(&g.name) else { continue };
        if !type_refs_equiv_modulo_self(actual, ty, receiver) {
            return Some(Diagnostic::new(format!(
                "[E_TUPLE_RECEIVER_MISMATCH] the receiver fixes `{}` to `{}`, but the call to `{}` specifies `{}`",
                g.name, render_type_ref(actual), f.name, render_type_ref(ty)),
                ty.span(),
            ));
        }
    }
    None
}

impl<'a> TypeCheckCtx<'a> {
    /// A binding can become a method receiver even when an element (for
    /// example a Vec literal) is outside the primitive annotation channel.
    pub(super) fn tuple_literal_receiver(
        &self, value: &Expr, scope: &HashMap<String, TypeRef>,
    ) -> Option<TypeRef> {
        let ExprKind::TupleLit(elements) = &value.kind else { return None };
        if elements.len() < 2 || !self.sig.method_table.contains_key(&tuple_receiver_key(elements.len())) {
            return None;
        }
        self.tuple_literal_type(value, scope)
    }

    pub(super) fn tuple_literal_type(
        &self, value: &Expr, scope: &HashMap<String, TypeRef>,
    ) -> Option<TypeRef> {
        let ExprKind::TupleLit(elements) = &value.kind else { return None };
        let types = elements.iter().map(|el| {
            self.infer_expr_type(el, scope)
                .or_else(|| self.tuple_literal_type(el, scope))
                .or_else(|| BoundCtx::infer_arg_ty(el, scope))
        }).collect::<Option<Vec<_>>>()?;
        Some(TypeRef::Tuple(types, value.span))
    }

    /// Carry the selected overload and its receiver unification into lowering,
    /// including any method parameters bound by a dependent element.
    pub(super) fn record_tuple_call(
        &self, call_id: crate::ast::ExprId, obj: &Expr, f: &'a FnDecl,
        subst: &HashMap<String, TypeRef>, args: &[CallArg], explicit: Option<&[TypeRef]>,
        gs: &GenericScope, scope: &HashMap<String, TypeRef>, span: Span,
    ) {
        if !call_id.is_set() { return; }
        if let Some(ret) = f.return_type.as_ref() {
            self.tuple_call_results.borrow_mut().insert(call_id, subst_typeref(ret, subst));
        }
        let is_static = f.receiver.as_ref().is_some_and(|r| r.kind == crate::ast::ReceiverKind::Static);
        self.tuple_call_choices.borrow_mut().insert(call_id, TupleCallChoice {
            declaration: f.span,
            bindings: subst.clone(),
            static_receiver: (is_static && obj.id.is_set()).then_some(obj.id),
        });
        let mut bindings = subst.clone();
        for (g, arg) in f.explicit_generics().iter().zip(explicit.unwrap_or_default()) {
            bindings.entry(g.name.clone()).or_insert_with(|| arg.clone());
        }
        self.record_selected_method_bounds(f, call_id, span, &bindings, args, gs, scope);
    }

    pub(super) fn record_selected_method_bounds(
        &self, f: &'a FnDecl, call_id: crate::ast::ExprId, span: Span,
        bindings: &HashMap<String, TypeRef>, args: &[CallArg], gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) {
        if !call_id.is_set() || !f.generics.iter().any(|g| !g.bounds.is_empty()) { return; }
        let mut bindings = bindings.clone();
        let mut operands = Vec::new();
        if let Ok(mapping) = crate::argbind::bind_call_args(&f.params, args) {
            for (p, binding) in f.params.iter().zip(mapping) {
                let Some(arg) = binding.supplied(args) else { continue };
                if let Some(ty) = self.infer_expr_type(arg.expr(), scope)
                    .or_else(|| BoundCtx::infer_arg_ty(arg.expr(), scope))
                {
                    BoundCtx::bind_bound_operand(&p.ty, &f.generics, ty, &mut bindings);
                } else if arg.expr().id.is_set() {
                    operands.push((&p.ty, arg.expr().id));
                }
            }
        }
        self.selected_method_bounds.borrow_mut().push(PendingBounds {
            callee: f, id: call_id, span, bindings, operands, scope: gs.clone(),
        });
    }

    /// A static method of a tuple type, `(int, str).make(1, "x")`: its
    /// parameters come from the written types. Answers whether the call was
    /// such a method (judged or refused here, nothing left to the instance path).
    pub(super) fn check_tuple_static_call(
        &self,
        obj: &Expr,
        method: &str,
        args: &[CallArg],
        explicit: Option<&[TypeRef]>,
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        span: Span,
        call_id: crate::ast::ExprId,
        errors: &mut Vec<Diagnostic>,
    ) -> bool {
        let ExprKind::TupleLit(elements) = &obj.kind else { return false };
        let key = tuple_receiver_key(elements.len());
        let Some(decls) = self.sig.method_table.get(&key).and_then(|m| m.get(method)) else {
            return false;
        };
        // A tuple value can contain constructors or identically named
        // locals. Only bare type names with no value binding identify a
        // static call. Reject a mixed receiver before lowering it as C.
        if elements.iter().any(|e| self.infer_expr_type(e, scope).is_some()) {
            if let Some(element) = elements.iter().find(|e| {
                let name = match &e.kind {
                    ExprKind::Ident(name) => name,
                    ExprKind::Path(parts) => {
                        let Some(name) = parts.last() else { return false };
                        name
                    }
                    _ => return false,
                };
                (Self::is_primitive_type_name(name) || self.is_known_type(name) || gs.contains_key(name))
                    && self.infer_expr_type(e, scope).is_none()
            }) {
                errors.push(Diagnostic::new(
                    "[E_TUPLE_RECEIVER_MISMATCH] a receiver cannot mix types and values. Use types for a static method or values for an instance method".to_string(),
                    element.span,
                ));
                return true;
            }
            return false;
        }
        let Some(written) = crate::ast::written_tuple_type(obj) else { return false };
        let before = errors.len();
        self.walk_typeref(&written, gs, errors);
        if errors.len() != before { return true; }
        let candidates: Vec<&FnDecl> = decls.iter().copied()
            .filter(|f| self.sig.method_visible_from(f, span.file_id))
            .filter(|f| f.receiver.as_ref().is_some_and(|r| r.kind == crate::ast::ReceiverKind::Static))
            .filter(|f| tuple_receiver_subst(f, &written).is_some_and(|subst| {
                self.overload_applicability_with_subst(f, args, gs, scope, Some(&subst), false)
                    == Some(true)
            }))
            .collect();
        if candidates.is_empty() {
            // Only instance declarations carry this name. A tuple of types is
            // not a value they could be called on; nothing is left to the
            // instance path, which would lower type names as elements.
            let all_instance = decls.iter().all(|f| f.receiver.as_ref()
                .is_some_and(|r| r.kind == crate::ast::ReceiverKind::Instance));
            if !all_instance {
                errors.push(Diagnostic::new(
                    format!("[E_NO_MATCHING_OVERLOAD] no static overload of `{method}` matches \
                             the written tuple type and the supplied arguments"),
                    span,
                ));
                return true;
            }
            errors.push(Diagnostic::new(
                format!("[E_NO_MATCHING_OVERLOAD] `@{method}` is an instance method of a tuple. It is \
                         called on a value (`(1, \"x\").{method}()`); a tuple of types has no value \
                         to be its receiver"),
                span,
            ));
            return true;
        }
        let Some(f) = most_specific(&candidates) else {
            errors.push(Diagnostic::new(
                format!("[E_TUPLE_RECEIVER_AMBIGUOUS] static method `{method}` on a tuple type \
                         matches {} declarations equally well. Fix an element type or remove one \
                         declaration", candidates.len()),
                span,
            ));
            return true;
        };
        let subst = tuple_receiver_subst(f, &written).unwrap_or_default();
        if let Some(error) = argument_error(f, &subst, explicit) {
            errors.push(error);
            return true;
        }
        self.resolved_callees.borrow_mut().insert(call_id, f.span);
        self.record_tuple_call(call_id, obj, f, &subst, args, explicit, gs, scope, span);
        if let Some(ret) = &f.return_type {
            let names: HashSet<String> = f.generics.iter().map(|g| g.name.clone()).collect();
            let ordered: Vec<String> = f.generics.iter().map(|g| g.name.clone()).collect();
            if let Some((rt, bindings)) = self.resolve_return_channel(
                f.receiver.as_ref().expect("a method"), &written, ret, &names, &ordered,
                &f.params, Some((args, scope)), None,
            ) {
                self.resolved_types_buf.borrow_mut().insert(call_id, rt);
                self.record_inferred_substs(call_id, bindings, &subst);
            }
        }
        true
    }
}

impl BoundCtx<'_, '_> {
    /// Structural tuples have no nominal declaration to supply protocol methods.
    /// Only a visible D514 receiver declaration with the right contract can do so.
    pub(super) fn tuple_method_satisfies(
        &self,
        concrete: &TypeRef,
        req: &EffectMethod,
        protocol_args: &HashMap<String, TypeRef>,
        at: Span,
    ) -> bool {
        let Some(key) = tuple_receiver_key_of(concrete) else { return false };
        let Some(methods) = self.sig.method_table.get(&key).and_then(|m| m.get(&req.name)) else {
            return false;
        };
        let compatible: Vec<_> = methods.iter().copied().filter(|f| {
            if !self.sig.method_visible_at(f, at)
                || !structural_method_matches(self.sig.declared_method(f), req, concrete, protocol_args)
            {
                return false;
            }
            let Some(bindings) = tuple_receiver_subst(f, concrete) else { return false };
            let allowed = splice_row(&req.effects, protocol_args);
            if splice_row(&f.effects, &bindings).iter()
                .any(|effect| !allowed.iter().any(|slot| typeref_equal(effect, slot)))
            {
                return false;
            }
            let mut violations = Vec::new();
            for parameter in &f.generics {
                self.check_parameter_bounds(parameter, &bindings, &f.name, at, &mut violations);
            }
            violations.is_empty()
        }).collect();
        let Some(chosen) = most_specific(&compatible) else { return false };
        if req.is_static {
            self.static_bound_witnesses.borrow_mut().entry(req.span).or_default().push(
                StaticBoundWitness {
                    declaration: chosen.span,
                    receiver: concrete.clone(),
                    protocol_args: protocol_args.clone(),
                },
            );
            return true;
        }
        let mut witnesses = self.tuple_bound_witnesses.borrow_mut();
        let witnesses = witnesses.entry(req.name.clone()).or_default();
        if !witnesses.iter().any(|w| w.declaration == chosen.span
            && typeref_equal(&w.receiver, concrete)) {
            witnesses.push(TupleBoundWitness {
                declaration: chosen.span,
                receiver: concrete.clone(),
            });
        }
        true
    }
}
