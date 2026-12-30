//! Registry 221.1 #1627: the order of evaluation survives a form that writes
//! statements.
//!
//! An operand is emitted into a C expression STRING, and that string runs only
//! where the enclosing C expression is finally placed. Some forms also write C
//! STATEMENTS into `out` while being emitted (`??`, `?`, a `match` or a block
//! used as a value -- №1147 counted 27 such arms, so the question is asked of
//! the emission, not of the node's name: "did `out` grow?"). Those statements
//! land BEFORE the statement that will hold the enclosing expression, i.e.
//! before every operand emitted earlier as a string. Two wrongs followed:
//!
//! * `mark("f", 1) + (maybe(mark("g", 2)) ?? 0)` printed `g` before `f` -- the
//!   left operand's effect ran after the right operand's (D484: evaluation is
//!   left to right and observable);
//! * `false && (maybe(mark("never", 5)) ?? 0) > 3` evaluated `never` -- the
//!   right operand of `&&`/`||` ran although the left one decided (D46).
//!
//! The two doors here are the donor's (rustc_mir_build `as_operand`/`as_temp`:
//! an operand evaluated earlier is materialized into a temporary before the
//! next one is built; the right side of `&&`/`||` is lowered to a branch):
//!
//! * `spill_before(at, c, c_ty)` -- the operand `c` was emitted before `at`;
//!   statements were written after `at`. `c` is moved into a temporary
//!   declared AT `at`, so it is evaluated before them. A constant has no
//!   effect and is left alone.
//! * `lazy_right(at, op, l, r)` -- the statements written after `at` belong
//!   to the right side of a short-circuit operator: they are cut and placed
//!   inside the branch that needs them.
//!
//! The caller snapshots `self.out.len()` between the operands and asks these
//! doors only when `out` grew -- every program without such a form keeps its C
//! byte for byte.

use crate::ast::{BinOp, CallArg, Expr, ExprKind};

/// May emitting `e` write C statements? A SYNTACTIC over-approximation: the
/// truth lives in the emission (see the module doc), but a call must decide
/// BEFORE its operands are emitted, because an operand cannot be emitted
/// twice. Erring toward "yes" only adds a temporary; erring toward "no"
/// reorders the program -- so every kind not named as a pure leaf or a pure
/// wrapper answers "yes". A closure's body is not evaluated where it stands.
pub(super) fn may_write_statements(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::IntLit(_) | ExprKind::FloatLit(_) | ExprKind::StrLit(_)
        | ExprKind::HexBlobLit(_) | ExprKind::BoolLit(_) | ExprKind::UnitLit
        | ExprKind::CharLit(_) | ExprKind::NullPtrLit | ExprKind::Ident(_)
        | ExprKind::Path(_) | ExprKind::SelfAccess => false,
        ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_)
        | ExprKind::HandlerLit { .. } | ExprKind::ProtocolLit { .. } => false,
        ExprKind::Member { obj, .. } | ExprKind::TurboFish { base: obj, .. }
        | ExprKind::As(obj, _) | ExprKind::Is(obj, _)
        | ExprKind::Unary { operand: obj, .. } | ExprKind::PtrDeref { obj, .. }
        | ExprKind::RefArg(obj) => may_write_statements(obj),
        ExprKind::Index { obj, index } => may_write_statements(obj) || may_write_statements(index),
        ExprKind::Binary { left, right, .. } => may_write_statements(left) || may_write_statements(right),
        ExprKind::Call { func, args, trailing } => {
            trailing.is_some()
                || may_write_statements(func)
                || args.iter().any(|a| may_write_statements(a.expr()))
        }
        // `??`, `?`, `!!`, match/if/block values, loops, aggregate literals
        // (built field by field), interpolation (built part by part), `throw`,
        // effect scopes -- and any kind not listed above.
        _ => true,
    }
}

/// A place: reading it has no effect, and a `mut` parameter needs its
/// address -- it is never moved into a temporary.
pub(super) fn is_place(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Ident(_) | ExprKind::SelfAccess | ExprKind::Path(_) => true,
        ExprKind::Member { obj, .. } => is_place(obj),
        ExprKind::Index { obj, index } => is_place(obj) && (is_place(index) || is_literal(index)),
        _ => false,
    }
}

