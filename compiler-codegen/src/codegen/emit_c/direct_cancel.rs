//! Registry 221.1 No.2146: the CANCEL of an interrupted wait is delivered
//! by the frame that owns the interrupted block, right after the call that
//! went into the wait -- never from inside the layer the call went through.
//!
//! A wait op that was interrupted leaves a note (`nova_sched_wait_interrupt_note`)
//! and returns by its own contract. In an owning frame -- the body of a
//! `supervised` block, the body of a spawned child -- the generator wraps
//! every call expression as `(NOVA_DIRECT_AFTER(), (call))`: the CANCEL is
//! thrown as soon as the call is over, before any code of the statement (a
//! `match` arm, the next operand) runs. A nested frame -- a closure, a
//! handler, a library function -- emits no check: its calls return to it,
//! its code runs to the end, and the owning frame's check fires when the
//! statement that called it is over.
//!
//! WHO OWNS A CALL. By position, not by an emission flag: a call is the
//! body's own when the callee expression is written inside the span of the
//! owning body and the call is not emitted from inside a closure. The
//! emitter drains function bodies on demand from the middle of a statement
//! (a method, a monomorphized function); their text lies outside the body's
//! span, so they never pass the test however deep the drain goes. A flag
//! flipped around the statement leaked into exactly those bodies.
//!
//! The state lives here and not in `CEmitter`: emit_c.rs is under a line
//! ratchet, and its few lines that take part name the methods of this module
//! on the lines they already had.

use super::CEmitter;
use crate::ast::{Block, Expr, LambdaParam, TypeRef};
use crate::diag::{FileId, Span};
use std::cell::Cell;

thread_local! {
    static OWNER: Cell<Option<(usize, usize, FileId)>> = const { Cell::new(None) };
    static NESTED: Cell<usize> = const { Cell::new(0) };
}

struct Owner(Option<(usize, usize, FileId)>);
impl Owner {
    fn enter(span: Span) -> Owner {
        Owner(OWNER.with(|o| o.replace(Some((span.start, span.end, span.file_id)))))
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        OWNER.with(|o| o.set(self.0));
    }
}

struct Nested(usize);
impl Nested {
    fn enter() -> Nested {
        Nested(NESTED.with(|n| n.replace(n.get() + 1)))
    }
}
impl Drop for Nested {
    fn drop(&mut self) {
        NESTED.with(|n| n.set(self.0));
    }
}

/// Is the code being emitted the owning body's own -- not a closure's?
fn in_owner() -> bool {
    OWNER.with(|o| o.get().is_some()) && NESTED.with(|n| n.get()) == 0
}

/// Is a call whose callee expression is written at `at` the owning body's own?
fn owns(at: &Span) -> bool {
    if !in_owner() {
        return false;
    }
    OWNER.with(|o| {
        match o.get() {
            Some((start, end, file)) => at.file_id == file && at.start >= start && at.end <= end,
            None => false,
        }
    })
}

impl CEmitter {
    /// The Call expression of an owning frame, once the emitter is through
    /// with it. When the emitter knows the C type of the result beyond
    /// doubt -- the checker's resolved type and the emitter's own inference
    /// agree -- the call is written into a temporary of that type and the
    /// delivery point follows it as a statement: no code of the statement
    /// (a `match` arm, the next operand) runs past an interrupted wait. A
    /// comma expression cannot do that: it evaluates its left operand
    /// first, so the check would run BEFORE the call. When the two sources
    /// disagree (the inference is context-driven: it answers `nova_unit`
    /// for a call that returns an int, a value where the call returns a
    /// pointer) the call is left as it was, with the check BEFORE it -- that
    /// one needs no type -- and by the checks around the statement.
    pub(super) fn emit_call_checked(&mut self, call: String, expr: &Expr) -> Result<String, String> {
        let prev_armed = self.arm_direct_argument_slot(expr, &call);
        let call = self.sret_maybe_rewrite_call(call, expr.id);
        if let Some(prev) = prev_armed {
            // The slot is for this argument alone: whatever the enclosing
            // `ro` binding or `__sret` body had armed is still pending.
            self.sret_out_dest = prev.0;
            self.sret_out_dest_struct = prev.1;
        }
        let crate::ast::ExprKind::Call { func, .. } = &expr.kind else {
            return Ok(call);
        };
        if !owns(&func.span) || call.contains("__sret(") {
            return Ok(call);
        }
        let resolved = self
            .resolved_types
            .get(&expr.id)
            .and_then(|ty| self.resolved_type_to_c(ty).ok());
        let inferred = self.infer_expr_c_type(expr);
        // A value struct is returned through a pointer and dereferenced where
        // it is used; a temporary of the struct type would copy from that
        // pointer. Waits return scalars and pointers: those are the calls
        // the temporary is for.
        if let Some(c_ty) = resolved.filter(|c_ty| *c_ty == inferred) {
            if !c_ty.is_empty() && c_ty != "void" && !c_ty.starts_with("NovaValue_") {
                let tmp = self.fresh_tmp();
                self.line(&format!("{} {} = {};", c_ty, tmp, call));
                self.line("NOVA_DIRECT_AFTER();");
                return Ok(tmp);
            }
        }
        Ok(format!("(NOVA_DIRECT_AFTER(), ({call}))"))
    }

