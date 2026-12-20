//! A deferred call can suspend while a cancellation is already unwinding.
//! Protect the cleanup itself, including calls through other functions. In
//! particular, select must reacquire each endpoint lock to unlink its arms.
//! The body that registered the defer stays cancellable (D159, D314, #2607).

use super::*;

// Calls through a value, overloaded operations and loop safepoints can all
// suspend. Elide the mask only where the body is provably synchronous.
fn synchronous(body: &Expr) -> bool {
    use crate::ast::{AssignOp, ExprKind as E, Stmt};
    match &body.kind {
        E::IntLit(_) | E::FloatLit(_) | E::BoolLit(_) | E::CharLit(_) | E::StrLit(_)
        | E::NullPtrLit | E::UnitLit | E::Ident(_) => true,
        E::Block(block) => block.stmts.iter().all(|stmt| match stmt {
            Stmt::Expr(expr) => synchronous(expr),
            Stmt::Assign { target, op: AssignOp::Assign, value, .. } =>
                matches!(target.kind, E::Ident(_)) && synchronous(value),
            _ => false,
        }) && block.trailing.as_deref().is_none_or(synchronous),
        _ => false,
    }
}

impl CEmitter {
    /// Emit a single attempt, leaving the failure arm open for the caller's
    /// outcome-specific composition. No suspension is allowed between popping
    /// the guard and restoring the previous shield.
    pub(super) fn emit_defer_attempt(
        &mut self,
        df: &str,
        outer: &[DeferScope],
        entries: &[DeferEntry],
        i: usize,
        outcome: DeferOutcome<'_>,
        saved_chain: Option<&str>,
    ) {
        let shielded = !synchronous(&entries[i].body);
        let irq = format!("{df}_interrupt");
        let previous = format!("{df}_previous");
        let leave = format!("nova_interrupt_leave(&{irq}); nv_consume_leave_shield({previous});");
        self.line(&format!("NovaFailFrame {df};"));
        self.line(&format!("nova_fail_push(&{df});"));
        if !matches!(outcome, DeferOutcome::Success) {
            // A second failure during unwind belongs to this frame (D158).
            self.line(&format!("{df}.is_cleanup = 1;"));
        }
        if shielded {
            self.line(&format!("int64_t {previous} = nv_consume_enter_shield(0);"));
            // An effect handler can leave the body through the separate
            // interrupt stack. Restore both stacks and the mask before
            // forwarding the payload to the surrounding scope.
            self.line(&format!("NovaInterruptFrame {irq};"));
            self.line(&format!("nova_interrupt_push_defer(&{irq});"));
            self.line(&format!("if (setjmp({irq}.jmp) != 0) {{"));
            self.indent += 1;
            self.emit_landing_refresh();
            self.line(&format!("_nova_fail_top = {df}.prev;"));
            self.line(&leave);
            self.line(&format!(
                "if ({irq}.value_ptr) {{ nova_interrupt_ptr({irq}.value_ptr); }} else {{ nova_interrupt({irq}.value); }}"
            ));
            self.indent -= 1;
            self.line("}");
        }
        self.line(&format!("if (setjmp({df}.jmp) == 0) {{"));
        self.indent += 1;
        self.emit_defer_body_or_record_error(outer, entries, i, outcome);
        self.line("nova_fail_pop();");
        if shielded {
            self.line(&leave);
        }
        if let Some(saved) = saved_chain {
            self.line(&format!("_nova_last_error.frame.error_suppressed = {saved};"));
        }
        self.indent -= 1;
        self.line("} else {");
        self.indent += 1;
        self.line("nova_fail_pop();");
        self.emit_landing_refresh();
        if shielded {
            self.line(&leave);
        }
    }
}
