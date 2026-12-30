//! D488 rule 2 (owner, 2026-10-01; plan 172.15 Ф.1-бис): how a `ro` value is passed is
//! decided by its SIZE -- up to three machine words inclusive by copy, larger by a pointer
//! to the caller's place. The threshold is ONE named constant of the compiler for every
//! place that decides the passing (a `ro` parameter, a `ro @` receiver, a `-> ro T`
//! result); a number in an expression is not a threshold (D488 «Правило»). A build key,
//! if one ever appears, is one for the whole program: the oracle and Carina must pass a
//! value the same way, since Carina calls the functions of the shell the oracle emits.
//!
//! Before: `param_is_auto_byref` compared `s > 16` -- the SysV register boundary, which
//! the owner's decision of 2026-08-08 (plan 172.15 п.4) replaced with «at least 24 bytes,
//! as in Swift».

use crate::ast::{Expr, ExprKind};

/// Three machine words on a 64-bit target: a `ro` value of at most this many bytes is
/// passed by copy, a larger one by a hidden read-only pointer (D488 rule 2).
pub(super) const VALUE_BYREF_THRESHOLD_BYTES: i64 = 3 * 8;

/// Registry 221.1 #1598 (D488 rule 2): the `ro @` receiver of a value record (`NovaValue_X` /
/// `NovaTuple_X`) of at most `VALUE_BYREF_THRESHOLD_BYTES` is passed BY COPY; a larger one and
/// every `mut @` stay a pointer. Before, the receiver was a pointer at any size ("receiver ABI
/// A6" of plan 172.4) while a `ro` PARAMETER already followed the size rule -- two rules for
/// one decision. This is the one door both sides of the ABI ask: the definition
/// (`receiver_c_type`) and every call that builds the receiver argument.
///
/// Pinned to a pointer whatever the size: a type that must not be copied -- `#no_copy`,
/// `consume`, `#zero_on_move` (a copy would not be zeroed), `#share` (its value is shared) --
/// recorded in `recv_pinned_c` where the type is emitted. The answer per C type is remembered
/// on first ask, so a definition and a call can never disagree even if a size were learned
/// late; an unknown size answers "pointer".
impl super::CEmitter {
    pub(super) fn recv_by_copy(&self, c_ty: &str, recv_mutable: bool) -> bool {
        if recv_mutable {
            return false;
        }
        let base = c_ty.trim_start_matches("const ").trim().trim_end_matches('*');
        if !Self::is_value_struct(base) {
            return false;
        }
        if let Some(v) = self.recv_by_copy_memo.borrow().get(base) {
            return *v;
        }
        let v = !self.recv_pinned_c.contains(base)
            && self
                .value_struct_size_align(base, 0)
                .map_or(false, |(size, _)| size <= VALUE_BYREF_THRESHOLD_BYTES);
        self.recv_by_copy_memo.borrow_mut().insert(base.to_string(), v);
        v
    }

    /// Adapt the caller's receiver slot to the selected method's ABI (D488).
    /// Heap handles already carry the object address in either mode.
    pub(super) fn self_call_argument(&self, self_c: &str, callee_mut: bool, forced_ptr: bool) -> String {
        let storage = self_c.trim_end();
        let base = storage.strip_suffix('*').unwrap_or(storage);
        let by_copy = if Self::is_primitive_mut_recv_base(base) {
            !callee_mut
        } else if Self::is_value_struct(base) {
            self.recv_by_copy(storage, callee_mut || forced_ptr)
        } else {
            return "nova_self".into();
        };
        match (by_copy, storage.ends_with('*')) {
            (true, true) => "(*nova_self)",
            (false, false) => "(&nova_self)",
            _ => "nova_self",
        }
        .into()
    }

    /// Is `nova_self` of the method being emitted a POINTER to the receiver? Read from its
    /// registered C type (`receiver_c_type` decided it, #1598: a small `ro @` value record is
    /// a copy now). The receiver type's NAME used to answer "pointer" for every value record;
    /// it is asked only when `nova_self` has no registered type.
    pub(super) fn self_receiver_is_pointer(&self) -> bool {
        match self.var_types.get("nova_self") {
            Some(c) => Self::is_value_struct_ptr(c) || Self::is_primitive_mut_recv_ptr(c),
            None => self
                .current_receiver_type
                .as_deref()
                .map(|t| t != "str" && self.value_record_names.contains(t))
                .unwrap_or(false),
        }
    }

    pub(super) fn returns_receiver_address(&self, result: &str) -> bool {
        self.var_types.get("nova_self").is_some_and(|ty| {
            ty == result && (Self::is_value_struct_ptr(ty) || Self::is_primitive_mut_recv_ptr(ty))
        })
    }

