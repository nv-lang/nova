//! Registry 221.1 #1456: a method that `Option` / `Result` do not have is a checker error.
//!
//! Before: `Some(6).unwrap_or(0)` (retracted, D86 amendment 2026-07-07), `o.no_such_method(1)`
//! with `o Option[int]`, `os[2].unwrap_or(0)` over `Vec[Option[int]]`, `Some(Some(3)).flatten()`
//! -- `nova check` was green and the C compiler refused the program (`member reference type
//! 'NovaOpt_nova_int' is not a pointer`, `no member named ...`), or the call slid into another
//! type's method. The instance-overload check judges only the receivers it can type cheaply and
//! only types whose method set is complete in the extern signatures; a sum declared in Nova
//! source (`Option`, `Result`, the other prelude sums, a program's own) fell through both.
//!
//! The method set of `Option` and `Result` is: the methods declared for them in the prelude, the
//! bare-`T` blankets (`fn[T] T @m`) and the compiler's intrinsics -- nothing else answers a call
//! on them. The receiver is typed by the full inference (the checker channel when it is silent),
//! so every receiver shape is judged: a binding, a constructor call, an index, a field.
//! `unwrap` is retracted too (D85/D86) but is still served by the emitter (the map-spread
//! desugaring synthesises `.get(k).unwrap()`); refusing it is a decision of its own.
//!
//! Registry 221.1 #2615 extends the existence check to declared sums. A
//! receiver may be the result of a call such as `item.get(key).unwrap()`.
//! Look up both declared and synthesized methods, protocol defaults and
//! generic extensions before refusing it. The receiver form `@.method()`
//! already has a check in the member pass (#2529).

use super::*;

impl<'a> TypeCheckCtx<'a> {
    // #2527: a field does not confer the unrelated receiver's method.
    // Leave generic payloads, callable fields and blanket extensions to
    // their respective resolution paths.
    fn foreign_field_method(&self, name: &str, recv: &TypeRef, method: &str) -> bool {
        if self.method_overloads(name, method).is_some() { return false; }
        let Some(td) = self.types_get_here(name) else { return false };
        if !td.generics.is_empty() { return false; }
        let field = match &td.kind {
            TypeDeclKind::Record(fs) => fs.iter().find(|f| f.name == method).map(|f| &f.ty),
            TypeDeclKind::NamedTuple(fs) => fs.iter().find(|f| f.name == method).map(|f| &f.ty),
            _ => None,
        };
        field.is_some_and(|ty| self.peel_func_shape_depth(ty, 0).is_none())
            && !self.prefix_generic_method_exists(recv, method)
            && self.sig.method_table.iter().any(|(other, methods)| {
                other != name && methods.get(method).is_some_and(|fs| fs.iter().any(|f|
                    f.receiver.as_ref().is_some_and(|r| matches!(r.kind, ReceiverKind::Instance))))
            })
    }

    /// №2586 (221.1): the method set of a raw pointer is D216's built-in operations plus
    /// the methods of its pointee (one-level auto-deref, D216 §5). A primitive or `()`
    /// pointee is judged here, where the checker's knowledge is complete (same
    /// calibration as the primitive gate in `check_instance_overload`). A declared named
    /// pointee is judged by the member pass on the pointee itself (`f3_check_member_ctx`,
    /// the rules of a direct call on that type); anything else keeps the fall-through.
    fn check_pointer_receiver_method(
        &self,
        pointee: &TypeRef,
        method: &str,
        span: crate::diag::Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        // `dist` is refused by its own, more specific diagnostic (E_POINTER_DIST_RENAMED,
        // `check_instance_overload`); a second refusal here would break that fixture's
        // "only the pinned errors" contract (neg/d216_ptr_dist_renamed_neg.nv).
        if is_raw_pointer_intrinsic_method(method) || method == "dist" {
            return;
        }
        let pointee = pointee.strip_modifiers();
        // The lookup key of `()` is `unit`, as for a direct receiver of that type.
        let name = match pointee {
            TypeRef::Unit(_) => "unit",
            TypeRef::Named { path, .. } => match path.last() {
                Some(n) if is_primitive_recv_name(n) => n.as_str(),
                _ => return,
            },
            _ => return,
        };
        if self.method_overloads(name, method).is_some()
            || crate::codegen::emit_c::CEmitter::primitive_instance_method_known(name, method)
            || self.prefix_generic_method_exists(pointee, method)
        {
            return;
        }
        let shown = if name == "unit" { "()" } else { name };
        errors.push(Diagnostic::new(
            format!(
                "[E_UNKNOWN_METHOD] no method `{method}` on a raw pointer to `{shown}` -- a raw \
                 pointer has the operations of D216 (`read`, `write`, `offset`, ...) and, through \
                 the one-level auto-deref, the methods of its pointee, which has none by that \
                 name.\n  \
                 fix: check the method name for a typo; a null test is `p == (0 as *T)`, and a \
                 nullable pointer is `Option[*T]` (D216)."
            ),
            span,
        ));
    }