pub(super) fn is_literal(e: &Expr) -> bool {
    matches!(
        &e.kind,
        ExprKind::IntLit(_) | ExprKind::FloatLit(_) | ExprKind::StrLit(_) | ExprKind::HexBlobLit(_)
            | ExprKind::BoolLit(_) | ExprKind::UnitLit | ExprKind::CharLit(_) | ExprKind::NullPtrLit
    )
}

/// Moved into a temporary when a later operand may write statements: not a
/// place, not a literal, not a closure value.
///
/// A form that itself writes statements (`??`, `?`, a `match` value, ...) is
/// not moved either: its effects run in those statements, in order, when it is
/// emitted, and its value is a temporary or a field of one. Moving it would
/// only add a copy -- typed by `infer_expr_c_type`, which answered the error
/// type for `V.deserialize(sub)?` in a monomorphized body (measured on
/// std/src/encoding/serde, 2026-10-02).
fn is_hoistable(e: &Expr) -> bool {
    !is_place(e)
        && !is_literal(e)
        && matches!(
            &e.kind,
            ExprKind::Call { .. } | ExprKind::Binary { .. } | ExprKind::Unary { .. }
                | ExprKind::Member { .. } | ExprKind::Index { .. } | ExprKind::As(..)
                | ExprKind::Is(..) | ExprKind::TurboFish { .. }
        )
}

impl super::CEmitter {
    /// A call can live entirely in a C expression, with no emitted statements.
    /// C may evaluate it after its siblings. Look through eager operands only:
    /// a closure body does not execute at the point where the closure is made.
    pub(super) fn inline_call(&self, e: &Expr) -> bool {
        match &e.kind {
            // A captured precondition value has already been evaluated.
            ExprKind::Call { .. } => !self.old_snapshots.contains_key(&(e as *const Expr as usize)),
            ExprKind::Member { obj, .. } | ExprKind::TurboFish { base: obj, .. }
            | ExprKind::As(obj, _) | ExprKind::Is(obj, _)
            | ExprKind::Unary { operand: obj, .. } | ExprKind::PtrDeref { obj, .. }
            | ExprKind::RefArg(obj) => self.inline_call(obj),
            ExprKind::Index { obj, index } => self.inline_call(obj) || self.inline_call(index),
            ExprKind::Binary { left, right, .. } => self.inline_call(left) || self.inline_call(right),
            _ => false,
        }
    }

    fn is_scalar_read(&self, op: &Expr) -> bool {
        let ty = self.infer_expr_c_type(op);
        Self::is_typed_integer(&ty) || matches!(ty.as_str(),
            "nova_int" | "int64_t" | "nova_bool" | "nova_float" | "float" | "double" | "nova_str")
    }