    /// D132 lowers a fluent method to a block ending in `@`. Specialized
    /// methods emit that tail outside the ordinary function-body path.
    pub(super) fn emit_specialized_tail(
        &mut self,
        tail: &crate::ast::Expr,
        result: &str,
        with_target: bool,
    ) -> Result<String, String> {
        let by_address = self.returns_receiver_address(result);
        let previous = self.in_recv_ptr_return_position.replace(by_address);
        let emitted = if with_target {
            self.emit_expr_with_target_type(tail, result)
        } else {
            self.emit_expr(tail)
        };
        self.in_recv_ptr_return_position.set(previous);
        emitted
    }

    /// A receiver that must stay a pointer although the method is not `mut @`: a fluent
    /// `-> @` returns the receiver itself (its chain must reach the caller's binding, the
    /// #1395 carrier), and `consume @` takes the receiver over. Read from the declaration.
    pub(super) fn recv_forced_ptr_decl(f: &crate::ast::FnDecl) -> bool {
        f.returns_receiver || f.receiver.as_ref().map_or(false, |r| r.consume)
    }

    /// Registry 221.1 #1664: is `obj`, whose C type is a STARRED value struct
    /// (`NovaValue_X*`), the PLACE of a value record rather than a raw `*T`? A
    /// fluent `-> @` returns the receiver's place as `NovaValue_X*` (D409, #1598),
    /// and its `.write(v)` / `.read()` are the record's methods, not the pointer
    /// intrinsics -- `f.bump().write(5)` was printed as a store through the
    /// pointer. The C type cannot tell them apart (`*mut Pt` is `NovaValue_Pt*`
    /// too); the checker's type of the expression can: a record, not a pointer.
    pub(super) fn starred_value_is_place(&self, obj: &crate::ast::Expr, obj_ty: &str) -> bool {
        Self::is_value_struct_ptr(obj_ty)
            && matches!(self.resolved_types.get(&obj.id), Some(crate::types::ResolvedType::Named { .. }))
    }

    /// The same, for a call that holds only the registered signature.
    pub(super) fn sig_recv_forced_ptr(&self, sig: &super::MethodSig) -> bool {
        sig.recv_consume
            || sig.fn_span.map_or(false, |sp| self.fluent_recv_fn_spans.contains(&sp))
    }

    /// Match the callee's receiver ABI (D226, D488). Mutable scalar
    /// receivers need their original place. For value records, an
    /// immutable borrow can use a copy when the size and sharing rules
    /// permit it. Callers with a forced pointer use the helper below.
    pub(super) fn prepare_method_recv(
        &mut self,
        obj_c: &str,
        obj_ty: &str,
        recv_mutable: bool,
        obj_ast: Option<&Expr>,
    ) -> String {
        self.prepare_method_recv_for(obj_c, obj_ty, recv_mutable, false, obj_ast)
    }

