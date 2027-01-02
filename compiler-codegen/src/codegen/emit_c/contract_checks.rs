//! Contract failure emission, including caller and check locations.
use super::*;

// Keep the original predicate node: entry snapshots for old(...) use its
// subtree identity. Reuse the normal iterator and binding machinery.
#[derive(Clone, Copy)]
pub(super) enum ForBody<'a> {
    Block(&'a Block),
    Quantifier { predicate: &'a Expr, answer: &'a str, universal: bool },
}

impl ForBody<'_> {
    pub(super) fn emit(self, out: &mut CEmitter, skip_preempt: bool) -> Result<(), String> {
        match self {
            Self::Block(block) => out.emit_loop_body_inline_ex(block, skip_preempt),
            Self::Quantifier { predicate, answer, universal } => {
                if !skip_preempt {
                    out.line("nova_preempt_check();");
                }
                let test = out.emit_expr(predicate)?;
                let negate = if universal { "!" } else { "" };
                out.line(&format!("if ({negate}({test})) {{ {answer} = {}; break; }}", !universal));
                Ok(())
            }
        }
    }
}

impl CEmitter {
    pub(super) fn emit_quantifier(
        &mut self, var: &str, range: &Expr, predicate: &Expr, universal: bool,
    ) -> Result<String, String> {
        let answer = self.fresh_tmp();
        self.line(&format!("nova_bool {answer} = {universal};"));
        let pattern = Pattern::Ident {
            name: var.into(), span: range.span, is_mut: false, is_consume: false,
        };
        let saved = self.enter_local_types();
        let body = ForBody::Quantifier { predicate, answer: &answer, universal };
        let result = self.emit_for(&pattern, range, body, false);
        self.leave_local_types(saved);
        result.map(|_| answer)
    }

    pub(super) fn emit_contract_expr(&mut self, effects: &[TypeRef], expr: &Expr) -> Result<String, String> {
        let active = effects.iter().filter_map(|ty| match ty {
            TypeRef::Named { path, .. } => path.last().cloned(),
            _ => None,
        }).collect();
        let outer = self.contract_effects.replace(active);
        let result = self.emit_expr(expr);
        self.contract_effects = outer;
        result
    }

    // Select only a declared pure observation in this contract's effect
    // row. Type inference and dispatch must agree before D484 sequences
    // the operands. Ordinary calls outside a contract keep their target.
    pub(super) fn contract_view(&self, func: &Expr, args: &[CallArg]) -> Option<(&str, &str, &str)> {
        let active = self.contract_effects.as_ref()?;
        let ExprKind::Ident(name) = &func.kind else { return None };
        for (effect, view, op) in &self.pure_view_ops {
            if view != name || !active.contains(effect) {
                continue;
            }
            let (params, ret) = self.effect_schemas.get(effect)?.get(op)?;
            if params.len() == args.len() && (view == op || args.iter().zip(params).all(|(a, ty)| {
                self.infer_expr_c_type(a.expr()) == *ty
            })) {
                return Some((effect, op, ret));
            }
        }
        None
    }

    /// Plan 140.1 Ф.2 (D24 amend): render the optional contract `user_msg`
    /// argument for `nova_contract_violation`. `None` → `"NULL"` (format A,
    /// no message); `Some(msg)` → a C-escaped string literal `"<msg>"`
    /// (format B: `<msg> (<expr>)`). The location is auto-prefixed by the
    /// runtime — the user message must NOT include it.
    pub(super) fn contract_msg_arg(message: &Option<String>) -> String {
        match message {
            None => "NULL".to_string(),
            Some(m) => format!("\"{}\"", Self::escape_c_str(m)),
        }
    }

    /// Plan 140.3 ([M-140.1-message-interpolation]): эмитит ОДИН контракт-чек
    /// `if (!(cond)) <violation>;`. Статическое сообщение (или его отсутствие) —
    /// прежний zero-cost one-liner через `nova_contract_violation`. ИНТЕРПОЛИРОВАННОЕ
    /// (`contract.message_expr` = `InterpolatedStr`) — failure-БЛОК, который строит
    /// сообщение LAZY (только при провале, внутри `if`) через interp-машинерию и
    /// маршрутизируется через `nova_contract_violation_dyn` (nova_str user_msg).
    /// `cond_c` — уже сэмиченное C-условие; `kind_c` ∈ {NOVA_CONTRACT_PRE/_POST/_INV};
    /// `raw_src` — НЕэкранированный source контракта для диагностики.
    pub(super) fn emit_contract_check(
        &mut self,
        cond_c: &str,
        kind_c: &str,
        fn_name: &str,
        raw_src: &str,
        file_lit: &str,
        line: usize,
        message: &Option<String>,
        message_expr: &Option<Expr>,
    ) -> Result<(), String> {
        let esc_src = Self::escape_c_str(raw_src);
        if let Some(msg_expr) = message_expr {
            if let ExprKind::InterpolatedStr { parts } = &msg_expr.kind {
                self.line(&format!("if (!({})) {{", cond_c));
                self.indent += 1;
                // Capture the emitted message-build region so an `ensures` message
                // can have `result` rewritten to the collected `_nova_result` C var
                // (mirror of the condition's `substitute_result_var`), letting
                // `${result}` interpolate the actual return value. For `requires`
                // (PRE) `result` is illegal, so the region is left untouched.
                let region_start = self.out.len();
                let msg_var = self.emit_interpolated_str(parts)?;
                if kind_c == "NOVA_CONTRACT_POST" {
                    let region = self.out.split_off(region_start);
                    self.out.push_str(&Self::substitute_result_var_in_code(&region));
                }
                // Plan 280 E3 (D468): body rule -- a declared `CallerLoc`
                // parameter replaces this clause's own location. Plan 296
                // finding 34: the clause's own location is not lost, it is
                // the `[in <fn> at <file>:<line>]` tail (D468, "the message
                // carries both places").
                match self.caller_loc_param_for_contract(kind_c)? {
                    Some(p) => self.line(&format!(
                        "nova_contract_violation_dyn_s({}, \"{}\", \"{}\", {}->file, (int){}->line, \"{}\", {}, {});",
                        kind_c, fn_name, esc_src, p, p, file_lit, line, msg_var
                    )),
                    None => self.line(&format!(
                        "nova_contract_violation_dyn({}, \"{}\", \"{}\", \"{}\", {}, {});",
                        kind_c, fn_name, esc_src, file_lit, line, msg_var
                    )),
                }
                self.indent -= 1;
                self.line("}");
                return Ok(());
            }
        }
        let msg_arg = Self::contract_msg_arg(message);
        // Plan 296 finding 34: the CallerLoc door keeps the clause's own
        // location as the `[in <fn> at <file>:<line>]` tail (D468).
        match self.caller_loc_param_for_contract(kind_c)? {
            Some(p) => self.line(&format!(
                "if (!({})) nova_contract_violation_s({}, \"{}\", \"{}\", {}->file, (int){}->line, \"{}\", {}, {});",
                cond_c, kind_c, fn_name, esc_src, p, p, file_lit, line, msg_arg
            )),
            None => self.line(&format!(
                "if (!({})) nova_contract_violation({}, \"{}\", \"{}\", \"{}\", {}, {});",
                cond_c, kind_c, fn_name, esc_src, file_lit, line, msg_arg
            )),
        }
        Ok(())
    }
}