    /// #1627, the door for a call. Operands in evaluation order: the receiver
    /// of a method call, then the arguments. When an operand after the first
    /// may write statements, every hoistable operand up to and including the
    /// last such one is evaluated, in order, into a temporary (the technique
    /// of `emit_expr_with_reconsume_disarm`, which hoists consuming calls'
    /// arguments the same way), and the call is rebuilt over those names.
    /// `None` -- nothing to reorder, the call is emitted as it was.
    pub(super) fn order_operands(&mut self, e: &Expr) -> Result<Option<Expr>, String> {
        if let ExprKind::Index { obj, index } = &e.kind {
            return self.order_index_operands(e, obj, index);
        }
        let ExprKind::Call { func, args, trailing } = &e.kind else { return Ok(None) };
        // D519. Stage the key after mode selection and inside the current
        // short-circuit arm. A mutable argument needs its original address.
        if let Some((key, obj)) = e.membership_operands() {
            if is_literal(key) || is_literal(obj) {
                return Ok(None);
            }
            let by_ref = self.synthesize_method_byref_at_callsite(func, args, e.id)
                .is_some_and(|a| matches!(a[0].expr().kind, ExprKind::RefArg(_)));
            if by_ref || (is_place(key) && (is_place(obj) || !self.is_scalar_read(key))) {
                return Ok(None);
            }
            let staged = self.hoist_operand(key, false)?;
            // Resume ordinary call emission exactly once, with the same
            // resolved callee and the same receiver.
            let mut callee = func.clone();
            callee.span = obj.span;
            return Ok(Some(Expr {
                kind: ExprKind::Call {
                    func: callee, args: vec![CallArg::Item(staged)], trailing: None,
                },
                span: e.span, id: e.id, debug_only: e.debug_only,
            }));
        }
        let recv: Option<&Expr> = match &func.kind {
            ExprKind::Member { obj, .. } if is_hoistable(obj) && !matches!(obj.kind, ExprKind::TurboFish { .. }) => Some(obj),
            _ => None,
        };
        if let Some(obj) = recv {
            if let Some(place) = self.stage_scalar_fluent_receiver(obj)? {
                let mut ordered = e.clone();
                let ExprKind::Call { func, .. } = &mut ordered.kind else { unreachable!() };
                let ExprKind::Member { obj, .. } = &mut func.kind else { unreachable!() };
                **obj = place;
                return Ok(Some(ordered));
            }
        }
        let offset = usize::from(recv.is_some());
        let mut ops: Vec<&Expr> = Vec::with_capacity(args.len() + offset);
        if let Some(r) = recv {
            ops.push(r);
        }
        for a in args {
            ops.push(a.expr());
        }
        // #685 (D484). Even a plain identifier can observe a preceding
        // call's effect (a counter copied by value). Finish such calls
        // before the next observable operand, including another inline call.
        let statement = ops.iter().rposition(|o| may_write_statements(o)).filter(|i| *i != 0);
        // A resolved nullary constructor or a literal has no storage to
        // read. Keep earlier payloads in their contextual type until there
        // is a real ordering boundary (e.g. Some(None) before None).
        let last_read = ops.iter().rposition(|o| match &o.kind {
            ExprKind::Ident(name) => self.var_types.contains_key(name)
                || self.current_fn_param_typerefs.contains_key(name),
            _ => !is_literal(o),
        }).unwrap_or(0);
        let last_call = ops.iter().rposition(|o| self.inline_call(o)).unwrap_or(0);
        if statement.is_none() && last_call == 0 && !(last_read > 0 && self.inline_call(ops[0])) {
            return Ok(None);
        }
        // Read scalar arguments before a later call can change their
        // source. Reuse the normal by-reference lowering: mut parameters
        // need the original place, as do method receivers.
        let refs = if last_call > offset {
            let wrapped = self.synthesize_inout_refargs(func, args, e.id);
            self.synthesize_method_byref_at_callsite(func, wrapped.as_deref().unwrap_or(args), e.id)
                .or(wrapped)
        } else {
            None
        };
        let inout = if last_call > offset || statement.is_some_and(|last| last > offset) {
            self.ordered_call_inout_flags(func, args, e.id)
        } else {
            None
        };
        let mut hoisted: Vec<Option<Expr>> = vec![None; ops.len()];
        for (i, op) in ops.iter().enumerate() {
            let before_read = i < last_read && self.inline_call(op);
            let before_later_operand = i < last_call || statement.is_some_and(|last| i < last);
            if let Some(ai) = i.checked_sub(offset) {
                let by_inout = inout.as_ref().and_then(|flags| flags.get(ai)).copied().unwrap_or(false)
                    && matches!(args[ai], CallArg::Item(_));
                if by_inout {
                    if !matches!(op.kind, ExprKind::RefArg(_)) && (before_later_operand || before_read) {
                        hoisted[i] = Some(self.hoist_inout_operand(op)?);
                    }
                    continue;
                }
            }
            let snapshot = i >= offset && i < last_call
                && op.id.is_set() && is_place(op)
                && !matches!(refs.as_deref().unwrap_or(args)[i - offset].expr().kind, ExprKind::RefArg(_))
                && self.is_scalar_read(op);
            if snapshot || ((before_read || statement.is_some_and(|last| i <= last)) && is_hoistable(op)) {
                if i < offset && self.is_fluent_projection(op)
                    && self.checked_method_signature(e).is_some_and(|sig| {
                        let ty = self.infer_expr_c_type(op);
                        sig.recv_mutable || (Self::is_value_struct_val(&ty)
                            && (self.sig_recv_forced_ptr(sig) || !self.recv_by_copy(&ty, false)))
                    })
                {
                    hoisted[i] = Some(self.hoist_receiver_place(op)?);
                } else {
                    hoisted[i] = Some(self.hoist_operand(op, i < offset)?);
                }
            }
        }
        // Nothing moved: the call is unchanged, and rebuilding it would only
        // bring it back to this door (the `emit_expr` wrapper asks again).
        if hoisted.iter().all(Option::is_none) {
            return Ok(None);
        }
        let new_func = match (&func.kind, hoisted.first().cloned().flatten().filter(|_| recv.is_some())) {
            (ExprKind::Member { name, .. }, Some(obj)) => Box::new(Expr {
                kind: ExprKind::Member { obj: Box::new(obj), name: name.clone() },
                span: func.span,
                id: func.id,
                debug_only: func.debug_only,
            }),
            _ => func.clone(),
        };
        let new_args: Vec<CallArg> = args
            .iter()
            .enumerate()
            .map(|(ai, a)| match hoisted[ai + offset].clone() {
                None => a.clone(),
                Some(t) => match a {
                    CallArg::Item(_) => CallArg::Item(t),
                    CallArg::Spread(_) => CallArg::Spread(t),
                    CallArg::Named { name, .. } => CallArg::Named { name: name.clone(), value: t },
                },
            })
            .collect();
        Ok(Some(Expr {
            kind: ExprKind::Call { func: new_func, args: new_args, trailing: trailing.clone() },
            span: e.span,
            id: e.id,
            debug_only: e.debug_only,
        }))
    }

