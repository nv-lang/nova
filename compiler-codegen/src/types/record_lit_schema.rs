//! Registry 221.1 #1448 + #1096: a record literal is checked against the schema
//! of the record it builds.
//!
//! Every other position that holds a value of a known type -- argument, `let`
//! annotation, return, array element -- goes through `assignable`, with all of
//! its coercions (D44 literal adaptation, D55 sum/newtype auto-wrap, D227 range,
//! D54 narrowing, D429 `#coerce`). The field of a record literal did not: its
//! value was walked for its own sake and never compared with the declared field
//! type, so `Hold { tok: Other { .. } }` at `tok Tok` built a `Hold` whose `tok`
//! pointed at an `Other` (#1448). Completeness had one door out of three: the
//! named literal of a plain record (`E_MISSING_FIELD_IN_LITERAL`, #1142); the
//! record VARIANT of a sum, `Self { .. }` and the ANONYMOUS literal whose type
//! comes from the position (`ro u User = { id: 2 }`) left the missing field
//! uninitialised (#1096). A field the record does not declare reached the C
//! compiler.
//!
//! Two entry points, one check (`record_lit_faults`):
//!
//! * `check_named_record_lit` -- `T { .. }`, `Sum.Variant { .. }`,
//!   `Variant { .. }`, `Self { .. }`; called from `f1_expr_inner`, where every
//!   named literal passes whatever its position;
//! * `anon_record_lit_compat` -- `{ .. }` against an expected record type; called
//!   from `assignable_direct`, so every position that already has a door gets
//!   this one for free, nested anonymous literals included (the field value is
//!   itself checked through `assignable`).
//!
//! What is NOT judged, on purpose: a field whose declared type mentions the
//! record's own type parameters with no concrete argument known (a bare generic
//! literal -- its arguments are inferred FROM the fields); `#from_fields` targets
//! (`{ k: v }` there is a map, D55 map-coercion); a literal with a spread (D60)
//! is not required to be complete -- the rest comes from the donor.

use super::*;

/// The declared shape a record literal is checked against.
pub(super) struct LitSchema<'t> {
    /// How the diagnostics name the type (`Hold`, `Shape.Sq`).
    pub(super) display: String,
    /// The declared fields; borrowed, or the composition of a record family
    /// (D525), which is this literal's own copy of what the family gives.
    pub(super) fields: std::borrow::Cow<'t, [RecordField]>,
    /// The record's own type parameters.
    pub(super) own_generics: HashSet<String>,
    /// Concrete arguments for `own_generics`, when the position knows them.
    pub(super) subst: HashMap<String, TypeRef>,
    /// Associated constants: `E_CONST_FIELD_IN_LITERAL` owns those names.
    pub(super) assoc_consts: Vec<String>,
    /// What a spread source must be (D60 rule 5: "строго тот же тип");
    /// `None` where that type is not a plain name (a variant, a generic).
    pub(super) spread_target: Option<TypeRef>,
}

/// `E_MISSING_FIELD_IN_LITERAL` text -- shared by #1142's plain-record site and
/// the doors this module adds, so one reason reads one way.
pub(super) fn missing_field_message(type_display: &str, missing: &[&str]) -> String {
    format!(
        "[E_MISSING_FIELD_IN_LITERAL] record literal `{}{{ … }}` does not initialise {}: {}. \
         Construction requires every declared field (D02 §Construction); add it, or copy the \
         rest from another value with `...other`.",
        type_display,
        if missing.len() == 1 { "field" } else { "fields" },
        missing.join(", "),
    )
}

