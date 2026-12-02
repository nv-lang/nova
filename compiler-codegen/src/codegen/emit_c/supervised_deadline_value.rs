//! Deadline protection for the value evaluated after a supervised join.
//!
//! The trailing expression is the owning frame's own code (D442, amendment
//! of 2026-12-01, registry 221.1 No.2146): the assignment is followed by
//! `NOVA_DIRECT_AFTER()`, so a CANCEL noted by a wait the expression made
//! is delivered before any further code of the owner runs. In the deadline
//! path the delivery point sits inside the tail guard: the guard's else
//! branch disarms the timer and pops the frame before rethrowing, which is
//! the frame's own cleanup the amendment requires to complete first.

use super::{CEmitter, SupExit};
use crate::ast::{Block, Expr};

impl CEmitter {
    pub(super) fn emit_supervised_value(
        &mut self,
        id: usize,
        queue_var: &str,
        result: &str,
        body: &Block,
        has_deadline: bool,
        has_on_timeout_frame: bool,
    ) -> Result<(), String> {
        // D414: the value observes the completed children.
        let trailing = body.trailing.as_ref().expect("supervised value requires a trailing expression");
        if has_deadline {
            self.emit_supervised_deadline_value(id, queue_var, result, trailing, has_on_timeout_frame)
        } else {
            let value = self.emit_expr(trailing)?;
            self.line(&format!("{result} = {value}; NOVA_DIRECT_AFTER();"));  /* No.2146 */
            Ok(())
        }
    }

    fn emit_supervised_deadline_value(
        &mut self,
        id: usize,
        queue_var: &str,
        rv: &str,
        trailing: &Expr,
        has_on_timeout_frame: bool,
    ) -> Result<(), String> {
        // D414 keeps the value after join. D442 still covers its
        // direct waits, using the same absolute deadline as the join.
        let tail_timer = format!("_nova_tail_dl_{}", id);
        let tail_guard = format!("_nova_tail_guard_{}", id);
        let disarm = format!("nova_scope_disarm_early_deadline({tail_timer});");
        self.line(&format!("void* {tail_timer} = nova_scope_arm_early_deadline(&{queue_var});"));
        self.line(&format!("NovaFailFrame {tail_guard};"));
        self.line(&format!("nova_fail_push(&{tail_guard});"));
        self.line(&format!("if (setjmp({tail_guard}.jmp) == 0) {{"));
        self.indent += 1;

        let mut exit_lines = vec![disarm.clone(), "nova_fail_pop();".to_string()];
        if has_on_timeout_frame {
            exit_lines.push("nova_fail_pop();".to_string());
        }
        self.sup_exits.push(SupExit {
            id,
            loop_depth: self.loop_scope_floor.len(),
            lines: exit_lines,
        });
        let v = self.emit_expr(trailing)?;
        self.line(&format!("{rv} = {v}; NOVA_DIRECT_AFTER();"));  /* No.2146 */
        self.sup_exits.pop();
        self.line("nova_fail_pop();");
        self.line(&disarm);

        self.indent -= 1;
        self.line("} else {");
        self.indent += 1;
        self.line("nova_fail_pop();");
        self.line(&format!(
            "nova_bool _nova_tail_timed_out_{id} = {tail_guard}.error_kind == NOVA_THROW_CANCEL && nova_scope_early_deadline_fired({tail_timer});"
        ));
        self.line(&disarm);
        self.line(&format!(
            "if (_nova_tail_timed_out_{id}) nova_throw_scope_timeout({queue_var}.deadline_ns);"
        ));
        self.line(&format!(
            "nova_rethrow_scope({tail_guard}.error_msg.ptr, {tail_guard}.error_kind, \
             {tail_guard}.error_user_payload, {tail_guard}.error_user_type_id, {tail_guard}.error_suppressed);"
        ));
        self.indent -= 1;
        self.line("}");
        Ok(())
    }
}