    fn ordered_call_inout_flags(
        &mut self, func: &Expr, args: &[CallArg], call_id: crate::ast::ExprId,
    ) -> Option<Vec<bool>> {
        if let Some(flags) = self.method_call_inout_flags(func, args, call_id) {
            return Some(flags);
        }
        if let Some((name, type_args)) = self.mono_free_call(func, call_id) {
            if let Some(callee) = self.mono_fn_decl_for_call(func.span.file_id, name, Some(call_id)) {
                if !callee.params.iter().any(|p| p.is_mut && !p.consume) {
                    return None;
                }
                let subst = self.resolve_mono_type_args_ch(&callee, type_args, args, call_id).ok()?;
                return Some(self.mono_inout_flags(&callee, &subst));
            }
            if self.resolved_callees.contains_key(&call_id) {
                return self.callee_inout_flags(name, call_id);
            }
        }
        if let Some(crate::ast::TypeRef::Func { params, .. }) = self.callback_expr_type(func) {
            if params.iter().any(|ty| matches!(ty, crate::ast::TypeRef::Mut(..))) {
                return Some(params.iter().map(|ty| {
                    matches!(ty, crate::ast::TypeRef::Mut(..))
                        && self.type_ref_to_c(ty).is_ok_and(|c| Self::c_type_is_inout_ptr(&c))
                }).collect());
            }
        }
        let ExprKind::Ident(name) = &func.unwrap_turbofish().kind else { return None };
        if self.shadows_free_function(name) {
            return None;
        }
        self.callee_inout_flags(name, call_id)
    }

    /// The signature selected by the checker, independent of homonymous methods.
    pub(super) fn checked_method_signature(&self, call: &Expr) -> Option<&super::MethodSig> {
        let span = self.resolved_callees.get(&call.id)?;
        let ExprKind::Call { func, .. } = &call.kind else { return None };
        let ExprKind::Member { name, .. } = &func.unwrap_turbofish().kind else { return None };
        self.method_overloads.iter()
            .filter(|((_, method), _)| method == name)
            .flat_map(|(_, sigs)| sigs)
            .find(|sig| sig.is_instance && sig.fn_span == Some(*span))
    }

    /// A field or index through a fluent result still denotes storage.
    pub(super) fn is_fluent_projection(&self, e: &Expr) -> bool {
        let mut current = e;
        while let ExprKind::Member { obj, .. } | ExprKind::Index { obj, .. } = &current.kind {
            current = obj;
        }
        !std::ptr::eq(e, current) && self.checked_method_signature(current).is_some_and(|sig| {
            sig.fn_span.is_some_and(|span| self.fluent_recv_fn_spans.contains(&span))
        })
    }