impl<'a> TypeCheckCtx<'a> {
    /// The schema of a declared type, as a record-literal target: a plain
    /// record (through aliases), never a `#from_fields` map type.
    pub(super) fn record_schema_of_type(
        &self,
        name: &str,
        args: &[TypeRef],
        at: Span,
        depth: u8,
    ) -> Option<LitSchema<'a>> {
        let td = self.type_decl_at_ref(name, at)?;
        match &td.kind {
            TypeDeclKind::Record(fields) => {
                if td.attrs.iter().any(|a| matches!(a, TypeAttr::FromFields)) {
                    return None;
                }
                // D525 §2 item 5: a record family is built and read as its
                // composition. The arguments are the position's; a family
                // without parameters has one; with none to give, there is no
                // composition to judge against (the literal door refuses it).
                if Self::is_family(td) && args.len() == td.generics.len() {
                    let mut faults = Vec::new();
                    let found = self.family_specialization(td, args, at, &mut faults);
                    self.family_flush(faults);
                    let found = found?;
                    return Some(LitSchema {
                        display: name.to_string(),
                        fields: std::borrow::Cow::Owned(found.fields.clone()),
                        own_generics: HashSet::new(),
                        subst: HashMap::new(),
                        assoc_consts: td.assoc_consts.iter().map(|c| c.name.clone()).collect(),
                        spread_target: None,
                    });
                }
                let own_generics: HashSet<String> = td.generics.iter().map(|g| g.name.clone()).collect();
                let subst = if args.len() == td.generics.len() {
                    td.generics.iter().map(|g| g.name.clone()).zip(args.iter().cloned()).collect()
                } else {
                    HashMap::new()
                };
                let spread_target = td.generics.is_empty().then(|| TypeRef::Named {
                    path: vec![name.to_string()],
                    generics: Vec::new(),
                    span: Span::default(),
                });
                Some(LitSchema {
                    display: name.to_string(),
                    fields: std::borrow::Cow::Borrowed(fields.as_slice()),
                    own_generics,
                    subst,
                    assoc_consts: td.assoc_consts.iter().map(|c| c.name.clone()).collect(),
                    spread_target,
                })
            }
            TypeDeclKind::Alias(TypeRef::Named { path, generics, .. })
                if depth < 8 && td.generics.is_empty() =>
            {
                self.record_schema_of_type(path.last()?, generics, at, depth + 1)
            }
            _ => None,
        }
    }

    /// The record variant `variant` of the sum `sum_name`.
    fn variant_schema(&self, sum_name: &str, variant: &str) -> Option<LitSchema<'a>> {
        let td = self.types_get_here(sum_name)?;
        let TypeDeclKind::Sum(vs) = &td.kind else { return None };
        let v = vs.iter().find(|v| v.name == variant)?;
        let SumVariantKind::Record(fields) = &v.kind else { return None };
        Some(LitSchema {
            display: format!("{sum_name}.{variant}"),
            fields: std::borrow::Cow::Borrowed(fields.as_slice()),
            own_generics: td.generics.iter().map(|g| g.name.clone()).collect(),
            subst: HashMap::new(),
            assoc_consts: Vec::new(),
            spread_target: None,
        })
    }

    /// `T { .. }`, `Sum.V { .. }`, `V { .. }`, `Self { .. }`. The second value
    /// says whether this door owns completeness: the plain named record has
    /// its own site (#1142, `walk_expr`), everything else is new here.
    pub(super) fn named_lit_schema(&self, path: &[String], at: Span) -> Option<(LitSchema<'a>, bool)> {
        let last = path.last()?;
        if last == "Self" {
            let recv = self.current_recv_type.borrow().clone()?;
            return self.record_schema_of_type(&recv, &[], Span::default(), 0).map(|s| (s, true));
        }
        if path.len() >= 2 {
            let owner = &path[path.len() - 2];
            if let Some(s) = self.variant_schema(owner, last) {
                return Some((s, true));
            }
        }
        // Item 30 (pg_polaris_message): the type door is taken only when the
        // named type has a RECORD-literal reading (`record_schema_of_type`
        // already returns None for a sum). A name that is ALSO a non-record
        // type (a sum: Polaris's `Message` beside the driver's
        // `DecodeOutcome.Message`) falls through to the owner search -- a sum
        // cannot be record-built, so the variant schema is the only valid
        // reading.
        if let Some(s) = self.record_schema_of_type(last, &[], at, 0) {
            return Some((s, false));
        }
        // A bare record variant: the ONE sum declaring it (the owner search
        // `f1_expr_inner` and `infer_expr_type` already do for this shape).
        // Registry 221.1 №1030: the owners are what the CURRENT FILE sees, not
        // a walk of the bare-named `types` (one `Slot` for two modules).
        let owners: Vec<&'a TypeDecl> = self
            .variant_owners_here(last)?
            .into_iter()
            .filter(|td| {
                matches!(&td.kind, TypeDeclKind::Sum(vs)
                    if vs.iter().any(|v| v.name == *last && matches!(v.kind, SumVariantKind::Record(_))))
            })
            .collect();
        let owner = self.the_one_owner_here(&owners)?;
        self.variant_schema(&owner.name, last).map(|s| (s, true))
    }

    /// Every fault of `fields` against `schema`, as ready diagnostics.
    fn record_lit_faults(
        &self,
        fields: &[RecordLitField],
        schema: &LitSchema<'_>,
        lit_span: Span,
        check_missing: bool,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) -> Vec<(String, Span)> {
        let mut faults = Vec::new();
        let ty = &schema.display;
        // D60: the donor of `...src` is of the literal's own type.
        if let Some(target) = &schema.spread_target {
            for src in fields.iter().filter(|f| f.is_spread).filter_map(|f| f.value.as_ref()) {
                if let Compat::Bad { found } = self.assignable(src, target, expr_gs, exp_gs, scope) {
                    faults.push((
                        format!(
                            "[E7301] cannot spread a value of type `{found}` into a `{ty}` \
                             literal -- the source of `...` is of the literal's own type (D60)"
                        ),
                        src.span,
                    ));
                }
            }
        }
        for f in fields.iter().filter(|f| !f.is_spread) {
            let Some(decl) = schema.fields.iter().find(|d| d.name == f.name) else {
                if !schema.assoc_consts.iter().any(|c| c == &f.name) {
                    faults.push((
                        format!("[E_RECORD_UNKNOWN_FIELD] record `{ty}` has no field `{}`", f.name),
                        f.span,
                    ));
                }
                continue;
            };
            let declared = subst_typeref(&decl.ty, &schema.subst);
            if typeref_mentions_any(&declared, &schema.own_generics) {
                continue;
            }
            // `{ name }` punning (D52): the value is the binding of that name.
            let punned;
            let value = match &f.value {
                Some(v) => v,
                None => {
                    punned = Expr::new(ExprKind::Ident(f.name.clone()), f.span);
                    &punned
                }
            };
            let field = &f.name;
            let shown = typeref_display(&declared);
            match self.assignable(value, &declared, expr_gs, exp_gs, scope) {
                Compat::Ok | Compat::Unknown => {}
                Compat::Bad { found } => faults.push((
                    format!(
                        "[E7301] cannot initialise field `{field}` of `{ty}` declared as \
                         `{shown}` with a value of type `{found}`"
                    ),
                    value.span,
                )),
                Compat::OutOfRange { msg } => {
                    faults.push((super::literal_exact::literal_diag(&msg), value.span))
                }
                Compat::Narrowing { from, to } => faults.push((
                    format!(
                        "[E_IMPLICIT_NARROWING] cannot initialise field `{field}` of `{ty}` \
                         with a value of type `{from}` -- the field is `{to}`; {why}; use an \
                         explicit `... as {to}` cast",
                        why = super::numeric_change::numeric_change_why(&from, &to)
                    ),
                    value.span,
                )),
                Compat::CoerceConflict { msg } => faults.push((msg, value.span)),
                Compat::FnDoor { msg } => faults.push((msg, value.span)),
                Compat::RecordLit { faults: inner } => faults.extend(inner),
            }
        }
        if check_missing && !fields.iter().any(|f| f.is_spread) {
            let missing = missing_fields(&schema.fields, fields);
            if !missing.is_empty() {
                faults.push((missing_field_message(ty, &missing), lit_span));
            }
        }
        faults
    }

    fn note_lock_initializers(
        &self,
        id: crate::ast::ExprId,
        fields: &[RecordLitField],
        schema: &LitSchema<'_>,
    ) {
        if !id.is_set() || self.lock_associations.is_empty() {
            return;
        }
        let protected = |field: &RecordField| {
            matches!(
                self.lock_associations.get(&field.span),
                Some(lock_isolation::FieldRole::State { .. })
            )
        };
        if !schema.fields.iter().any(protected) {
            return;
        }
        let entries = fields.iter().map(|field| {
            field.is_spread || schema.fields.iter().any(|decl| decl.name == field.name && protected(decl))
        }).collect();
        self.lock_initializers.borrow_mut().insert(id, entries);
    }

    /// Named literal door, from `f1_expr_inner`.
    pub(super) fn check_named_record_lit(
        &self,
        e: &Expr,
        path: &[String],
        fields: &[RecordLitField],
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        // D525: the literal of a record family is checked against the
        // composition of the specialization the expected type names, and this
        // door owns its completeness.
        let named = self.named_lit_schema(path, e.span);
        let (schema, owns_missing, family) = match self.family_lit_schema(path, e) {
            Some(schema) => (schema, true, true),
            None => match named {
                Some((schema, owns_missing)) => (schema, owns_missing, false),
                None => return,
            },
        };
        if e.id.is_set() {
            if let Some(decl) = path.last().filter(|name| !self.colliding_type_names.contains(*name))
                .and_then(|name| self.types_get_here(name)).filter(|decl| decl.generics.is_empty())
            {
                self.lock_concrete_records.borrow_mut().insert(e.id, decl.span);
            }
        }
        if !owns_missing || family {
            // D521: `Self { … }` and a record variant declare no defaults today;
            // the door is here so that they get them by the same rule. D525: the
            // members a family gives are the literal's own to default.
            self.record_lit_omitted_defaults(e, &schema, fields, gs, scope, errors);
        }
        self.note_lock_initializers(e.id, fields, &schema);
        for (msg, span) in self.record_lit_faults(fields, &schema, e.span, owns_missing, gs, gs, scope) {
            errors.push(Diagnostic::new(msg, span));
        }
    }

    /// D525 §2 item 5. The schema of a literal `Name { … }` where `Name` is a
    /// record family: the composition of `Name[args]` with the arguments of the
    /// type expected of the literal (`ro schema Fields[Task] = Fields {}`).
    /// `None` for any other record, and for a family with no expected
    /// arguments, which is refused: a composition needs a concrete owner.
    pub(super) fn family_lit_schema(&self, path: &[String], e: &Expr) -> Option<LitSchema<'a>> {
        let last = path.last()?;
        let td = self.type_decl_at_ref(last, e.span)?;
        if !Self::is_family(td) {
            return None;
        }
        let mut errors = Vec::new();
        let args = self.family_expected_lits.borrow().get(&e.id).cloned().unwrap_or_default();
        let found = if args.len() == td.generics.len() {
            self.family_specialization(td, &args, e.span, &mut errors)
        } else {
            errors.push(Diagnostic::new(
                format!(
                    "[E_FIELD_ITERATION_SOURCE] the literal `{}{{ … }}` names the record family `{last}`, whose \
                     composition needs a concrete owner: give the expected type its arguments, as in \
                     `ro value {last}[Owner] = {last} {{ … }}` (D525 §2 item 1).",
                    path.join(".")
                ),
                e.span,
            ));
            None
        };
        self.family_flush(errors);
        let found = found?;
        // The literal is of the specialization: the emitter reads the type of
        // an expression from the checker, and the arguments are not to be
        // inferred from members a family does not spell out.
        if e.id.is_set() {
            self.resolved_types_buf.borrow_mut().insert(
                e.id,
                ResolvedType::from_type_ref(&TypeRef::Named { path: vec![last.to_string()], generics: args, span: e.span }),
            );
        }
        Some(LitSchema {
            display: last.to_string(),
            fields: std::borrow::Cow::Owned(found.fields.clone()),
            own_generics: HashSet::new(),
            subst: HashMap::new(),
            assoc_consts: td.assoc_consts.iter().map(|c| c.name.clone()).collect(),
            spread_target: None,
        })
    }

    pub(super) fn record_lit_omitted_defaults(
        &self,
        e: &Expr,
        schema: &LitSchema<'_>,
        fields: &[RecordLitField],
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<Vec<RecordLitField>> {
        let added = self.record_omitted_defaults(
            &schema.display, &schema.fields, fields, e.id, e.span, gs, errors,
        )?;
        self.check_default_field_types(schema, &added, e.span, gs, scope, errors);
        Some(added)
    }

    /// Anonymous literal door, from `assignable_direct`: `None` when `expected`
    /// is not a record type (the caller's own rules apply), otherwise the
    /// verdict of the whole literal.
    /// Registry 221.1 #1692: the declared element types of a non-generic TUPLE type
    /// named `name` -- a named tuple's fields or a positional tuple's elements --
    /// with the name of each slot (`.0`, `.1` for a positional one). `None` for any
    /// other type, and for a generic one (its slots are the instance's).
    pub(super) fn tuple_decl_slots(&self, name: &str) -> Option<Vec<(String, TypeRef)>> {
        let td = self.types_get_here(name)?;
        if !td.generics.is_empty() {
            return None;
        }
        match &td.kind {
            TypeDeclKind::NamedTuple(fields) => Some(fields.iter().map(|f| (f.name.clone(), f.ty.clone())).collect()),
            TypeDeclKind::Newtype(TypeRef::Tuple(tys, _)) => {
                Some(tys.iter().enumerate().map(|(i, t)| (i.to_string(), t.clone())).collect())
            }
            _ => None,
        }
    }

    /// #1692: the VALUES of a tuple type's constructor `Pt(a, b)` against the declared
    /// slots -- by position, a named argument by its name. Arity, names and access are
    /// `f5_check_tuple_construct`'s; this door says only whether each value IS the
    /// slot's type (D491: a number does not change its type; D489: a literal takes it).
    pub(super) fn check_tuple_ctor_values(
        &self,
        func: &Expr,
        args: &[CallArg],
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let ExprKind::Ident(name) = &func.kind else { return };
        if scope.contains_key(name.as_str()) || args.iter().any(|a| matches!(a, CallArg::Spread(_))) {
            return;
        }
        let Some(slots) = self.tuple_decl_slots(name) else { return };
        for (i, arg) in args.iter().enumerate() {
            let slot = match arg {
                CallArg::Named { name: n, .. } => slots.iter().find(|(s, _)| s == n),
                _ => slots.get(i),
            };
            let Some((slot_name, ty)) = slot else { continue };
            let value = arg.expr();
            let shown = typeref_display(ty);
            match self.assignable(value, ty, gs, gs, scope) {
                Compat::Ok | Compat::Unknown => {}
                Compat::Bad { found } => errors.push(Diagnostic::new(
                    format!("[E7301] cannot pass value of type `{found}` as field `{slot_name}` of `{name}` of type `{shown}`"),
                    value.span,
                )),
                Compat::OutOfRange { msg } => {
                    errors.push(Diagnostic::new(super::literal_exact::literal_diag(&msg), value.span))
                }
                Compat::Narrowing { from, to } => errors.push(Diagnostic::new(
                    format!(
                        "[E_IMPLICIT_NARROWING] cannot pass value of type `{from}` as field `{slot_name}` of \
                         `{name}` of type `{to}` -- {}; use an explicit `... as {to}` cast",
                        super::numeric_change::numeric_change_why(&from, &to),
                    ),
                    value.span,
                )),
                Compat::CoerceConflict { msg } => errors.push(Diagnostic::new(msg, value.span)),
                Compat::FnDoor { msg } => errors.push(Diagnostic::new(msg, value.span)),
                Compat::RecordLit { faults } => {
                    errors.extend(faults.into_iter().map(|(m, s)| Diagnostic::new(m, s)))
                }
            }
        }
    }

    pub(super) fn anon_record_lit_compat(
        &self,
        expr: &Expr,
        fields: &[RecordLitField],
        expected: &TypeRef,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<Compat> {
        let TypeRef::Named { path, generics, span, .. } = expected.strip_modifiers() else { return None };
        let schema = self.record_schema_of_type(path.last()?, generics, *span, 0)?;
        self.note_lock_initializers(expr.id, fields, &schema);
        // D521: the defaults of the omitted fields take part in the verdict. This
        // door returns a verdict and has no sink for the walk of a default; those
        // diagnostics are kept and join the check's own at the end.
        let mut walk_errors = Vec::new();
        let added = self.record_omitted_defaults(
            &schema.display, &schema.fields, fields, expr.id, expr.span, expr_gs, &mut walk_errors,
        );
        self.default_errors.borrow_mut().extend(walk_errors);
        let mut all: Vec<RecordLitField> = fields.to_vec();
        if let Some(added) = &added {
            all.extend(added.iter().cloned());
        }
        let faults = self.record_lit_faults(&all, &schema, expr.span, true, expr_gs, exp_gs, scope);
        Some(if faults.is_empty() { Compat::Ok } else { Compat::RecordLit { faults } })
    }
}

/// A record has one member per name. The compiler did not say so: `type Pair
/// { a int, a str }` was accepted, and the literal took whichever field came
/// last (registry 221.1, the entry of this merge). A record of a family is
/// judged by the same rule where it is composed (`family_judge_result`).
pub(super) fn check_record_field_names(module: &Module, errors: &mut Vec<Diagnostic>) {
    fn judge(owner: &str, fields: &[RecordField], errors: &mut Vec<Diagnostic>) {
        for (i, f) in fields.iter().enumerate() {
            let Some(first) = fields[..i].iter().find(|o| o.name == f.name) else { continue };
            let text = format!(
                "[E_RECORD_FIELD_DUPLICATE] field `{}` of `{}` is declared twice; a record has one member \
                 per name.",
                f.name, owner
            );
            if !errors.iter().any(|d| d.message == text && d.span == first.span) {
                errors.push(Diagnostic::new(text.clone(), first.span));
            }
            errors.push(Diagnostic::new(text, f.span));
        }
    }
    let items = module.items.iter().chain(module.peer_files.iter().flat_map(|p| p.items_here.iter()));
    for item in items {
        let Item::Type(td) = item else { continue };
        match &td.kind {
            TypeDeclKind::Record(fields) => judge(&td.name, fields, errors),
            TypeDeclKind::Sum(variants) => {
                for v in variants {
                    if let crate::ast::SumVariantKind::Record(fields) = &v.kind {
                        judge(&format!("{}.{}", td.name, v.name), fields, errors);
                    }
                }
            }
            TypeDeclKind::NamedTuple(fields) => {
                for (i, f) in fields.iter().enumerate() {
                    if let Some(first) = fields[..i].iter().find(|o| o.name == f.name) {
                        errors.push(Diagnostic::new(
                            format!(
                                "[E_RECORD_FIELD_DUPLICATE] slot `{}` of `{}` is declared twice; a named tuple \
                                 has one slot per name.",
                                f.name, td.name
                            ),
                            f.span,
                        ));
                        let _ = first;
                    }
                }
            }
            _ => {}
        }
    }
}

/// D521. A field with a default comes after every field without one, as D482
/// requires of a function parameter and of a named tuple field. The span is
/// the required field's own.
pub(super) fn check_record_default_order(module: &Module, errors: &mut Vec<Diagnostic>) {
    let mut seen = HashSet::new();
    let items = module.items.iter().chain(module.peer_files.iter().flat_map(|p| p.items_here.iter()));
    for item in items {
        let Item::Type(td) = item else { continue };
        let TypeDeclKind::Record(fields) = &td.kind else { continue };
        let mut defaulted = false;
        for field in fields {
            if field.is_embed {
                continue;
            }
            match &field.default {
                Some(_) => defaulted = true,
                None if defaulted => {
                    if seen.insert(field.span) {
                        errors.push(Diagnostic::new(format!(
                            "[E_RECORD_FIELD_DEFAULT_BEFORE_REQUIRED] field `{}` of `{}` has no \
                             default and comes after a field with one. Fields with defaults \
                             come after fields without them (D521, as D482).",
                            field.name, td.name,
                        ), field.span));
                    }
                }
                None => {}
            }
        }
    }
}

/// D521. The declared defaults a literal omits, in declaration order. `None`
/// when the literal has a spread (the donor supplies every field) or omits no
/// defaulted field.
pub(in crate::types) fn omitted_defaults<'f>(
    decl_fields: &'f [RecordField],
    fields: &[RecordLitField],
) -> Option<Vec<&'f RecordField>> {
    if fields.iter().any(|f| f.is_spread) {
        return None;
    }
    let omitted: Vec<&RecordField> = decl_fields
        .iter()
        .filter(|d| d.default.is_some() && !fields.iter().any(|f| f.name == d.name))
        .collect();
    (!omitted.is_empty()).then_some(omitted)
}