    /// #1598: `forced_ptr` -- the callee keeps a pointer receiver although not `mut @`
    /// (`-> @`, `consume @`). It decides only the value-record branch.
    pub(super) fn prepare_method_recv_for(
        &mut self,
        obj_c: &str,
        obj_ty: &str,
        recv_mutable: bool,
        forced_ptr: bool,
        obj_ast: Option<&Expr>,
    ) -> String {
        // №377 (D216 §5, owner decision 2026-08-06, variant A — auto-deref
        // for METHOD calls through a typed pointer): mirrors the sibling
        // `ExprKind::Member` field-access arm's `is_double_ptr` check
        // (in `emit_c.rs`). A typed pointer `*T`/`*mut T`
        // over a HEAP record `T` is represented in C as `Nova_T**` (double
        // pointer) — `Nova_T` itself already a pointer typedef, so ONE
        // level of deref (`*obj_c`) is required before the receiver
        // reaches the callee's expected `Nova_T*` ABI. Before this fix
        // `prepare_method_recv` had NO case for this shape at all — it
        // fell through to the plain pass-through `else` branch below, and
        // the method received the ADDRESS OF THE POINTER VARIABLE itself
        // (one level too shallow) — reading garbage off the wrong memory.
        // (`p.method()` returned an address-like value while `p.field`/
        // `p.read().method()` were already correct — exactly the
        // asymmetry №377 reported.) Scoped identically to the field-arm
        // sibling (`ends_with("**")`, no `Nova_`-prefix gate): a
        // value-record raw pointer (`*SomeValueRecordT`) stays
        // single-starred (`NovaValue_T*`) — `SomeValueRecordT`'s OWN C repr
        // is already a bare (non-pointer) struct — so this branch is
        // unreachable for that shape and cannot interfere with the
        // `is_value_struct_val` branch below. Checked FIRST/`return`s —
        // the (already-dereferenced) `Nova_T*` needs no further
        // address-taking, mirroring how a plain (non-pointer) heap-record
        // receiver already passes straight through in the final `else`.
        let trimmed_recv_ty = obj_ty.trim_start_matches("const ").trim();
        if trimmed_recv_ty.ends_with("**") {
            return format!("(*{})", obj_c.trim());
        }
        // [M-static-selfreturn-value-mangle-conflict] (Plan 172.13): a lazy
        // module-level const (`const ZERO = Complex(0, 0)`, non-constexpr
        // init) is `ExprKind::Ident("ZERO")` at the AST level — indistinguishable
        // from a plain local variable to `is_lvalue_receiver`. Originally this
        // LOWERED to a getter CALL (`nova_const_ZERO()`, an rvalue) — treating
        // it as addressable emitted `&(nova_const_ZERO())`, an address-of-
        // rvalue CC-FAIL (`ZERO.is_zero()` on a lazy-const named-tuple/value-
        // record). `[M-lazy-const-init-race]` (2026-07-09) retired the getter
        // in favour of a bare `_nova_const_ZERO_value` global read, which IS
        // genuinely addressable now — but the forced hoist-to-temp below is
        // harmless (an extra copy, not a correctness issue) and is kept as-is
        // rather than risk a new address-of-static-global path this guard was
        // never exercised against.
        let is_lazy_const_ident = matches!(&obj_ast.map(|e| &e.kind),
            Some(ExprKind::Ident(name)) if obj_ast.map_or(false, |e| self.lazy_const_sym(e.span.file_id, name).is_some()));
        let addressable = !is_lazy_const_ident && obj_ast
            .map(|e| Self::is_lvalue_receiver(e) || self.is_fluent_projection(e))
            .unwrap_or_else(|| Self::looks_like_ident_str(obj_c));

        // A resolved fluent call can already carry its pointer ABI in
        // obj_ty. A following by-copy method still takes the value.
        if Self::is_value_struct_ptr(trimmed_recv_ty)
            && self.recv_by_copy(trimmed_recv_ty, recv_mutable || forced_ptr)
            && obj_ast.is_some_and(|e| self.is_fluent_value_ptr_for_target(
                e, trimmed_recv_ty.trim_end_matches('*')))
        {
            return format!("(*({}))", obj_c.trim());
        }
        if Self::is_value_struct_val(obj_ty) {
            // #1598 (D488 rule 2): the callee takes a small `ro @` receiver by copy --
            // the value itself; a fluent `-> @` pointer result is dereferenced.
            if self.recv_by_copy(obj_ty, recv_mutable || forced_ptr) {
                if let Some(e) = obj_ast {
                    if self.is_fluent_value_ptr_for_target(e, obj_ty) {
                        return format!("(*{})", obj_c.trim());
                    }
                }
                return obj_c.to_string();
            }
            // Plan 184 (Р7): the receiver may ITSELF be a value-record fluent
            // `-> @` result — already a `ref Self` pointer (`NovaValue_X*`, the
            // emit-fact from `fn_ret_*`). This is a chain of depth ≥ 3 whose inner
            // links produced the receiver. Thread that pointer straight through:
            // materialize-and-address (the rvalue branch below) would copy the
            // receiver into a fresh value slot — a `NovaValue_X = NovaValue_X*`
            // type error AND a dropped mutation for every remaining link. The
            // pointer already aliases the original binding, so pass it verbatim.
            if let Some(e) = obj_ast {
                if self.is_fluent_value_ptr_for_target(e, obj_ty) {
                    return obj_c.to_string();
                }
            }
            // 172.4 Ф.3 A6: value-record (D226) И named-tuple (always-pointer
            // receiver) — единая адаптация: lvalue → &(obj), rvalue → hoist+&tmp.
            // recv_mutable для receiver-адреса иррелевантен (как у VR): mut/ro
            // одинаково передают указатель на slot; ro callee просто не мутирует.
            if addressable {
                format!("&({})", obj_c.trim())
            } else {
                let tmp = self.fresh_tmp();
                self.line(&format!("{} {} = {};", obj_ty, tmp, obj_c));
                format!("&{}", tmp)
            }
        } else if recv_mutable && Self::is_primitive_mut_recv_base(obj_ty) {
            // Owner fix 2026-08-09 (closes №468, R5 `02-types.md:16101`):
            // `mut @` on a primitive is now by-pointer too (mirrors the
            // value-struct branch above), UNLIKE the primitive's `ro`
            // form which stays plain by-value (unaffected, falls to the
            // final `else`). `recv_mutable` — unlike the value-struct arm —
            // IS the gate here: a primitive's `ro`-method C signature never
            // takes a pointer, so passing `&obj` there would be an ABI
            // mismatch, not just a redundant address.
            if addressable {
                format!("&({})", obj_c.trim())
            } else {
                let tmp = self.fresh_tmp();
                self.line(&format!("{} {} = {};", obj_ty, tmp, obj_c));
                format!("&{}", tmp)
            }
        } else {
            obj_c.to_string()
        }
    }
}
