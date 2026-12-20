//! A bare `Ok`/`Err` built as the concrete mono `Result` instance of its
//! position (registry 221.1 №2590).

use super::CEmitter;
use crate::ast::{CallArg, Expr, ExprKind};

impl CEmitter {
    /// Only the immediate constructor inherits the slot type. A local callable
    /// or resolved function named Ok or Err retains its ordinary call path.
    pub(super) fn emit_targeted_result_ctor(
        &mut self,
        expr: &Expr,
        target: &str,
    ) -> Result<Option<String>, String> {
        let ExprKind::Call { func, args, .. } = &expr.kind else {
            return Ok(None);
        };
        let ExprKind::Ident(name) = &func.kind else {
            return Ok(None);
        };
        if !matches!(name.as_str(), "Ok" | "Err")
            || self.var_types.contains_key(name)
            || self.resolved_callees.contains_key(&expr.id)
        {
            return Ok(None);
        }
        let Some((ok, err)) = self.novares_ok_err(target) else {
            return Ok(None);
        };
        // This path bypasses emit_expr. Transfer ownership before emitting
        // the payload, including in typed bindings and explicit returns (#2592).
        self.disarm_auto_cleanup_receiver_call(expr);
        self.emit_result_ctor_named(name, args, &ok, &err)
    }

    /// Both a return slot and an enclosing constructor supply a concrete
    /// Result schema. Keep record and None hints local to this payload (#546,
    /// #250, #251). A sum hint spanning its subtree would leak into unrelated
    /// variant calls (M-178-variant-ctor-target-sum).
    pub(super) fn emit_result_ctor_named(
        &mut self,
        name: &str,
        args: &[CallArg],
        ok_c: &str,
        err_c: &str,
    ) -> Result<Option<String>, String> {
        let [payload] = args else {
            return Ok(None);
        };
        let payload_c = match name {
            "Ok" => ok_c,
            "Err" => err_c,
            _ => return Ok(None),
        };
        self.register_novares_decl(ok_c, err_c);
        let suffix = Self::novares_name(ok_c, err_c);
        let saved_record = self.expected_record_type.clone();
        let saved_option = self.expected_option_elem_hint.clone();
        self.expected_record_type = Self::debt_struct_name_from_c_type(payload_c);
        let bare_none = matches!(&payload.expr().kind, ExprKind::Ident(n) if n == "None");
        self.expected_option_elem_hint =
            crate::codegen::option_none_hint::payload_hint_for(payload_c, bare_none);
        let emitted = self.emit_expr_with_target_type(payload.expr(), payload_c);
        self.expected_record_type = saved_record;
        self.expected_option_elem_hint = saved_option;
        emitted.map(|arg| Some(format!("nova_make_NovaRes_{suffix}_{name}({arg})")))
    }
    /// №2594: a value-form `if`/`match` in a slot of a known `Result` type.
    /// `emit_expr` derives its type from the arms alone; the slot's declared
    /// type is passed as that expression's expected type. Any other
    /// expression, or a slot of another type, keeps the ordinary path.
    pub(super) fn emit_expr_in_result_slot(
        &mut self,
        expr: &Expr,
        expected: &str,
    ) -> Result<Option<String>, String> {
        if self.novares_ok_err(expected).is_none() {
            return Ok(None);
        }
        match &expr.kind {
            // emit_expr's entry step (auto-cleanup receiver disarm) is bypassed here.
            ExprKind::If { cond, then, else_: Some(else_) } => {
                self.disarm_auto_cleanup_receiver_call(expr);
                self.emit_if_expr(cond, then, Some(else_), expr.id, Some(expected)).map(Some)
            }
            ExprKind::Match { scrutinee, arms } => {
                self.disarm_auto_cleanup_receiver_call(expr);
                self.emit_match(scrutinee, arms, expr.id, Some(expected)).map(Some)
            }
            _ => Ok(None),
        }
    }
}