    fn hoist_receiver_place(&mut self, obj: &Expr) -> Result<Expr, String> {
        let borrowed = self.hoist_inout_operand(obj)?;
        let ExprKind::RefArg(place) = borrowed.kind else { unreachable!() };
        if let ExprKind::PtrDeref { obj, .. } = &place.kind {
            if let ExprKind::Ident(name) = &obj.kind {
                self.var_mutable.insert(name.clone());
            }
        }
        Ok(*place)
    }

    /// Scalar fluent methods keep their value-return ABI. In receiver position
    /// execute the inner call once and use its original mutable place again.
    fn stage_scalar_fluent_receiver(&mut self, call: &Expr) -> Result<Option<Expr>, String> {
        let ExprKind::Call { func, .. } = &call.kind else { return Ok(None) };
        let ExprKind::Member { obj, .. } = &func.kind else { return Ok(None) };
        let Some(sig) = self.checked_method_signature(call) else { return Ok(None) };
        if !sig.recv_mutable || !sig.fn_span.is_some_and(|sp| self.fluent_recv_fn_spans.contains(&sp)) {
            return Ok(None);
        }
        let ty = self.infer_expr_c_type(obj);
        if !Self::is_primitive_mut_recv_base(&ty) {
            return Ok(None);
        }
        let place = if let Some(place) = self.stage_scalar_fluent_receiver(obj)? {
            place
        } else if Self::is_lvalue_receiver(obj) || self.is_fluent_projection(obj) {
            self.hoist_receiver_place(obj)?
        } else {
            let code = self.emit_expr(obj)?;
            let tmp = self.fresh_tmp();
            self.line(&format!("{ty} {tmp} = {code};"));
            self.var_types.insert(tmp.clone(), ty);
            self.var_mutable.insert(tmp.clone());
            Expr::new(ExprKind::Ident(tmp), obj.span)
        };
        let mut inner_call = call.clone();
        let ExprKind::Call { func, .. } = &mut inner_call.kind else { unreachable!() };
        let ExprKind::Member { obj, .. } = &mut func.kind else { unreachable!() };
        **obj = place.clone();
        let code = self.emit_expr(&inner_call)?;
        self.line(&format!("(void)({code});"));
        Ok(Some(place))
    }

    /// Save the address at this operand's position. Inference still sees
    /// the pointee, and call lowering consumes the existing ABI wrapper.
    fn hoist_inout_operand(&mut self, op: &Expr) -> Result<Expr, String> {
        let ty = self.infer_expr_c_type(op);
        let value_ty = if self.starred_value_is_place(op, &ty) {
            ty.strip_suffix('*').unwrap_or(&ty)
        } else {
            &ty
        };
        let borrowed = Expr::new(ExprKind::RefArg(Box::new(op.clone())), op.span);
        let address = self.emit_expr(&borrowed)?;
        let tmp = self.fresh_tmp();
        let pointer_ty = format!("{value_ty}*");
        self.line(&format!("{pointer_ty} {tmp} = {address};"));
        self.var_types.insert(tmp.clone(), pointer_ty);
        let pointee = Expr {
            kind: ExprKind::PtrDeref {
                obj: Box::new(Expr::new(ExprKind::Ident(tmp), op.span)),
                stars: 1,
            },
            id: op.id,
            span: op.span,
            debug_only: op.debug_only,
        };
        Ok(Expr::new(ExprKind::RefArg(Box::new(pointee)), op.span))
    }

