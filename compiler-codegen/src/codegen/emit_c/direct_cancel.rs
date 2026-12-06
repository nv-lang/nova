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

/// D488: the named-argument lowering as it was written for the binding
/// `bind`: the statement `<T> <src> = <call>;` whose `src` the one statement
/// `<T> <bind> = <src>;` reads. `None` unless both statements have exactly
/// that shape, `src` is read nowhere else after its declaration, and `bind`
/// nowhere after its own (the call over it is not written yet).
struct NamedArgumentShape {
    src_start: usize,
    src_end: usize,
    src_name: String,
    src_type: String,
    indent: String,
    arg_callee: String,
    arg_text: String,
}

/// The last statement that declares or assigns `name`: its range in `out`
/// with its type, indentation and right-hand side.
fn last_statement(out: &str, name: &str) -> Option<(usize, usize, String, String, String)> {
    let target = format!(" {} = ", name);
    for (at, _) in out.rmatch_indices(&target) {
        let start = out[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = out[start..].find('\n').map_or(out.len(), |i| start + i);
        let line = out[start..end].trim_end_matches('\r');
        let indent_len = line.len() - line.trim_start().len();
        let rest = &line[indent_len..];
        let Some(sp) = rest.find(' ') else { continue };
        if !rest[sp + 1..].starts_with(&target[1..]) {
            continue;
        }
        let ty = rest[..sp].to_string();
        let rhs_start = start + indent_len + sp + 1 + target.len() - 1;
        let rhs = out[rhs_start..end].trim_end_matches(';').to_string();
        if ty.is_empty() || rhs.is_empty() {
            continue;
        }
        return Some((start, end, ty, line[..indent_len].to_string(), rhs));
    }
    None
}

/// How many times `name` occurs as a whole word in `text`.
fn word_count(text: &str, name: &str) -> usize {
    text.match_indices(name)
        .filter(|(at, _)| {
            let before = at.checked_sub(1).and_then(|i| text[i..].chars().next());
            let after = text[at + name.len()..].chars().next();
            !before.map_or(false, |c| c.is_ascii_alphanumeric() || c == '_')
                && !after.map_or(false, |c| c.is_ascii_alphanumeric() || c == '_')
        })
        .count()
}

fn named_argument_shape(out: &str, bind: &str) -> Option<NamedArgumentShape> {
    let (b_start, b_end, b_type, _, b_rhs) = last_statement(out, bind)?;
    if !b_rhs.starts_with("__nova_arg_src") || word_count(&out[b_end..], bind) != 0 {
        return None;
    }
    let (src_start, src_end, src_type, indent, arg_text) = last_statement(&out[..b_start], &b_rhs)?;
    if src_type != b_type || word_count(&out[src_end..], &b_rhs) != 1 {
        return None;
    }
    let paren = arg_text.find('(')?;
    let (arg_callee, inner) = (&arg_text[..paren], &arg_text[paren + 1..]);
    if arg_callee.is_empty()
        || !arg_callee.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || !inner.ends_with(')')
    {
        return None;
    }
    Some(NamedArgumentShape {
        src_start, src_end, src_name: b_rhs, src_type, indent,
        arg_callee: arg_callee.to_string(), arg_text: arg_text.to_string(),
    })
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
        if marks.is_empty() && !call.contains("__nova_bind_") {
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
        // The same callee, an argument that arrived by name.
        self.lend_named_argument_slots(&call, &callee);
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
            let rewritten = Self::sret_call_text(
                arg_callee.as_str(),
                &text[paren + 1..text.len() - 1],
                &format!("(&{})", slot),
            );
            call = call.replacen(text.as_str(), &rewritten, 1);
        }
        call
    }

    /// D488: the slot under an argument that arrived BY NAME. The named-
    /// argument lowering evaluates every argument into a temporary, binds
    /// each parameter to it, and calls over the bindings:
    ///
    ///     T __nova_arg_src1 = <the argument>;
    ///     T __nova_bind_view = __nova_arg_src1;
    ///     f(__nova_bind_first, __nova_bind_view)
    ///
    /// so at the call nothing of the argument is left to see. The lowering's
    /// shape is recognised in what was just written, and only that shape:
    /// the argument is one call with an `__sret` variant whose result type is
    /// the temporary's; the temporary is read exactly once (by its binding),
    /// the binding exactly once (by this call); the callee is the one this
    /// call provably goes to and keeps no such parameter. Then the one
    /// evaluation of the argument writes into a slot of this frame, declared
    /// with it in the lowering's own block: order and count of evaluations
    /// are the lowering's, untouched.
    fn lend_named_argument_slots(
        &mut self,
        call: &str,
        callee: &crate::diag::Span,
    ) {
        let Some(open) = call.rfind('(') else { return };
        if !call.ends_with(')') || open + 1 >= call.len() {
            return;
        }
        let names: Vec<&str> = call[open + 1..call.len() - 1].split(", ").collect();
        // What to lend, decided -- and the summary read -- before anything
        // is written.
        let lends: Vec<NamedArgumentShape> = {
            let Some(sm) = self.escape_result.as_ref().and_then(|esc| esc.retention()) else { return };
            let mut lends = Vec::new();
            for (pos, name) in names.iter().enumerate() {
            let Some(param) = name.strip_prefix("__nova_bind_") else { continue };
            if sm.keeps_arg(callee, Some(param), pos) || call.matches(name).count() != 1 {
                continue;
            }
            let Some(shape) = named_argument_shape(&self.out, name) else { continue };
            let struct_of = shape.src_type.strip_suffix('*').unwrap_or(&shape.src_type);
            if self.sret_fns.get(&shape.arg_callee).map(String::as_str) != Some(struct_of) {
                continue;
            }
                lends.push(shape);
            }
            lends
        };
        let mut out = std::mem::take(&mut self.out);
        // Later statements first, so that an edit keeps the ranges before it.
        for shape in lends.into_iter().rev() {
            let slot = self.fresh_tmp();
            let paren = shape.arg_text.find('(').expect("a call");
            let inner = &shape.arg_text[paren + 1..shape.arg_text.len() - 1];
            let callee_struct = shape.src_type.strip_suffix('*').unwrap_or(&shape.src_type);
            let new_line = format!(
                "{}{} {} = {{0}};\n{}{} {} = {};",
                shape.indent, callee_struct, slot,
                shape.indent, shape.src_type, shape.src_name,
                Self::sret_call_text(shape.arg_callee.as_str(), inner, &format!("(&{})", slot))
            );
            out.replace_range(shape.src_start..shape.src_end, &new_line);
        }
        self.out = out;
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
