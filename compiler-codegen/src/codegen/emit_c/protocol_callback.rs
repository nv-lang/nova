//! D497 permits different protocol layouts across a callback boundary.
//! Adapt the closure signature, including nested callbacks, before erasing it.
use super::CEmitter;
use crate::ast::{EffectMethod, Expr, ExprId, ExprKind, FnDecl, TypeRef};

impl CEmitter {
    pub(super) fn register_callback_type(&mut self, f: &FnDecl) {
        // Only declarations with a protocol or a callback in the signature
        // can require a projection. Keep overload identity by declaration span.
        if !f
            .params
            .iter()
            .map(|p| &p.ty)
            .chain(f.return_type.iter())
            .any(|t| {
                self.extract_protocol_type_name(t.strip_modifiers())
                    .is_some()
                    || self.resolve_fn_typeref(t).is_some()
            })
        {
            return;
        }
        let entries = self.callback_types.entry(f.name.clone()).or_default();
        if entries.iter().any(|t| t.span() == f.span) {
            return;
        }
        entries.push(TypeRef::Func {
            params: f.params.iter().map(|p| p.ty.clone()).collect(),
            return_type: f.return_type.clone().map(Box::new),
            span: f.span,
            param_isolation: vec![],
            return_isolated: f.return_isolated,
            effects: vec![],
            forbid: vec![],
            extern_abi: None,
        });
    }

    fn callback_type(&self, name: &str, id: ExprId) -> Option<&TypeRef> {
        if self.var_types.contains_key(name) {
            return self.current_fn_param_typerefs.get(name);
        }
        let entries = self.callback_types.get(name)?;
        if let Some(span) = self.resolved_callees.get(&id) {
            return entries.iter().find(|ty| ty.span() == *span);
        }
        match entries.as_slice() {
            [ty] => Some(ty),
            _ => None,
        }
    }

    pub(super) fn callback_expr_type(&self, expr: &Expr) -> Option<TypeRef> {
        match &expr.kind {
            ExprKind::Ident(name) => {
                if let Some(ty) = self.callback_type(name, expr.id) {
                    return self.resolve_fn_typeref(ty);
                }
            }
            ExprKind::Call { func, .. } => {
                if let ExprKind::Ident(name) = &func.kind {
                    if let Some(TypeRef::Func {
                        return_type: Some(ret),
                        ..
                    }) = self.callback_type(name, expr.id)
                    {
                        return self.resolve_fn_typeref(ret);
                    }
                }
            }
            _ => {}
        }
        let resolved = self.resolved_types.get(&expr.id)?;
        let ty = self.resolved_type_to_typeref_named(resolved, expr.span)?;
        self.resolve_fn_typeref(&ty)
    }

    pub(super) fn callback_adapter(
        &mut self,
        callee: &str,
        call: ExprId,
        index: usize,
        value: &Expr,
    ) -> Option<String> {
        let TypeRef::Func { params, .. } = self.callback_type(callee, call)? else {
            return None;
        };
        let slot = self.resolve_fn_typeref(params.get(index)?)?;
        self.adapter_for_slot(value, &slot)
    }

    pub(super) fn adapter_for_slot(&mut self, value: &Expr, slot: &TypeRef) -> Option<String> {
        let actual = self.callback_expr_type(value)?;
        self.emit_callback_adapter(&actual, slot, 0)
    }

    pub(super) fn adapt_callback_value(
        &mut self,
        expr: &Expr,
        slot: &TypeRef,
        value: String,
    ) -> String {
        if let Some(adapter) = self.adapter_for_slot(expr, slot) {
            return self.wrap_callback(&adapter, value);
        }
        value
    }

    pub(super) fn wrap_callback(&mut self, adapter: &str, value: String) -> String {
        let tmp = self.fresh_tmp();
        self.line(&format!(
            "NovaClosBase* {tmp} = nova_alloc(sizeof(NovaClosBase));"
        ));
        self.line(&format!("{tmp}->fn = (void*){adapter};"));
        self.line(&format!("{tmp}->env = {value};"));
        format!("(void*){tmp}")
    }

    fn emit_callback_adapter(
        &mut self,
        actual: &TypeRef,
        slot: &TypeRef,
        depth: usize,
    ) -> Option<String> {
        if depth > 64 {
            return None;
        }
        let TypeRef::Func {
            params: ap,
            return_type: ar,
            ..
        } = actual
        else {
            return None;
        };
        let TypeRef::Func {
            params: sp,
            return_type: sr,
            ..
        } = slot
        else {
            return None;
        };
        if ap.len() != sp.len() {
            return None;
        }
        let mut body = String::new();
        let mut params = vec!["void* env".to_owned()];
        let mut types = vec!["void*".to_owned()];
        let mut args = vec!["src->env".to_owned()];
        for (i, (a, s)) in ap.iter().zip(sp).enumerate() {
            let t = self.type_ref_to_c(s).ok()?;
            params.push(format!("{} p{i}", self.sum_closure_param_c(&t)));
            types.push(self.sum_closure_param_c(&self.type_ref_to_c(a).ok()?));
            args.push(self.project_callback_value(s, a, &format!("p{i}"), &mut body, depth));
        }
        let ret = |r: &Option<Box<TypeRef>>| match r {
            Some(t) => self.type_ref_to_c(t).ok(),
            None => Some("nova_unit".to_owned()),
        };
        let (from, to) = (ret(ar)?, ret(sr)?);
        let mut post = String::new();
        let result = match (ar, sr) {
            (Some(a), Some(s)) => self.project_callback_value(a, s, "result", &mut post, depth),
            _ => "result".to_owned(),
        };
        if body.is_empty() && post.is_empty() {
            return None;
        }
        let name = self.fresh_tmp_named("protocol_adapter");
        let signature = format!(
            "{}{to} {name}({})",
            self.top_level_storage(),
            params.join(", ")
        );
        self.lambda_forward_decls
            .push_str(&format!("{signature};\n"));
        self.lambda_impls.push_str(&format!(
            "{signature} {{\n    NovaClosBase* src = env;\n{body}    {from} result = (({from}(*)({}))(src->fn))({});\n{post}    return {result};\n}}\n",
            types.join(", "), args.join(", ")
        ));
        Some(name)
    }