/// D521. The missing-field diagnostic names only fields without a default.
pub(super) fn missing_fields<'f>(
    decl_fields: &'f [RecordField],
    fields: &[RecordLitField],
) -> Vec<&'f str> {
    decl_fields
        .iter()
        .filter(|d| !d.is_embed && d.default.is_none())
        .filter(|d| !fields.iter().any(|f| f.name == d.name))
        .map(|d| d.name.as_str())
        .collect()
}

impl<'a> TypeCheckCtx<'a> {
    /// D512 as amended by D521. `Name {}` that the parser kept as the call
    /// `Name() {}` with an empty block. A record type `Name` in view wins: the
    /// expression is checked, and later lowered, as the literal `Name { … }`
    /// without explicit fields. Anything else stays the call.
    pub(super) fn empty_brace_record_view(&self, e: &Expr) -> Option<Expr> {
        let ExprKind::Call { func, args, trailing } = &e.kind else { return None };
        if !args.is_empty() || !e.id.is_set() {
            return None;
        }
        // The parser keeps an empty trailing block in either spelling.
        let empty_block = match trailing {
            Some(crate::ast::Trailing::Block(block)) => {
                block.stmts.is_empty() && block.trailing.is_none()
            }
            Some(crate::ast::Trailing::LegacyBlockWithParams(legacy)) => {
                legacy.params.is_empty()
                    && legacy.body.stmts.is_empty()
                    && legacy.body.trailing.is_none()
            }
            _ => false,
        };
        if !empty_block {
            return None;
        }
        let ExprKind::Ident(name) = &func.kind else { return None };
        // Only the spelling without parentheses is a candidate. The parser
        // gives that callee the span of the whole call, braces included; the
        // callee of `Name() {}` is the name alone, and explicit parentheses
        // always name the function (D512 as amended by D521).
        if func.span != e.span {
            return None;
        }
        let td = self.type_decl_at_ref(name, e.span)?;
        let TypeDeclKind::Record(_) = &td.kind else { return None };
        if td.attrs.iter().any(|a| matches!(a, TypeAttr::FromFields)) {
            return None;
        }
        self.empty_record_lits_buf.borrow_mut().insert(e.id, vec![name.clone()]);
        Some(Expr {
            kind: ExprKind::RecordLit {
                type_name: Some(vec![name.clone()]),
                fields: Vec::new(),
                inferred_map_v: None,
                inferred_target_type: None,
            },
            span: e.span,
            id: e.id,
            debug_only: e.debug_only,
        })
    }

