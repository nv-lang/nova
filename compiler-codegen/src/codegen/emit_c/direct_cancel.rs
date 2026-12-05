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
        self.note_direct_argument(expr, &call);
        let call = self.lend_direct_argument_slots(call, expr);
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

    /// D488: a call that IS a direct argument of the call whose arguments
    /// are being emitted, and can write its result into a caller's buffer
    /// (it has an `__sret` variant, the result is a slice descriptor). Noted
    /// with its emitted C; `lend_direct_argument_slots` decides at the
    /// enclosing call's exit, when the callee is known for what it is.
    fn note_direct_argument(&mut self, expr: &Expr, call: &str) {
        // The frames of the calls whose arguments are being emitted, outermost
        // first; this call's own frame is the last. The nearest frame that
        // holds this call as an argument is the call it is a direct argument of.
        let here = expr.span;
        // The call's own frame is skipped: a call is never its own argument,
        // and a synthesised node can carry the span of its own argument.
        let Some(outer) = self.call_args_ctx
            .iter()
            .rev()
            .filter(|(at, _)| *at != here)
            .find_map(|(at, args)| args.iter().any(|(a, _)| *a == here).then_some(*at))
        else { return };
        let Some(paren) = call.find('(') else { return };
        if !call.ends_with(')') || !self.sret_fns.contains_key(&call[..paren]) {
            return;
        }
        let ty_c = self.infer_expr_c_type(expr);
        let ty_c = ty_c.trim();
        if !(ty_c.starts_with("Nova_Vec____") && ty_c.ends_with('*') && !ty_c.ends_with("**")) {
            return;
        }
        self.direct_args_pending.push((outer, here, call.to_string()));
    }

    /// D488 (plan 172.14 §3): the temporary stack slots under DIRECT
    /// arguments that are themselves calls able to write their result into a
    /// caller's buffer (`buf.append(s.bytes())`). Runs when the ENCLOSING call
    /// is complete, so the callee is known as what it IS in the C: the name
    /// the call goes to. A slot of the frame is lent to an argument only when
    /// that name is the name of a declaration with a readable Nova body which
    /// keeps no such parameter. A callable VALUE (a closure, a function
    /// parameter, a local shadowing a function by name -- its call is a cast
    /// and a dereference, not a name), an external body or a name nothing
    /// declares keeps everything: no slot is lent there. The descriptor never
    /// outlives the frame it was lent from, and the bytes stay in the source
    /// string.
    pub(super) fn lend_direct_argument_slots(&mut self, call: String, expr: &Expr) -> String {
        let marks: Vec<usize> = self
            .direct_args_pending
            .iter()
            .enumerate()
            .filter(|(_, (outer, _, _))| *outer == expr.span)
            .map(|(i, _)| i)
            .collect();
        if marks.is_empty() {
            return call;
        }
        let notes: Vec<(crate::diag::Span, String)> = marks
            .iter()
            .map(|&i| (self.direct_args_pending[i].1, std::mem::take(&mut self.direct_args_pending[i].2)))
            .collect();
        for &i in marks.iter().rev() {
            self.direct_args_pending.remove(i);
        }
        let callee = self.direct_argument_callee_span(&call, expr.id);
        let args = self.call_args_ctx.iter().rev().find(|(at, _)| *at == expr.span).map(|(_, a)| a.clone());
        let Some(callee) = callee else { return call };
        let Some(args) = args else { return call };
        let Some(sm) = self.escape_result.as_ref().and_then(|esc| esc.retention()) else { return call };
        // What to lend, decided before anything is written.
        let mut lends: Vec<(String, String, String)> = Vec::new();
        for (arg_at, text) in &notes {
            let Some(pos) = args.iter().position(|(at, _)| at == arg_at) else { continue };
            let Some(paren) = text.find('(') else { continue };
            let arg_callee = &text[..paren];
            let Some(callee_struct) = self.sret_fns.get(arg_callee) else { continue };
            if sm.keeps_arg(&callee, args[pos].1.as_deref(), pos)
                || call.matches(text.as_str()).count() != 1
            {
                continue;
            }
            lends.push((callee_struct.clone(), text.clone(), arg_callee.to_string()));
        }
        if lends.is_empty() {
            return call;
        }
        let mut call = call;
        for (callee_struct, text, arg_callee) in lends {
            let paren = text.find('(').expect("checked above");
            let slot = self.fresh_tmp();
            self.line(&format!("{} {} = {{0}};", callee_struct, slot));
            // The slot is declared before the call; the argument was
            // evaluated into it already, exactly once.
            let rewritten = format!(
                "{}__sret({}, (&{}))",
                arg_callee,
                &text[paren + 1..text.len() - 1],
                slot
            );
            call = call.replacen(text.as_str(), &rewritten, 1);
        }
        call
    }

    /// D488: the declaration the call `call` goes to, by its C name: a plain
    /// identifier that names a declaration -- a monomorphised method by its
    /// registration, a method by its overload signature, a free function by
    /// the checker's record for this very call site (the name of a free
    /// function is derived from that record). A cast, a dereference, a shim
    /// or an undeclared name is not a declaration.
    fn direct_argument_callee_span(
        &mut self,
        call: &str,
        call_id: crate::ast::ExprId,
    ) -> Option<crate::diag::Span> {
        let paren = call.find('(')?;
        let cname = &call[..paren];
        if cname.is_empty() || !cname.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        if let Some(fd) = self.mono_method_fndecl_for_name.get(cname) {
            return Some(fd.span);
        }
        if self.callee_span_by_c_name.is_none() {
            // A name two declarations share names neither.
            let mut names: std::collections::HashMap<String, Option<crate::diag::Span>> =
                std::collections::HashMap::new();
            for sigs in self.method_overloads.values() {
                for sig in sigs {
                    if let Some(span) = sig.fn_span {
                        names.entry(sig.c_name.clone()).and_modify(|e| {
                            if *e != Some(span) {
                                *e = None;
                            }
                        }).or_insert(Some(span));
                    }
                }
            }
            self.callee_span_by_c_name =
                Some(names.into_iter().filter_map(|(n, s)| s.map(|s| (n, s))).collect());
        }
        self.callee_span_by_c_name.as_ref()?.get(cname).copied().or_else(|| {
            self.resolved_callees.get(&call_id).copied().filter(|_| cname.starts_with("nova_fn_"))
        })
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