    /// Evaluate `op` now into a temporary and return the name as an expression.
    fn hoist_operand(&mut self, op: &Expr, receiver: bool) -> Result<Expr, String> {
        let c = self.emit_expr(op)?;
        // A nominal callback is a closure pointer with a distinct method
        // set. Its checked identity survives staging even when several
        // imports declare a factory with the same spelling (D484, #90).
        let mut checked = self.channel_arg_rt(op);
        while let Some(crate::types::ResolvedType::Readonly(inner)) = checked {
            checked = Some(*inner);
        }
        let nominal = match &checked {
            Some(crate::types::ResolvedType::Named { name, .. }) => {
                // A factory need not export the name of the type it returns.
                // Resolve the name in the chosen declaration's file (P27/P35).
                let fid = self.resolved_callees.get(&op.id)
                    .map(|decl| decl.file_id).or_else(|| self.ref_file());
                self.fn_newtype_sigs.get(&self.type_key_in(fid, name)).cloned()
            }
            _ => None,
        };
        let ty = if nominal.is_some() {
            "void*".to_string()
        } else if let ExprKind::Call { func, args, trailing } = &op.kind {
            if let Some(constructor) = self.qualified_variant_ctor_as_bare(func) {
                // Use the same constructor spelling as emit_call (#716).
                let mut bare = op.clone();
                bare.kind = ExprKind::Call { func: Box::new(constructor),
                    args: args.clone(), trailing: trailing.clone() };
                self.infer_expr_c_type(&bare)
            } else {
                self.infer_expr_c_type(op)
            }
        } else {
            self.infer_expr_c_type(op)
        };
        if ty.trim().is_empty() || ty.trim() == "void" {
            return Err(format!(
                "internal: #1627 evaluation order -- an operand precedes a form that \
                 writes statements, and its C type is unknown (`{}`)",
                ty
            ));
        }
        // A fluent value call returns the receiver's address even when
        // its inferred type is the record. Keep the address for another
        // method. A by-value argument reads the record at this point.
        let value_ty = if self.starred_value_is_place(op, &ty) {
            ty.strip_suffix('*').unwrap_or(&ty)
        } else {
            &ty
        };
        let (ty, c) = if self.is_fluent_value_ptr_for_target(op, value_ty) {
            if receiver {
                (format!("{value_ty}*"), c)
            } else {
                (value_ty.to_owned(), format!("(*({c}))"))
            }
        } else {
            (ty, c)
        };
        let tmp = self.fresh_tmp();
        self.line(&format!("{} {} = {};", ty, tmp, c));
        // A temporary has no source ExprId. Keep a returned callback's
        // declared signature: its C closure alone erases protocol adapters.
        let nominal_callback = nominal.is_some();
        if let Some(signature) = nominal.or_else(|| self.callback_expr_type(op)) {
            self.current_fn_param_typerefs.insert(tmp.clone(), signature);
        }
        // A fluent value call can be staged before a later read (#685).
        // Keep its checked place distinct from a raw pointer with the
        // same C spelling. Later calls may still mutate that place.
        let value_place = self.starred_value_is_place(op, &ty);
        self.var_types.insert(tmp.clone(), ty);
        let mut value = Expr::new(ExprKind::Ident(tmp), op.span);
        if nominal_callback || value_place {
            value.id = op.id;
        }
        Ok(value)
    }

    /// #1627, the door for `obj[index]`: the index arm emits the index BEFORE
    /// the base, so statements the index writes ran before a base with an
    /// effect. Such a base is evaluated first, into a temporary.
    fn order_index_operands(&mut self, e: &Expr, obj: &Expr, index: &Expr) -> Result<Option<Expr>, String> {
        if !(may_write_statements(index) || self.inline_call(obj) && !is_literal(index)) || !is_hoistable(obj) {
            return Ok(None);
        }
        let base = self.hoist_operand(obj, false)?;
        Ok(Some(Expr {
            kind: ExprKind::Index { obj: Box::new(base), index: Box::new(index.clone()) },
            span: e.span,
            id: e.id,
            debug_only: e.debug_only,
        }))
    }

