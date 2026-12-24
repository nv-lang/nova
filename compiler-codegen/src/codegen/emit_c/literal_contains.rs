//! Borrowed storage for direct calls to the standard Vec.contains method.
use super::{ArrayElem, CEmitter, Expr, ExprKind, FnDecl, UnOp};

impl CEmitter {
    // The only borrowed Vec here is a direct receiver of the audited,
    // non-linear std method. It reads data and len and passes element copies
    // to Equal. No view is returned, captured or exposed to the caller.
    pub(super) fn literal_contains_view(
        &mut self, obj: &Expr, method: &FnDecl, elem: &str, vec_ty: &str,
    ) -> Result<Option<String>, String> {
        let ExprKind::ArrayLit(items) = &obj.kind else { return Ok(None) };
        if self.std_vec_access != Some(method.span.file_id)
            || !method.receiver.as_ref().is_some_and(|r| !r.mutable && !r.consume
                && !r.carrier_bounds.iter().any(|g| g.consume_bound))
            || items.repeat.is_some() || items.is_empty()
            || self.current_array_protocol_box.is_some() || self.current_array_elem_hint.is_some()
            || items.iter().any(|e| matches!(e, ArrayElem::Spread(_)))
        {
            return Ok(None);
        }
        let Some(vec) = vec_ty.strip_suffix('*') else { return Ok(None) };
        let scalar = Self::c_leaf_size_align(elem).filter(|_| !elem.ends_with('*'));
        if scalar.is_none() && (!self.value_record_fields.contains_key(elem)
            || self.recv_pinned_c.contains(elem))
        {
            return Ok(None);
        }
        let values = items.iter().map(|item| match item {
            ArrayElem::Item(e) => self.literal_static_init(e, elem),
            ArrayElem::Spread(_) => None,
        }).collect::<Option<Vec<_>>>();
        // Bound the aggregate additional frame cost, including nested calls.
        // Allow one Vec header plus alignment slack. Mixed records must
        // consist of plain scalar slots, with a known layout.
        const FRAME_BUDGET: usize = 1024;
        let n = items.len();
        let mut bytes = 32;
        if values.is_none() {
            let layout = scalar.or_else(|| {
                let fields = self.value_struct_field_tys.get(elem)?;
                if fields.iter().any(|ty| ty.ends_with('*') || Self::c_leaf_size_align(ty).is_none()) {
                    return None;
                }
                self.value_struct_size_align(elem, 0)
            });
            let Some((size, _)) = layout else { return Ok(None) };
            bytes += n.saturating_mul(size as usize).min(FRAME_BUDGET);
        }
        if self.literal_stack_bytes + bytes > FRAME_BUDGET {
            return Ok(None);
        }
        self.literal_stack_bytes += bytes;
        let data = self.fresh_tmp();
        let view = self.fresh_tmp();
        if let Some(values) = values {
            self.line(&format!("static const {elem} {data}[{n}] = {{ {} }};", values.join(", ")));
        } else {
            self.line(&format!("{elem} {data}[{n}];"));
            for (i, item) in items.iter().enumerate() {
                let ArrayElem::Item(e) = item else { unreachable!() };
                let value = self.emit_expr_with_target_type(e, elem)?;
                self.line(&format!("{data}[{i}] = {value};"));
            }
        }
        // Vec has a mutable data pointer even for a read-only receiver.
        self.line(&format!("{vec} {view} = {{ ({elem}*){data}, {n}, {n} }};"));
        Ok(Some(format!("&{view}")))
    }

    // Only genuine C static initializers. Reuse the literal pool's bytes
    // (a nova_str value from the pool is not itself a C constant expression).
    fn literal_static_init(&mut self, e: &Expr, ty: &str) -> Option<String> {
        match &e.kind {
            ExprKind::StrLit(s) if ty == "nova_str" => {
                let ptr = if s.is_empty() { "(const uint8_t*)\"\"".to_string() }
                    else { format!("{}_buf", self.intern_str_literal(s)) };
                Some(format!("{{ {ptr}, {} }}", s.len()))
            }
            ExprKind::Unary { op: UnOp::Neg, operand }
                if (matches!(operand.kind, ExprKind::IntLit(n) if n >= 0) || matches!(operand.kind, ExprKind::FloatLit(_)))
                    && matches!(ty, "nova_int" | "nova_f64") => self.emit_const_expr(e).ok(),
            ExprKind::IntLit(_) | ExprKind::CharLit(_) | ExprKind::BoolLit(_)
            | ExprKind::FloatLit(_) if Self::c_leaf_size_align(ty).is_some()
                && ty != "nova_str" && !ty.ends_with('*') =>
                    self.emit_const_expr_typed(e, Some(ty)).ok(),
            ExprKind::RecordLit { fields, .. } if !self.recv_pinned_c.contains(ty) => {
                let order = self.value_record_fields.get(ty)?.clone();
                let types = self.value_struct_field_tys.get(ty)?.clone();
                if fields.len() != order.len() || fields.len() != types.len() {
                    return None;
                }
                let mut init = Vec::new();
                for (key, field_ty) in order.iter().zip(types) {
                    let field = fields.iter().find(|f| !f.is_spread && f.name == *key)?;
                    init.push(self.literal_static_init(field.value.as_ref()?, &field_ty)?);
                }
                Some(format!("{{ {} }}", init.join(", ")))
            }
            _ => None,
        }
    }
}
