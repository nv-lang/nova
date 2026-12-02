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
        let call = self.sret_maybe_rewrite_call(call, expr.id);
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

    /// A statement of a block: a delivery point after it when the block is
    /// written inside the owning body.
    pub(super) fn emit_stmt_direct(&mut self, stmt: &crate::ast::Stmt) -> Result<(), String> {
        self.emit_stmt(stmt)?;
        self.line("NOVA_DIRECT_AFTER();");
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