    pub(super) fn check_receiver_method_exists(
        &self,
        obj: &Expr,
        method: &str,
        scope: &HashMap<String, TypeRef>,
        span: crate::diag::Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        if method == "unwrap" {
            return;
        }
        // The full inference first; the checker channel when it is silent (an element
        // read out of `Vec[Option[int]]` by index is typed there).
        let channel = || {
            obj.id.is_set().then(|| self.resolved_types_buf.borrow().get(&obj.id).cloned()).flatten()
                .and_then(|rt| Self::resolved_to_typeref(&rt, obj.span))
        };
        let Some(t) = self.infer_expr_type(obj, scope).or_else(channel) else { return };
        let peeled = t.strip_modifiers();
        // №2586 (221.1): a raw pointer answers the operations of D216 and, through the
        // one-level auto-deref, the methods of its pointee. Nothing else: a pointer type
        // takes no method declaration, and an unjudged name reached the emitter, which
        // has no arm for it and emitted `NULL` for a `*()` receiver (the condition was
        // constant false) and `p->name()` for the others. The pointee is judged where the
        // checker's knowledge of its method set is complete: a primitive or `()`.
        if let TypeRef::Pointer(pointee, _) = peeled {
            self.check_pointer_receiver_method(pointee, method, span, errors);
            return;
        }
        let TypeRef::Named { path, .. } = peeled else { return };
        let Some(name) = path.last() else { return };
        if self.foreign_field_method(name, peeled, method) {
            errors.push(Diagnostic::new(
                format!("[E_RECV_METHOD_MISMATCH] `{name}.{method}` is a non-callable field and the method belongs to another type"),
                span,
            ));
            return;
        }
        if !matches!(name.as_str(), "Option" | "Result") {
            if matches!(obj.kind, ExprKind::SelfAccess) || matches!(method, "into" | "try_into")
                || self.t_provides_method(name, method)
            {
                return;
            }
            let expanded = self.spell_through_aliases(peeled);
            let TypeRef::Named { path, span: ty_span, .. } = expanded.strip_modifiers() else { return };
            let Some(owner) = path.last() else { return };
            let Some(decl) = self.type_decl_by_reference(path, *ty_span) else { return };
            if !matches!(decl.kind, TypeDeclKind::Sum(_))
                || self.t_provides_method(owner, method)
                || self.prefix_generic_method_exists(&expanded, method)
                || self.protocol_method_satisfiable_for(owner, method)
                || crate::codegen::emit_c::CEmitter::primitive_instance_method_known(owner, method)
                || already_refused_as_unknown_method(errors, span, method)
                || e7320_slot(errors, span, method).is_some()
            {
                return;
            }
            errors.push(Diagnostic::new(
                format!("[E7320] no field or method `{method}` on type `{owner}`"),
                span,
            ));
            return;
        }
        let declared = self.sig.method_table.get(name.as_str()).is_some_and(|m| m.contains_key(method));
        if declared
            || self.prefix_generic_method_exists(peeled, method)
            || crate::codegen::emit_c::CEmitter::primitive_instance_method_known(name, method)
        {
            return;
        }
        errors.push(Diagnostic::new(
            format!(
                "[E7320] no field or method `{method}` on type `{name}` -- `{name}` has the methods declared \
                 for it in the prelude, the bare-`T` blankets and the intrinsics, nothing else (`x ?? v` \
                 replaces the retracted `unwrap_or`, D86)"
            ),
            span,
        ));
    }
}