    /// True when `c` is a C constant: evaluating it later changes nothing.
    fn c_is_constant(c: &str) -> bool {
        let t = c.trim().trim_start_matches('(').trim_end_matches(')').trim();
        if t == "NULL" || t.starts_with("_nova_strlit_") {
            return true;
        }
        let digits = t.strip_prefix('-').unwrap_or(t);
        digits.chars().next().map_or(false, |ch| ch.is_ascii_digit())
            && digits.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '_')
    }

    /// #1627: `c` was emitted before `at`, and statements were written to `out`
    /// after `at`. Declare a temporary holding `c` at `at` and return its name.
    pub(super) fn spill_before(&mut self, at: usize, c: &str, c_ty: &str) -> Result<String, String> {
        if Self::c_is_constant(c) {
            return Ok(c.to_string());
        }
        let ty = c_ty.trim();
        if ty.is_empty() || ty == "void" {
            // Fail loud: without a type the operand cannot be evaluated early,
            // and leaving it would silently reorder the program again.
            return Err(format!(
                "internal: #1627 evaluation order -- the operand `{}` precedes a form \
                 that writes statements, and its C type is unknown (`{}`)",
                c, c_ty
            ));
        }
        let tmp = self.fresh_tmp();
        let indent = "    ".repeat(self.indent);
        self.out.insert_str(at, &format!("{}{} {} = {};\n", indent, ty, tmp, c));
        Ok(tmp)
    }

    /// #1627: the statements written to `out` after `at` were built by the
    /// right operand `r` of `&&`, `||` or `implies`; `l` is the left operand.
    /// They are moved into the branch that evaluates the right side, and the
    /// result is a `nova_bool` temporary.
    pub(super) fn lazy_right(&mut self, at: usize, op: &BinOp, l: &str, r: &str) -> String {
        let tail = self.out.split_off(at);
        let tmp = self.fresh_tmp();
        let (init, cond) = match op {
            BinOp::And => (format!("({})", l), tmp.clone()),
            BinOp::Or => (format!("({})", l), format!("!{}", tmp)),
            // `a implies b` == `!a || b`.
            _ => (format!("(!({}))", l), format!("!{}", tmp)),
        };
        self.line(&format!("nova_bool {} = {};", tmp, init));
        self.line(&format!("if ({}) {{", cond));
        for line in tail.lines() {
            if line.is_empty() {
                self.out.push('\n');
            } else {
                self.out.push_str("    ");
                self.out.push_str(line);
                self.out.push('\n');
            }
        }
        self.indent += 1;
        self.line(&format!("{} = ({});", tmp, r));
        self.indent -= 1;
        self.line("}");
        tmp
    }
}

#[cfg(test)]
mod tests {
    use super::{is_hoistable, may_write_statements};
    use crate::ast::{CallArg, Expr, ExprKind};
    use crate::diag::Span;

    fn e(kind: ExprKind) -> Expr {
        Expr::new(kind, Span::default())
    }
    fn id(n: &str) -> Expr {
        e(ExprKind::Ident(n.to_string()))
    }
    fn call(f: &str, args: Vec<Expr>) -> Expr {
        e(ExprKind::Call {
            func: Box::new(id(f)),
            args: args.into_iter().map(CallArg::Item).collect(),
            trailing: None,
        })
    }

    #[test]
    fn constants_are_not_spilled_and_effects_are() {
        let c = |s: &str| super::super::CEmitter::c_is_constant(s);
        for k in ["5", "(5)", "-3", "1.5", "0x1FULL", "_nova_strlit_3", "NULL"] {
            assert!(c(k), "{} is a constant", k);
        }
        for k in ["mark(x)", "a", "a.b", "(*p)", "x[i]"] {
            assert!(!c(k), "{} is not a constant", k);
        }
    }

    #[test]
    fn statement_forms_are_seen_through_calls_but_not_into_closures() {
        let coalesce = e(ExprKind::Coalesce(Box::new(call("maybe", vec![])), Box::new(e(ExprKind::IntLit(0)))));
        assert!(may_write_statements(&coalesce));
        assert!(may_write_statements(&call("f", vec![coalesce.clone()])), "nested in an argument");
        assert!(!may_write_statements(&call("f", vec![id("x"), e(ExprKind::IntLit(1))])));
        assert!(!may_write_statements(&id("x")));
        // A kind the predicate does not name answers "yes" (over-approximation).
        assert!(may_write_statements(&e(ExprKind::Block(crate::ast::Block { stmts: vec![], trailing: None, span: Span::default(), placement: None, is_unsafe: false }))));
    }

    #[test]
    fn places_and_literals_stay_in_place() {
        assert!(!is_hoistable(&id("x")), "a place keeps its address for `mut`");
        assert!(!is_hoistable(&e(ExprKind::IntLit(1))));
        assert!(is_hoistable(&call("f", vec![])));
    }
}