    /// D488 (plan 172.14 §3): the temporary stack slot under a DIRECT argument
    /// that is itself a call able to write its result into a caller's buffer
    /// (`buf.append(s.bytes())`). Lends a slot of the call's own frame when
    /// the callee of the ENCLOSING call does not keep that parameter -- the
    /// descriptor never outlives the frame it was lent from, and the bytes
    /// stay in the source string. Returns the armed signal to restore, or
    /// `None` when nothing was lent: not a direct argument, the call has no
    /// `__sret` variant, a type other than a slice descriptor, or the callee
    /// retains the parameter (unknown and external callees always do).
    pub(super) fn arm_direct_argument_slot(
        &mut self,
        expr: &Expr,
        call: &str,
    ) -> Option<(Option<(String, crate::ast::ExprId)>, Option<String>)> {
        let (func, arg_ids) = self.call_args_ctx.as_ref()?;
        let pos = arg_ids.iter().position(|(id, _)| *id == expr.id)?;
        let paren = call.find('(')?;
        let callee_struct = self.sret_fns.get(&call[..paren])?.clone();
        let ty_c = self.infer_expr_c_type(expr);
        let ty_c = ty_c.trim();
        if !(ty_c.starts_with("Nova_Vec____") && ty_c.ends_with('*') && !ty_c.ends_with("**")) {
            return None;
        }
        let retained = self.escape_result.as_ref().and_then(|esc| {
            let sm = esc.retention()?;
            let named = arg_ids[pos].1.clone();
            let arg = match named {
                Some(name) => crate::ast::CallArg::Named { name, value: expr.clone() },
                None => crate::ast::CallArg::Item(expr.clone()),
            };
            let names = esc.type_names(self.current_fn_id.as_deref(), &self.resolved_types);
            // The lent descriptor is a `Vec[T]` view: only the overloads
            // that take one can be the callee.
            let receiver = self.direct_arg_receiver(func);
            Some(sm.arg_retained_for(func, &arg, pos, Some("Vec"), receiver, &names))
        })?;
        if retained {
            return None;
        }
        let slot = self.fresh_tmp();
        self.line(&format!("{} {} = {{0}};", callee_struct, slot));
        let prev = (self.sret_out_dest.take(), self.sret_out_dest_struct.take());
        self.sret_out_dest_struct = Some(callee_struct);
        self.sret_out_dest = Some((format!("(&{})", slot), expr.id));
        Some(prev)
    }

    /// D488: the receiver of a call as the EMITTER knows it at this point --
    /// a local's C type (`Nova_X*`). It is the truth inside a closure too,
    /// where the name-keyed map of the enclosing function may name another
    /// local. `Unknown` asks for every method of the name; `None` leaves the
    /// key to the spelling and the map.
    fn direct_arg_receiver(&self, func: &Expr) -> Option<crate::escape_analyze::Receiver> {
        use crate::escape_analyze::Receiver;
        let crate::ast::ExprKind::Member { obj, .. } = &func.kind else { return None };
        if !matches!(obj.kind, crate::ast::ExprKind::Ident(_) | crate::ast::ExprKind::SelfAccess) {
            return None;
        }
        // A monomorphised name (`Vec____nova_byte`) is no type name here.
        match Self::heap_record_struct_of_c(self.infer_expr_c_type(obj).trim()) {
            Some(s) if !s.contains("____") => Some(Receiver::Of(s.to_string())),
            _ => Some(Receiver::Unknown),
        }
    }

    /// The statements of a block whose frame owns an interrupted scope: the
    /// body of a `supervised` block.
    pub(super) fn emit_stmts_direct(&mut self, body: &Block) -> Result<(), String> {
        let _o = Owner::enter(body.span);
        for stmt in &body.stmts {
            self.emit_stmt(stmt)?;
            self.line("NOVA_DIRECT_AFTER();");
        }
        Ok(())
    }

    /// A statement of a block: a delivery point after it when the block
    /// belongs to an owning frame.
    pub(super) fn emit_stmt_in_frame(&mut self, stmt: &crate::ast::Stmt) -> Result<(), String> {
        self.emit_stmt(stmt)?;
        if in_owner() {
            self.line("NOVA_DIRECT_AFTER();");
        }
        Ok(())
    }

    /// The statements of a spawned child given as a block: its own frame
    /// owns its scope.
    pub(super) fn emit_block_direct(&mut self, body: &Block) -> Result<(), String> {
        let _o = Owner::enter(body.span);
        for stmt in &body.stmts {
            self.emit_stmt(stmt)?;
            self.line("NOVA_DIRECT_AFTER();");
        }
        Ok(())
    }

    /// The body of a spawned child: its own frame owns its scope.
    pub(super) fn emit_expr_direct(&mut self, body: &Expr) -> Result<String, String> {
        let _o = Owner::enter(body.span);
        self.emit_expr(body)
    }

    /// The body of a handler operation: a nested frame, whatever frame
    /// emits it (its text is written inside the owning body's span).
    pub(super) fn emit_expr_nested(&mut self, body: &Expr) -> Result<String, String> {
        let _n = Nested::enter();
        self.emit_expr(body)
    }

    /// The statements of a handler operation given as a block: a nested
    /// frame, whatever frame emits it.
    pub(super) fn emit_stmts_nested(&mut self, body: &Block) -> Result<(), String> {
        let _n = Nested::enter();
        for stmt in &body.stmts {
            self.emit_stmt(stmt)?;
        }
        Ok(())
    }

    /// The body of a closure: a nested frame, whatever frame emits it.
    pub(super) fn emit_lambda_nested(
        &mut self,
        params: &[LambdaParam],
        body: &Expr,
        context_param_tys: Option<&[(String, String)]>,
        return_type_ann: Option<&TypeRef>,
        closure_id: crate::ast::ExprId,
    ) -> Result<String, String> {
        let _n = Nested::enter();
        self.emit_lambda_inner(params, body, context_param_tys, return_type_ann, closure_id)
    }
}