    fn project_callback_value(
        &mut self,
        from: &TypeRef,
        to: &TypeRef,
        value: &str,
        body: &mut String,
        depth: usize,
    ) -> String {
        if let (Some(a), Some(s)) = (self.resolve_fn_typeref(from), self.resolve_fn_typeref(to)) {
            if let Some(adapter) = self.emit_callback_adapter(&a, &s, depth + 1) {
                body.push_str(&format!(
                    "    NovaClosBase* {value}_clos = nova_alloc(sizeof(NovaClosBase));\n    {value}_clos->fn = (void*){adapter};\n    {value}_clos->env = {value};\n"
                ));
                return format!("{value}_clos");
            }
        }
        if let (Some((src, source, _)), Some((dst, proto, _))) = (
            self.protocol_box_c_type_for(from.strip_modifiers()),
            self.protocol_box_c_type_for(to.strip_modifiers()),
        ) {
            if src != dst {
                // Both the box and nested closures can outlive this invocation.
                let vt = dst.replacen("NovaBox_", "NovaVtable_", 1);
                let (Some((_, provided)), Some((_, methods))) = (
                    self.protocol_method_registry.get(&source),
                    self.protocol_method_registry.get(&proto),
                ) else {
                    return value.to_owned();
                };
                let missing = |m: &EffectMethod| !provided.iter().any(|p| p.name == m.name);
                if methods.iter().any(missing) {
                    let entries: Vec<_> = methods.iter().map(|m| (m.clone(), missing(m))).collect();
                    return self.project_with_defaults(&src, &dst, &proto, &entries, value, body)
                        .unwrap_or_else(|| {
                            // Never reinterpret the source vtable after a failed projection.
                            self.strict_errors.borrow_mut().push(format!(
                                "error E7201: cannot project `{source}` onto `{proto}` for callback dispatch"
                            ));
                            value.to_owned()
                        });
                }
                body.push_str(&format!(
                    "    {vt}* {value}_vt = nova_alloc(sizeof({vt}));\n"
                ));
                for m in methods {
                    let field = Self::mangle_field_name(&m.name);
                    body.push_str(&format!(
                        "    {value}_vt->{field} = {value}.vtable->{field};\n"
                    ));
                }
                return format!("({dst}){{ .data = {value}.data, .vtable = {value}_vt }}");
            }
        }
        value.to_owned()
    }

    /// A default can call other methods on the destination protocol. The
    /// context holds the original box and the destination dispatch table.
    /// All projected methods share this receiver, including forwarded ones.
    fn project_with_defaults(
        &mut self,
        src: &str,
        dst: &str,
        proto: &str,
        entries: &[(EffectMethod, bool)],
        value: &str,
        body: &mut String,
    ) -> Option<String> {
        let vt = dst.replacen("NovaBox_", "NovaVtable_", 1);
        let mut init = String::new();
        for (m, missing) in entries {
            let field = Self::mangle_field_name(&m.name);
            let thunk = self.fresh_tmp_named("callback_method");
            let mut params = vec!["void* context".to_string()];
            let mut args = String::new();
            for (i, p) in m.params.iter().enumerate() {
                let Ok(ty) = self.type_ref_to_c(&p.ty) else {
                    return None;
                };
                params.push(format!("{ty} a{i}"));
                args.push_str(&format!(", a{i}"));
            }
            let ret = match m.return_type.as_ref().map(|ty| self.type_ref_to_c(ty)) {
                Some(Ok(ty)) => ty,
                Some(Err(_)) => return None,
                None => "nova_unit".into(),
            };
            let code = if *missing {
                if m.default_body.is_none() {
                    return None;
                }
                let name = self.fresh_tmp_named("callback_default");
                let Some(default) = self.try_emit_default_body_candidates(
                    proto,
                    dst,
                    &m.name,
                    &[(proto.to_owned(), m.clone())],
                    &[name],
                    true,
                ) else {
                    return None;
                };
                format!("    {dst} target = *({dst}*)context;\n    target.data = context;\n    return {default}(target{args});")
            } else {
                format!("    {src}* source = (({dst}*)context)->data;\n    return source->vtable->{field}(source->data{args});")
            };
            let sig = format!(
                "{}{ret} {thunk}({})",
                self.top_level_storage(),
                params.join(", ")
            );
            self.lambda_forward_decls.push_str(&format!("{sig};\n"));
            self.lambda_impls
                .push_str(&format!("{sig} {{\n{code}\n}}\n"));
            init.push_str(&format!("    {value}_vt->{field} = {thunk};\n"));
        }
        body.push_str(&format!(
            "    {vt}* {value}_vt = nova_alloc(sizeof({vt}));\n{init}    {src}* {value}_src = nova_alloc(sizeof({src}));\n    *{value}_src = {value};\n    {dst}* {value}_ctx = nova_alloc(sizeof({dst}));\n    {value}_ctx->data = {value}_src;\n    {value}_ctx->vtable = {value}_vt;\n"
        ));
        Some(format!(
            "({dst}){{ .data = {value}_ctx, .vtable = {value}_vt }}"
        ))
    }
}