    /// D521. Check the defaults a literal omits and remember them for the
    /// lowering that appends them to the literal
    /// (`number_exprs::add_record_lit_defaults`). Each default is walked once,
    /// where the value is constructed: its effects are required there. Its
    /// names were resolved at the declaration, which gave the default the ids
    /// the copy carries. The same default met twice along one chain of
    /// substitutions is a cycle.
    pub(super) fn record_omitted_defaults(
        &self,
        type_display: &str,
        decl_fields: &[RecordField],
        fields: &[RecordLitField],
        lit_id: crate::ast::ExprId,
        lit_span: Span,
        gs: &GenericScope,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<Vec<RecordLitField>> {
        if !lit_id.is_set() {
            return None;
        }
        let omitted = omitted_defaults(decl_fields, fields)?;
        let mut added = Vec::new();
        for decl in omitted {
            let Some(value) = &decl.default else { continue };
            let key = (type_display.to_string(), decl.name.clone());
            {
                let mut stack = self.default_stack.borrow_mut();
                if let Some(at) = stack.iter().position(|k| k == &key) {
                    let mut chain: Vec<String> =
                        stack[at..].iter().map(|(t, f)| format!("{t}.{f}")).collect();
                    chain.push(format!("{type_display}.{}", decl.name));
                    errors.push(Diagnostic::new(format!(
                        "[E_RECORD_FIELD_DEFAULT_CYCLE] the default of `{type_display}.{}` is \
                         expanded again along one chain of constructions: {}. Give some field \
                         of the inner value explicitly to end the chain (D521).",
                        decl.name,
                        chain.join(" -> "),
                    ), value.span));
                    continue;
                }
                stack.push(key);
            }
            if self.defaults_checked.borrow_mut().insert((lit_id, decl.name.clone(), value.span)) {
                // Names of a default resolve in the module of its declaration,
                // never in the constructing function; that check ran there
                // (`check_declared_record_defaults`). The site keeps the cycle.
                let mut sink = Vec::new();
                self.walk_expr(value, gs, &mut sink);
                errors.extend(sink.into_iter().filter(|d|
                    d.message.starts_with("[E_RECORD_FIELD_DEFAULT_CYCLE]")));
            }
            self.default_stack.borrow_mut().pop();
            added.push(RecordLitField {
                name: decl.name.clone(),
                value: Some((**value).clone()),
                is_spread: false,
                at_shorthand: false,
                span: lit_span,
            });
        }
        if added.is_empty() {
            return None;
        }
        self.record_lit_defaults_buf
            .borrow_mut()
            .entry(lit_id)
            .or_insert_with(|| added.clone());
        Some(added)
    }

    /// D521. Every declared default is checked once, where it is declared:
    /// in the scope of its module, with no local name of a constructor in
    /// view. Its names must resolve there, and it initializes its own field
    /// (`E7301`). A literal that omits it repeats nothing of this.
    pub(super) fn check_declared_record_defaults(
        &self,
        module: &Module,
        errors: &mut Vec<Diagnostic>,
    ) {
        let items = module.items.iter()
            .chain(module.peer_files.iter().flat_map(|p| p.items_here.iter()));
        for item in items {
            let Item::Type(td) = item else { continue };
            let TypeDeclKind::Record(fields) = &td.kind else { continue };
            let mut added: Vec<RecordLitField> = Vec::new();
            for field in fields {
                let Some(value) = &field.default else { continue };
                added.push(RecordLitField {
                    name: field.name.clone(),
                    value: Some((**value).clone()),
                    is_spread: false,
                    at_shorthand: false,
                    span: field.span,
                });
            }
            if added.is_empty() {
                continue;
            }
            let gs = GenericScope::default();
            let scope = HashMap::new();
            // The module is checked more than once in one run; each default
            // is judged once.
            let fresh = added.iter().all(|f| {
                self.defaults_checked.borrow_mut().insert((
                    crate::ast::ExprId::UNSET, f.name.clone(), f.span,
                ))
            });
            if !fresh {
                continue;
            }
            let lit = Expr {
                kind: ExprKind::RecordLit {
                    type_name: Some(vec![td.name.clone()]),
                    fields: added.clone(),
                    inferred_map_v: None,
                    inferred_target_type: None,
                },
                span: td.span,
                id: crate::ast::ExprId::UNSET,
                debug_only: false,
            };
            let schema_subst = self
                .named_lit_schema(&[td.name.clone()], td.span)
                .map(|(s, _)| s.subst.clone())
                .unwrap_or_default();
            if let Some((schema, _)) = self.named_lit_schema(&[td.name.clone()], td.span) {
                self.check_default_field_types(&schema, &added, lit.span, &gs, &scope, errors);
            }
            // A default is an explicit value of its field, judged as one.
            for field in fields {
                let Some(value) = &field.default else { continue };
                let declared = subst_typeref(&field.ty, &schema_subst);
                self.check_default_value(value, &declared, &gs, &scope, errors);
            }
        }
    }

    /// D521. A declared default is an explicit value of its field and takes
    /// the checks of one, whether or not a construction reads it: the two
    /// walks a value in a function body takes — the construction site
    /// (`walk_expr`: completeness, access) and the typing with the field's
    /// type expected. Every record literal in it is judged where it stands.
    /// A fault both walks name is reported once.
    pub(super) fn check_default_value(
        &self,
        value: &Expr,
        declared: &TypeRef,
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let mut found = Vec::new();
        self.walk_expr(value, gs, &mut found);
        let mut scope = scope.clone();
        self.f1_expr_expected(value, gs, &mut scope, &mut found, Some(declared));
        for d in found {
            if !errors.iter().any(|seen| seen.message == d.message && seen.span == d.span) {
                errors.push(d);
            }
        }
    }

    /// D521. A default initializes its own field: the ordinary field door
    /// (`E7301`), judged with the type arguments the construction knows.
    pub(super) fn check_default_field_types(
        &self,
        schema: &LitSchema<'_>,
        added: &[RecordLitField],
        lit_span: Span,
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        for (msg, span) in self.record_lit_faults(added, schema, lit_span, false, gs, gs, scope) {
            errors.push(Diagnostic::new(msg, span));
        }
    }
}
