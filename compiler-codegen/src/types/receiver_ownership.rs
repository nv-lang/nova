//! D133/D432. Keep the receiver and its owned fields in the same flow map as
//! local bindings so branch joins and loop snapshots preserve path sensitivity.
//! The '@' prefix cannot collide with a source binding.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct ReceiverOwner {
    local: bool,
    required: bool,
    cleanup: bool,
    owns_payload: bool,
}

impl ConsumeCtx<'_> {
    pub(super) fn begin_receiver(&mut self, f: &FnDecl, types: &TypeCheckCtx) {
        let Some(r) = f.receiver.as_ref().filter(|r| r.consume) else {
            return;
        };
        let file = f.span.file_id;
        let td = types.types_get_for_file(&r.type_name, file);
        let modules = types.file_modules.borrow();
        let local = td.is_some_and(|t| {
            let origin = t.span.file_id;
            origin == file
                || modules
                    .get(&file)
                    .is_some_and(|m| !m.is_empty() && Some(m) == modules.get(&origin))
        });
        let required = td.map_or_else(
            || self.lin_reg.is_must_consume_name(&r.type_name),
            |t| t.consume,
        );
        let owns_payload = td.is_some_and(|t| {
            let TypeDeclKind::Sum(variants) = &t.kind else {
                return false;
            };
            let bound = t
                .generics
                .iter()
                .filter(|p| p.consume_bound)
                .map(|p| p.name.clone())
                .collect();
            let owns = |ty: &TypeRef| {
                self.lin_reg.type_consume_level(ty, self.module) == Some(ConsumeLevel::MustConsume)
                    || typeref_contains_consume_generic(ty, &bound)
            };
            variants.iter().any(|v| match &v.kind {
                SumVariantKind::Unit => false,
                SumVariantKind::Tuple(items) => items.iter().any(owns),
                SumVariantKind::Record(fields) => fields.iter().any(|f| f.consume || owns(&f.ty)),
            })
        });
        self.owner = Some(ReceiverOwner {
            owns_payload,
            local,
            required,
            cleanup: is_cleanup_method(f),
        });
        self.states.insert("@".into(), VarState::Live);
        for name in self.field_states.keys() {
            self.states.insert(format!("@{name}"), VarState::Live);
        }
    }

    pub(super) fn receiver_exit(&self, span: Span, errors: &mut Vec<Diagnostic>) {
        let Some(owner) = self.owner else { return };
        if owner.required
            && !owner.cleanup
            && !matches!(self.states.get("@"), Some(VarState::Consumed(_)))
        {
            errors.push(Diagnostic::new(
                "[D133-not-consumed] consuming method still owns its receiver on this path. Transfer it or end ownership with `consume @`.",
                span,
            ));
        }
        if owner.cleanup && !matches!(self.states.get("@"), Some(VarState::Consumed(_))) {
            self.check_nested(span, errors);
        }
    }

    fn check_nested(&self, span: Span, errors: &mut Vec<Diagnostic>) {
        if self.owner.is_some_and(|o| o.owns_payload) {
            errors.push(Diagnostic::new(
                "[D133-not-consumed] transfer the sum or unpack its resource payload with `match consume @`.",
                span,
            ));
        }
        let mut fields: Vec<_> = self.field_states.keys().collect();
        fields.sort();
        for field in fields {
            if !matches!(
                self.states.get(&format!("@{field}")),
                Some(VarState::Consumed(_))
            ) {
                errors.push(Diagnostic::new(
                    format!("[D133-not-consumed] transfer or consume field `@{field}` before ending receiver ownership."),
                    span,
                ));
            }
        }
    }

    pub(super) fn end_receiver(&mut self, span: Span, errors: &mut Vec<Diagnostic>) {
        if !self.owner.is_some_and(|o| o.local) {
            errors.push(Diagnostic::new(
                "[D133-receiver-scope] `consume @` requires a consuming method in the module defining the receiver type.",
                span,
            ));
            return;
        }
        self.use_var("@", span, errors);
        self.check_nested(span, errors);
        self.states.insert("@".into(), VarState::Consumed(span));
    }

    pub(super) fn transfer_receiver(&mut self, span: Span, errors: &mut Vec<Diagnostic>) {
        if self.owner.is_none() {
            return;
        }
        self.use_var("@", span, errors);
        for name in self.field_states.keys() {
            let key = format!("@{name}");
            self.use_var(&key, span, errors);
            self.states.insert(key, VarState::Consumed(span));
        }
        self.states.insert("@".into(), VarState::Consumed(span));
    }

    pub(super) fn transfer_place(&mut self, e: &Expr, errors: &mut Vec<Diagnostic>) {
        if self.owner.is_none() {
            return;
        }
        match &e.kind {
            ExprKind::SelfAccess => self.transfer_receiver(e.span, errors),
            ExprKind::Member { obj, name } if matches!(obj.kind, ExprKind::SelfAccess) => {
                self.mark_field_consumed(name, e.span);
            }
            ExprKind::TupleLit(items) => {
                for item in items {
                    self.transfer_place(item, errors);
                }
            }
            _ => {}
        }
    }
}
