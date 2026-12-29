//! D525: a record family -- a named record whose body has a static iteration
//! `for v in Src { … }` -- and the composition of one of its specializations.
//!
//! The composition is asked for where a concrete instance is used: a literal,
//! a member read, a field of that type. `family_specialization` walks the
//! members of the family in the order of the source and gives the record the
//! instance is: the ordinary fields with the arguments substituted and, where
//! an iteration stands, zero or one member per accessible field of the source.
//! The source is resolved in the module of the family, and its fields are
//! read through the privacy of that module, never of the one that uses the
//! result.
//!
//! One question, one answer: a composition is cached by the declaration of
//! the family and its arguments, so a second use of `Fields[Task]` in the same
//! check -- from any file -- is the same record. A request that comes back
//! while it is being answered is a cycle.
//!
//! What an emit reads from its field is the descriptor: `v.name`, `v.type`,
//! `v.serde.*` and the attributes of D520 §4. The wire name comes from the
//! `resolve_fields` of the serializer; an attribute value is the one
//! `check_declared_attributes` judged -- merged by D520 §3, each default
//! computed in the module that declares it.

pub(crate) mod traversal;
use super::attr_decls::attr_name_of;
use std::rc::Rc;
use super::*;
use crate::ast::{ExprKind, FieldEmit, FieldEmitMode, FieldIteration, FieldProjection, RecordField, TypeDeclKind, TypeRef};
use crate::const_fn_eval::ConstValue;

/// The record one specialization is.
pub(super) struct Specialization {
    pub(super) fields: Vec<RecordField>,
}

/// An instance as its arguments are written, for a diagnostic.
pub(super) fn instance_display(base: &str, args: &[TypeRef]) -> String {
    fn of(t: &TypeRef) -> String {
        match t.strip_modifiers() {
            TypeRef::Named { path, generics, .. } => {
                let name = path.last().map(String::as_str).unwrap_or("");
                if generics.is_empty() {
                    name.to_string()
                } else {
                    format!("{name}[{}]", generics.iter().map(of).collect::<Vec<_>>().join(", "))
                }
            }
            TypeRef::Array(inner, _) => format!("[]{}", of(inner)),
            TypeRef::FixedArray(_, inner, _) => format!("[N]{}", of(inner)),
            TypeRef::Tuple(items, _) => format!("({})", items.iter().map(of).collect::<Vec<_>>().join(", ")),
            TypeRef::Pointer(inner, _) => format!("*{}", of(inner)),
            other => typeref_display(other),
        }
    }
    if args.is_empty() {
        base.to_string()
    } else {
        format!("{base}[{}]", args.iter().map(of).collect::<Vec<_>>().join(", "))
    }
}

/// The field a descriptor stands for, with the arguments of its owner in place.
struct Described {
    target: &'static str,
    var: String,
    var_span: Span,
    field: RecordField,
    /// The wire name by the `resolve_fields` of the serializer; `None` when
    /// the source has no wire contract.
    wire: Option<String>,
    /// The parameters of the family and their arguments.
    subst: HashMap<String, TypeRef>,
}

/// One attribute value: the fields of the attribute's record, each computed.
pub(super) type AttrRecord = Vec<(String, ConstValue)>;

/// An attribute as the module of a family sees it.
#[derive(Clone)]
struct SeenAttr<'a> {
    decl: &'a TypeDecl,
    /// The name the type is reached under: the literal of a value.
    visible: String,
    repeatable: bool,
    targets: Vec<&'static str>,
}

/// The source of an iteration, resolved in the module of the family.
struct Source<'a> {
    decl: &'a TypeDecl,
    args: Vec<TypeRef>,
}

impl<'a> TypeCheckCtx<'a> {
    /// D525 §1: a record with a static iteration among its members.
    pub(super) fn is_family(td: &TypeDecl) -> bool {
        matches!(&td.kind, TypeDeclKind::Record(_)) && !td.iterations.is_empty()
    }

    /// The record `td[args]` is. `None` when the composition failed; the
    /// error is in `errors`, once: the failure is cached with the key.
    pub(super) fn family_specialization(
        &self,
        td: &'a TypeDecl,
        args: &[TypeRef],
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<Rc<Specialization>> {
        let key = self.instance_key(&td.name, args);
        let entry = (td.span, key.clone());
        if let Some(hit) = self.family_cache.borrow().get(&entry) {
            return hit.clone();
        }
        if let Some(from) = self.family_active.borrow().iter().position(|e| e.0 == entry.0 && e.1 == entry.1) {
            // §6: the place that closes the cycle, and the stack of the
            // specializations that led to it.
            let mut d = Diagnostic::new(format!(
                "[E_FIELD_SPECIALIZATION_CYCLE] the composition of `{key}` is asked for again before the \
                 first request is answered: a family cannot be built from its own specialization (D525)."
            ), at);
            let active = self.family_active.borrow().clone();
            for (_, k, s) in active.iter().skip(from) {
                d = d.with_note_at(format!("`{k}` is specialized here"), *s);
            }
            errors.push(d);
            return None;
        }
        self.family_active.borrow_mut().push((td.span, key, at));
        let found = self.family_expand(td, args, at, errors).map(|fields| Rc::new(Specialization { fields }));
        self.family_active.borrow_mut().pop();
        self.family_cache.borrow_mut().insert(entry, found.clone());
        found
    }

    /// §2 items 2–4: the members in the order of the source.
    fn family_expand(
        &self,
        td: &'a TypeDecl,
        args: &[TypeRef],
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<Vec<RecordField>> {
        let _file = self.enter_file(td.span.file_id);
        // The module of the family decides what a module-private field is.
        let here = self.file_modules.borrow().get(&td.span.file_id).cloned().unwrap_or_default();
        let saved_module = std::mem::replace(&mut *self.current_module.borrow_mut(), here);
        let subst: HashMap<String, TypeRef> =
            td.generics.iter().map(|g| g.name.clone()).zip(args.iter().cloned()).collect();
        let TypeDeclKind::Record(own) = &td.kind else { return None };
        let mut out: Vec<RecordField> = Vec::new();
        let mut broken = false;
        // The members the projections give, by position in the result: a name
        // they share with another member is theirs to answer for (§6).
        let mut projected: HashSet<usize> = HashSet::new();
        for i in 0..=own.len() {
            for it in td.iterations.iter().filter(|it| it.before == i) {
                let source = subst_typeref(&it.source, &subst);
                let source_at = it.source.span();
                match self.family_source(&source, td, source_at, at, errors) {
                    None => broken = true,
                    Some(found) => {
                        let Source { decl, args } = found;
                        for field in self.family_source_fields(decl, &args, &source, source_at, errors) {
                            let wire = self.family_wire(decl, it, errors).and_then(|rows| {
                                rows.into_iter().find(|(name, _, _)| *name == field.name).map(|(_, _, wire)| wire)
                            });
                            let mut described = Described {
                                target: "field",
                                var: it.var.clone(),
                                var_span: it.var_span,
                                field,
                                wire,
                                subst: subst.clone(),
                            };
                            let mut path = None;
                            let before = out.len();
                            self.family_project(&it.body, &mut described, &mut out, true, &mut path, at, errors);
                            projected.extend(before..out.len());
                        }
                    }
                }
            }
            if let Some(f) = own.get(i) {
                let mut f = f.clone();
                f.ty = subst_typeref(&f.ty, &subst);
                out.push(f);
            }
        }
        *self.current_module.borrow_mut() = saved_module;
        if broken {
            return None;
        }
        self.family_judge_result(td, &out, &projected, at, errors);
        Some(out)
    }

    /// §5: the wire names of the fields of the source, from the one
    /// calculation the serializer reads. A refusal is reported where the
    /// iteration stands.
    fn family_wire(&self, decl: &TypeDecl, it: &FieldIteration, errors: &mut Vec<Diagnostic>) -> Option<Vec<(String, bool, String)>> {
        match crate::protocols::auto_derive::field_wire_view(decl) {
            Ok(rows) => Some(rows),
            Err(why) => {
                self.family_push(Diagnostic::new(why, it.span), errors);
                None
            }
        }
    }

    /// §2 item 2: the fields an iteration enumerates -- those of the source
    /// with its arguments in place, a family for a source being its own
    /// composition by the same door. A field the module of the family may not
    /// read is not listed, and nothing about it is said.
    fn family_source_fields(
        &self,
        decl: &'a TypeDecl,
        args: &[TypeRef],
        source: &TypeRef,
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) -> Vec<RecordField> {
        if Self::is_family(decl) {
            return match self.family_specialization(decl, args, at, errors) {
                Some(found) => found.fields.clone(),
                None => Vec::new(),
            };
        }
        let TypeDeclKind::Record(fields) = &decl.kind else { return Vec::new() };
        let subst: HashMap<String, TypeRef> =
            decl.generics.iter().map(|g| g.name.clone()).zip(args.iter().cloned()).collect();
        let _ = source;
        fields
            .iter()
            .filter(|f| !f.embed_anonymous && self.family_reads(f, decl, at))
            .map(|f| {
                let mut f = f.clone();
                f.ty = subst_typeref(&f.ty, &subst);
                f
            })
            .collect()
    }

    /// §2 item 2: may the module of the family read this field of `owner`.
    /// `at` stands in the file of the family.
    fn family_reads(&self, f: &RecordField, owner: &TypeDecl, at: Span) -> bool {
        if !f.priv_field {
            return true;
        }
        if f.priv_module_field {
            return self.module_priv_access_allowed(&owner.name, at);
        }
        // `priv` and `priv(type)`: the methods of the owner and the types it
        // names in `#visible_to`. A family is neither.
        self.priv_field_access_allowed(&owner.name, &f.visible_to)
    }

    /// §2 item 1: the record an iteration runs over, resolved in the module
    /// of the family. `None` when it is not a named record or is still open.
    fn family_source(
        &self,
        source: &TypeRef,
        family: &TypeDecl,
        there: Span,
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<Source<'a>> {
        let TypeRef::Named { path, generics, span } = source.strip_modifiers() else {
            return self.family_refuse_source(there, at, "is not a named record", errors);
        };
        // §2 item 1: an import alias keeps the identity of the type.
        let written = path.last()?.as_str();
        let name = match self.import_alias_refs.get(span).filter(|r| r.alias == written) {
            Some(alias) => alias.name.as_str(),
            None => written,
        };
        // D514: a type parameter is one capital letter. One that still stands
        // here has no argument: the composition is asked for without an owner.
        if is_open(name) {
            return self.family_refuse_source(there, at, &format!("is the open type parameter `{name}`"), errors);
        }
        if let Some(open) = generics.iter().find_map(|g| match g.strip_modifiers() {
            TypeRef::Named { path, .. } => path.last().filter(|n| is_open(n)),
            _ => None,
        }) {
            return self.family_refuse_source(there, at, &format!("has the open type parameter `{open}` among its arguments"), errors);
        }
        let here = family.span.file_id;
        // A written name resolves where it is written. An alias stands for one
        // of several types of one name (`Point` of two modules); which one is
        // known only to the file that imports it, not to the module of the
        // family.
        let Some(decl) = self
            .family_decl_at(written, *span)
            .or_else(|| self.types_get_for_file(name, here))
            .or_else(|| path.first().and_then(|first| self.types_get_for_file(first, here)))
        else {
            return self.family_refuse_source(there, at, &format!("names `{name}`, which is not a type the module of the family sees"), errors);
        };
        // An alias declared as a type keeps it too.
        let decl = match &decl.kind {
            TypeDeclKind::Alias(inner) if decl.generics.is_empty() => {
                return self.family_source(inner.strip_modifiers(), family, there, at, errors);
            }
            _ => decl,
        };
        if !Self::is_family(decl) && !matches!(decl.kind, TypeDeclKind::Record(_)) {
            let kind = match &decl.kind {
                TypeDeclKind::Sum(_) => "is a sum",
                TypeDeclKind::Newtype(_) => "is a newtype",
                TypeDeclKind::NamedTuple(_) => "is a named tuple",
                TypeDeclKind::TypeSet(_) => "is a set of types",
                TypeDeclKind::Opaque => "is an opaque type",
                _ => "is not a record",
            };
            return self.family_refuse_source(there, at, kind, errors);
        }
        if decl.generics.len() != generics.len() {
            // The arity of the reference is judged where the reference stands.
            return self.family_refuse_source(there, at, "does not name a complete specialization", errors);
        }
        Some(Source { decl, args: generics.clone() })
    }

    fn family_refuse_source(
        &self,
        there: Span,
        at: Span,
        why: &str,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<Source<'a>> {
        let text = format!("[E_FIELD_ITERATION_SOURCE] the source of a static field iteration {why} (D525 §2).");
        // §6: a fault that depends on the substitution names the place of
        // the specialization too.
        let d = if there.file_id == at.file_id && there.start == at.start {
            Diagnostic::new(text, there)
        } else {
            Diagnostic::new(text, there).with_note_at("the specialization that asks for the composition", at)
        };
        self.family_push(d, errors);
        None
    }

    /// The members the projections give for one field. `live` is false for a
    /// branch that is not chosen and for a condition that has no value: its
    /// syntax is judged, its reads are not computed. `path` is the first
    /// member this field already gave on the path being walked.
    fn family_project(
        &self,
        body: &[FieldProjection],
        d: &mut Described,
        out: &mut Vec<RecordField>,
        live: bool,
        path: &mut Option<Span>,
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        for p in body {
            match p {
                FieldProjection::Cond(c) => {
                    let mut then_path = None;
                    let mut else_path = None;
                    if !live {
                        self.family_project(&c.then, d, out, false, &mut then_path, at, errors);
                        self.family_project(&c.els, d, out, false, &mut else_path, at, errors);
                        continue;
                    }
                    match self.family_condition(&c.cond, d, at, errors) {
                        Some(true) => {
                            self.family_project(&c.then, d, out, true, &mut then_path, at, errors);
                            self.family_project(&c.els, d, out, false, &mut else_path, at, errors);
                        }
                        Some(false) => {
                            self.family_project(&c.then, d, out, false, &mut then_path, at, errors);
                            self.family_project(&c.els, d, out, true, &mut else_path, at, errors);
                        }
                        None => {
                            self.family_project(&c.then, d, out, false, &mut then_path, at, errors);
                            self.family_project(&c.els, d, out, false, &mut else_path, at, errors);
                        }
                    }
                    // A member given in the chosen branch is this field's member on the path.
                    if then_path.is_some() || else_path.is_some() {
                        *path = then_path.or(else_path);
                    }
                }
                FieldProjection::Emit(e) => self.family_emit(e, d, out, live, path, at, errors),
            }
        }
    }

    /// §2 item 3: the condition of a branch, as a pure static `bool`.
    fn family_condition(&self, cond: &Expr, d: &mut Described, at: Span, errors: &mut Vec<Diagnostic>) -> Option<bool> {
        let Some(expr) = self.family_subst_expr(cond, d, true, errors) else {
            return None;
        };
        let mut evaluator = self.family_evaluator(at.file_id);
        match evaluator.eval(&expr) {
            Ok(ConstValue::Bool(b)) => Some(b),
            Ok(_) | Err(_) => {
                self.family_push(
                    Diagnostic::new(
                        "[E_FIELD_PROJECTION_CONDITION] the condition of a projected member is not a pure static \
                         `bool`: it is computed where the type is specialized, by the rules of `const fn` and \
                         without effects (D525)."
                            .to_string(),
                        cond.span,
                    ),
                    errors,
                );
                None
            }
        }
    }

    /// §2 item 4: one member for the field the descriptor stands for.
    fn family_emit(
        &self,
        e: &FieldEmit,
        d: &mut Described,
        out: &mut Vec<RecordField>,
        live: bool,
        path: &mut Option<Span>,
        _at: Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        // The binder names the member: it is the variable of the iteration.
        if e.name != d.var {
            self.family_push(
                Diagnostic::new(
                    format!(
                        "[E_FIELD_PROJECTION_BINDER] the name of a projected member is the variable of the \
                         iteration: `{}` is not `{}` (D525 §2 item 4).",
                        e.name, d.var
                    ),
                    e.name_span,
                )
                .with_note_at("the variable of the iteration, declared here", d.var_span),
                errors,
            );
            return;
        }
        // §6: one source field gives zero or one member on a chosen path.
        if let Some(first) = path.replace(e.span) {
            self.family_push(
                Diagnostic::new(
                    format!(
                        "[E_FIELD_PROJECTION_MULTIPLE] the field `{}` gives a second member on one chosen path; \
                         one source field gives zero or one member (D525 §6).",
                        d.field.name
                    ),
                    e.span,
                )
                .with_note_at("the first member it gives", first),
                errors,
            );
            return;
        }
        let ty = match &e.ty {
            Some(t) => match self.family_type(t, d, e.span, errors) {
                Some(t) => t,
                None => return,
            },
            None => d.field.ty.clone(),
        };
        let unchanged = e.ty.is_none() || same_type(&ty, &d.field.ty);
        let (readonly, mutable) = match e.mode {
            FieldEmitMode::Carry => (d.field.readonly, d.field.mutable),
            FieldEmitMode::SetReadonly => (true, d.field.mutable),
            FieldEmitMode::SetMutable => (d.field.readonly, true),
            FieldEmitMode::ClearReadonly => (false, d.field.mutable),
            FieldEmitMode::ClearMutable => (d.field.readonly, false),
        };
        // The default of the source travels only with an unchanged type and
        // no value of the member's own.
        let value = match &e.value {
            Some(v) => match self.family_subst_expr(v, d, live, errors) {
                Some(v) => Some(Box::new(v)),
                None => return,
            },
            None if unchanged => d.field.default.clone(),
            None => None,
        };
        if !live {
            return;
        }
        if let Some(v) = &value {
            self.family_check_value(v, &ty, d, errors);
        }
        out.push(RecordField {
            name: d.field.name.clone(),
            ty,
            span: e.span,
            readonly,
            mutable,
            // A member cannot be more public than the field it is made of.
            priv_field: d.field.priv_field,
            priv_module_field: d.field.priv_module_field,
            visible_to: d.field.visible_to.clone(),
            default: value,
            ..Default::default()
        });
    }

    /// A type written in an emit: the arguments of the family in place of
    /// its parameters, and the type of the field where `v.type` stands.
    fn family_type(&self, written: &TypeRef, d: &Described, at: Span, errors: &mut Vec<Diagnostic>) -> Option<TypeRef> {
        let subst = subst_typeref(written, &d.subst);
        if !self.family_judge_descriptor_type(&subst, &d.var, errors) {
            return None;
        }
        let open = matches!(d.field.ty.strip_modifiers(), TypeRef::Named { path, .. } if path.last().is_some_and(|n| is_open(n)));
        if open && mentions(&subst, &d.var) {
            self.family_push(
                Diagnostic::new(
                    format!(
                        "[E_FIELD_ITERATION_SOURCE] `{}.type` is the type of the field, and its owner is not \
                         concrete here: a projected type needs one (D525 §2 item 1).",
                        d.var
                    ),
                    at,
                ),
                errors,
            );
            return None;
        }
        Some(replace_descriptor(&subst, &d.var, &d.field.ty))
    }

    /// §2 item 3, the whole class: in a type the descriptor is read as
    /// `v.type` and as nothing else -- not `v.name`, not `v.serde.skip`, not
    /// with arguments of its own -- wherever the type nests it.
    fn family_judge_descriptor_type(&self, t: &TypeRef, var: &str, errors: &mut Vec<Diagnostic>) -> bool {
        let mut whole = true;
        match t.strip_modifiers() {
            TypeRef::Named { path, generics, span } => {
                // `v.name`, `v.serde.skip`: any path that starts with the
                // descriptor is a read of it.
                if path.len() >= 2 && path[0] == *var {
                    whole = false;
                    let why = if path[1] != "type" {
                        format!(
                            "[E_FIELD_DESCRIPTOR_SCOPE] `{}` in a type: of the descriptor only `{var}.type` is a \
                             type (D525 §2 item 3); a read of it is a value.",
                            path.join(".")
                        )
                    } else if !generics.is_empty() {
                        format!("[E_FIELD_DESCRIPTOR_SCOPE] `{var}.type` is the type of the field as it is declared; it takes no type arguments (D525 §2 item 3).")
                    } else {
                        return true;
                    };
                    self.family_push(Diagnostic::new(why, *span), errors);
                } else {
                    for g in generics {
                        whole &= self.family_judge_descriptor_type(g, var, errors);
                    }
                }
            }
            TypeRef::Array(inner, _) | TypeRef::Pointer(inner, _) | TypeRef::Readonly(inner, _) | TypeRef::Mut(inner, _) => {
                whole &= self.family_judge_descriptor_type(inner, var, errors);
            }
            TypeRef::FixedArray(_, inner, _) => whole &= self.family_judge_descriptor_type(inner, var, errors),
            TypeRef::Tuple(items, _) => {
                for item in items {
                    whole &= self.family_judge_descriptor_type(item, var, errors);
                }
            }
            TypeRef::Func { params, return_type, .. } => {
                for param in params {
                    whole &= self.family_judge_descriptor_type(param, var, errors);
                }
                if let Some(ret) = return_type {
                    whole &= self.family_judge_descriptor_type(ret, var, errors);
                }
            }
            _ => {}
        }
        whole
    }

    /// §2 item 5: the value of a member is judged with the type of its field.
    fn family_check_value(&self, value: &Expr, ty: &TypeRef, d: &Described, errors: &mut Vec<Diagnostic>) {
        let _file = self.enter_file(d.var_span.file_id);
        let scope = HashMap::new();
        let gs = GenericScope::default();
        if self.infer_expr_type(value, &scope).is_some() {
            if let Compat::Bad { found } = self.assignable(value, ty, &gs, &gs, &scope) {
                self.family_push(
                    Diagnostic::new(
                        format!(
                            "[E7301] cannot initialise the projected member `{}` declared as `{}` with a value \
                             of type `{}`",
                            d.field.name,
                            typeref_display(ty),
                            found
                        ),
                        value.span,
                    ),
                    errors,
                );
                return;
            }
        }
        let mut found = Vec::new();
        self.check_default_value(value, ty, &gs, &scope, &mut found);
        for fault in found {
            self.family_push(fault, errors);
        }
    }

    /// The record a specialization is, judged as any record is (§2 item 5):
    /// no name given twice where a projection is involved (§6), and a member
    /// without a default does not follow one with a default (D521).
    fn family_judge_result(
        &self,
        td: &TypeDecl,
        fields: &[RecordField],
        projected: &HashSet<usize>,
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) {
        // §6: a projected member gives no second name. A name two members
        // share is refused when at least one of them is projected, on the
        // conflicting member, with the position of the first in the message.
        // Two ordinary members are the business of records at large (№2667).
        for (i, f) in fields.iter().enumerate() {
            if f.is_embed {
                continue;
            }
            let Some((first_at, first)) = fields[..i].iter().enumerate().rev().find(|(_, o)| o.name == f.name && !o.is_embed) else { continue };
            if !projected.contains(&first_at) && !projected.contains(&i) {
                continue;
            }
            self.family_push(
                Diagnostic::new(
                    format!(
                        "[E_FIELD_PROJECTION_MULTIPLE] the projected member `{}` of `{}` shares its name with the \
                         member noted below; a composition has one member per name (D525 §6).",
                        f.name,
                        td.name
                    ),
                    f.span,
                )
                .with_note_at("the member it shares the name with", first.span),
                errors,
            );
        }
        let mut defaulted = false;
        for f in fields {
            if f.is_embed {
                continue;
            }
            match &f.default {
                Some(_) => defaulted = true,
                None if defaulted => {
                    self.family_push(
                        Diagnostic::new(
                            format!(
                                "[E_RECORD_FIELD_DEFAULT_BEFORE_REQUIRED] field `{}` of `{}` has no default and \
                                 comes after a field with one. Fields with defaults come after fields without \
                                 them (D521, as D482).",
                                f.name, td.name
                            ),
                            f.span,
                        )
                        .with_note_at("the specialization that makes this record", at),
                        errors,
                    );
                }
                None => {}
            }
        }
    }

    /// D525 §2 item 1. A family declared without type parameters has one
    /// composition, known where it is declared; its faults are reported
    /// there. A family with parameters is composed where an instance is
    /// used: every type the unit writes with concrete arguments -- a field, a
    /// parameter, a result, a binding, a cast, a test -- asks for it here, so
    /// the fault stands in the source, where the type is. Then the faults of
    /// the compositions asked for along the check join it.
    pub(super) fn check_families(&self, module: &Module, errors: &mut Vec<Diagnostic>) {
        let here = module.span.file_id;
        let own = module
            .items
            .iter()
            .chain(module.peer_files.iter().filter(|p| p.file_id != here).flat_map(|p| p.items_here.iter()));
        let mut seen: HashSet<Span> = HashSet::new();
        for item in own {
            let Item::Type(td) = item else { continue };
            if !Self::is_family(td) || !td.generics.is_empty() || !seen.insert(td.span) {
                continue;
            }
            let Some(decl) = self.type_decl_at_ref(&td.name, td.span) else { continue };
            let mut faults = Vec::new();
            self.family_specialization(decl, &[], td.span, &mut faults);
            self.family_flush(faults);
        }
        let mut walker = Walker { list: Vec::new(), seen: HashSet::new() };
        let items = module.items.iter().chain(module.peer_files.iter().flat_map(|p| p.items_here.iter()));
        for item in items {
            walker.item(item);
        }
        let mut faults = Vec::new();
        for written in &walker.list {
            self.family_written(written, &mut faults);
        }
        self.family_flush(faults);
        let deferred = std::mem::take(&mut *self.family_deferred.borrow_mut());
        errors.extend(deferred);
    }

    /// A type the unit writes: a family with complete, concrete arguments is
    /// asked for its composition. A name that is no family, or an argument
    /// still open, is left to the place that reads a member or builds a value.
    fn family_written(&self, written: &TypeRef, errors: &mut Vec<Diagnostic>) {
        let _file = self.enter_file(written.span().file_id);
        let TypeRef::Named { path, generics, span } = written.strip_modifiers() else { return };
        let Some(name) = path.last() else { return };
        if generics.is_empty() || path.len() != 1 {
            return;
        }
        let Some(td) = self.type_decl_at_ref(name, *span) else { return };
        if !Self::is_family(td) || generics.len() != td.generics.len() {
            return;
        }
        // §2 item 1: an argument that is still a type parameter defers the
        // composition to the place that needs a value.
        if generics.iter().any(|g| mentions_open(g)) {
            return;
        }
        self.family_specialization(td, generics, *span, errors);
    }

    /// §2 item 5: a member read on a specialization of a record family. True
    /// when the receiver is a family: the read is judged here, against its
    /// composition, with the privacy of the place the read stands in.
    pub(super) fn family_member(
        &self,
        tname: &str,
        args: &[TypeRef],
        written_at: Span,
        at: Span,
        name: &str,
        member_id: crate::ast::ExprId,
        errors: &mut Vec<Diagnostic>,
    ) -> bool {
        let _file = self.enter_file(written_at.file_id);
        let Some(td) = self.type_decl_at_ref(tname, written_at) else { return false };
        if !Self::is_family(td) {
            return false;
        }
        let mut faults = Vec::new();
        if args.len() != td.generics.len() {
            faults.push(Diagnostic::new(
                format!(
                    "[E_FIELD_ITERATION_SOURCE] `{tname}` is a record family and `{}` names no complete \
                     specialization: a member is read from a composition, which needs a concrete owner (D525 §2 item 1).",
                    if args.is_empty() { tname.to_string() } else { instance_display(tname, args) }
                ),
                at,
            ));
            errors.extend(faults);
            return true;
        }
        let found = self.family_specialization(td, args, at, &mut faults);
        errors.extend(faults);
        let Some(found) = found else { return true };
        let Some(field) = found.fields.iter().find(|f| f.name == name) else {
            errors.push(Diagnostic::new(
                format!(
                    "[E7320] no field or method `{name}` on type `{}`; its members are: {}",
                    instance_display(tname, args),
                    found.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")
                ),
                at,
            ));
            return true;
        };
        // The member has the privacy of the field it is made of.
        let readable = !field.priv_field
            || (field.priv_module_field && self.module_priv_access_allowed(tname, at))
            || (!field.priv_module_field && self.priv_field_access_allowed(tname, &field.visible_to));
        if !readable {
            let why = if field.priv_module_field {
                format!(
                    "[E_FIELD_MODULE_PRIVATE] cannot read module-private field `{}.{name}` from outside its module; a \
                     member of a family keeps the privacy of its source (D281, D525).",
                    instance_display(tname, args)
                )
            } else {
                format!(
                    "[E_PRIV_FIELD_READ] cannot read private field `{}.{name}`; a member of a family keeps the \
                     privacy of its source (D220, D525).",
                    instance_display(tname, args)
                )
            };
            errors.push(Diagnostic::new(why, at));
            return true;
        }
        if member_id.is_set() {
            let tparams = HashSet::new();
            self.resolved_types_buf
                .borrow_mut()
                .insert(member_id, Self::mark_type_params(ResolvedType::from_type_ref(&field.ty), &tparams));
        }
        true
    }

    /// The declaration a written name stands for. An import alias
    /// (`left.{Point as Left}`) names its own module: of two types of one
    /// name it is the only thing that tells them apart, and the table by bare
    /// name answers with the first.
    fn family_decl_at(&self, name: &str, at: Span) -> Option<&'a TypeDecl> {
        let alias = self.import_alias_refs.get(&at).filter(|r| r.name == name)?;
        // The module of a file is known by its last names; the import writes
        // the whole path.
        let same_tail = |module: &[String], path: &[String]| {
            let k = module.len().min(path.len());
            k > 0 && &module[module.len() - k..] == &path[path.len() - k..]
        };
        let modules = self.file_modules.borrow();
        self.file_local_types.iter().find_map(|(fid, types)| {
            let td = *types.get(&alias.name)?;
            same_tail(modules.get(fid)?, &alias.path).then_some(td)
        })
    }

    /// The key of an instance in the cache of compositions: nominal and
    /// complete. A written name is no identity -- two modules declare `Point`
    /// -- so a named argument is keyed by the declaration it reaches where it
    /// is written, with all of its arguments; a fixed array by its length too.
    pub(super) fn instance_key(&self, base: &str, args: &[TypeRef]) -> String {
        fn of(ctx: &TypeCheckCtx<'_>, t: &TypeRef) -> String {
            match t.strip_modifiers() {
                TypeRef::Named { path, generics, span } => {
                    let name = path.last().map(String::as_str).unwrap_or("");
                    let nominal = match ctx.family_decl_at(name, *span) {
                        Some(td) => format!("{name}@{:?}", td.span),
                        None => path.join("."),
                    };
                    if generics.is_empty() {
                        nominal
                    } else {
                        format!("{nominal}[{}]", generics.iter().map(|g| of(ctx, g)).collect::<Vec<_>>().join(", "))
                    }
                }
                TypeRef::Array(inner, _) => format!("[]{}", of(ctx, inner)),
                TypeRef::FixedArray(n, inner, _) => format!("[{n}]{}", of(ctx, inner)),
                TypeRef::Tuple(items, _) => {
                    format!("({})", items.iter().map(|i| of(ctx, i)).collect::<Vec<_>>().join(", "))
                }
                // A pointer keeps its modifier; the written form, span included, is complete.
                other => format!("{other:?}"),
            }
        }
        if args.is_empty() {
            base.to_string()
        } else {
            format!("{base}[{}]", args.iter().map(|a| of(self, a)).collect::<Vec<_>>().join(", "))
        }
    }

    /// The type of `obj.name` where `obj` is a specialization of a record
    /// family; `None` for any other receiver. The faults of the composition
    /// were said by the member door.
    pub(super) fn family_member_type(
        &self,
        obj: &Expr,
        name: &str,
        scope: &HashMap<String, TypeRef>,
        at: Span,
    ) -> Option<TypeRef> {
        // The inference of a receiver comes back here for its own members: a
        // chain `a.b.c` would ask twice at every link. A recorded type is read
        // first, and the inference runs with the hook off.
        let recorded = self
            .resolved_types_buf
            .borrow()
            .get(&obj.id)
            .cloned()
            .and_then(|rt| Self::resolved_to_typeref_tp(&rt, at));
        let ty = match &obj.kind {
            ExprKind::Ident(n) => scope.get(n.as_str()).cloned(),
            _ if self.family_member_depth.get() > 0 => None,
            _ => recorded.or_else(|| {
                self.family_member_depth.set(1);
                let found = self.infer_expr_type(obj, scope);
                self.family_member_depth.set(0);
                found
            }),
        }?;
        let TypeRef::Named { path, generics, span } = ty.strip_modifiers() else { return None };
        let tname = path.last()?;
        let td = self.type_decl_at_ref(tname, *span)?;
        if !Self::is_family(td) || generics.len() != td.generics.len() {
            return None;
        }
        let _file = self.enter_file(at.file_id);
        let found = self.family_specialization(td, generics, at, &mut Vec::new())?;
        found.fields.iter().find(|f| f.name == name).map(|f| f.ty.clone())
    }

    /// A fault is reported once per check, whatever number of places ask
    /// for the same composition.
    pub(super) fn family_push(&self, d: Diagnostic, errors: &mut Vec<Diagnostic>) {
        if self.family_reported.borrow_mut().insert((d.message.clone(), d.span)) {
            errors.push(d);
        }
    }

    /// The faults of a composition asked for where no sink is at hand; they
    /// join the check's own at its end.
    pub(super) fn family_flush(&self, faults: Vec<Diagnostic>) {
        // Each door they came through already said it once; two doors may
        // still meet on one fault, so the sink keeps one of each.
        let mut sink = self.family_deferred.borrow_mut();
        for d in faults {
            if !sink.iter().any(|seen| seen.message == d.message && seen.span == d.span) {
                sink.push(d);
            }
        }
    }

    /// The evaluator for the values of the file `file_id`: the fully-const
    /// functions in view and the constants of the module that file is in,
    /// private ones included. A default resolves where it is declared, an
    /// explicit argument where it is written.
    fn family_evaluator(&self, file_id: crate::diag::FileId) -> crate::const_fn_eval::StaticEvaluator {
        let module = self.family_module;
        let mut fns: Vec<crate::ast::FnDecl> = Vec::new();
        for decls in self.sig.fn_decls.values() {
            for f in decls {
                let all_const = !f.params.is_empty() && f.params.iter().all(|p| p.is_const);
                if (all_const || f.params.is_empty()) && f.return_is_const && !fns.iter().any(|g| g.span == f.span) {
                    fns.push((**f).clone());
                }
            }
        }
        let mut ev = crate::const_fn_eval::StaticEvaluator::new(fns);
        let in_same_module = |pf: &crate::ast::PeerFile| {
            pf.file_id == file_id
                || module.peer_files.iter().any(|o| o.file_id == file_id && o.module_name == pf.module_name)
        };
        let mut items: Vec<&crate::ast::Item> = Vec::new();
        if module.peer_files.iter().any(|o| o.file_id == file_id) {
            items.extend(module.items.iter());
        }
        for pf in &module.peer_files {
            if in_same_module(pf) {
                items.extend(pf.items_here.iter());
            }
        }
        for item in items {
            if let crate::ast::Item::Const(c) = item {
                let _ = ev.add_const(&c.name, &c.value);
            }
        }
        ev
    }

    // ---- attribute reads (D520 §4) ----

    /// Every attribute the module of the family sees, as the D520 pass
    /// judges them. The type is reached under the name it is imported by.
    fn family_attrs(&self, here: crate::diag::FileId) -> Vec<SeenAttr<'a>> {
        let mut seen = Vec::new();
        let mut scratch = Vec::new();
        for (visible_as, td) in self.types.iter() {
            let Some(words) = &td.attr_decl else { continue };
            if !self.types_get_for_file(visible_as, here).is_some_and(|t| t.span == td.span) {
                continue;
            }
            let Some((targets, repeatable)) = self.attr_declaration_words(words, td, false, &mut scratch) else { continue };
            seen.push(SeenAttr { decl: td, visible: visible_as.clone(), repeatable, targets });
        }
        seen
    }

    /// The attribute a name reaches from the module of the family. `None`
    /// when no attribute is declared under it; whether it may be read from
    /// a field is judged by the reader (`family_attr_for_target`).
    fn family_attr_named(&self, snake: &str, here: crate::diag::FileId, at: Span, errors: &mut Vec<Diagnostic>) -> Option<SeenAttr<'a>> {
        let all = self.family_attrs(here);
        let found: Vec<&SeenAttr> = all.iter().filter(|a| attr_name_of(&a.visible) == snake).collect();
        let [one] = found.as_slice() else {
            let hint = nearest_attr(snake, all.iter().map(|a| attr_name_of(&a.visible)));
            let why = if found.is_empty() {
                format!("`{snake}` is not an attribute visible in this module (D520 §4).{hint}")
            } else {
                format!(
                    "`{snake}` names {} declared attributes; import all but one under another name (D520 §4).",
                    found.len()
                )
            };
            self.family_push(Diagnostic::new(format!("[E_ATTR_UNKNOWN] {why}"), at), errors);
            return None;
        };
        Some((*one).clone())
    }

    /// D520 §4 "Диагностики чтения": the target of the read is one the
    /// attribute is declared for.
    fn family_attr_for_target(
        &self,
        target: &str,
        snake: &str,
        here: crate::diag::FileId,
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<SeenAttr<'a>> {
        let one = self.family_attr_named(snake, here, at, errors)?;
        if !one.targets.contains(&target) {
            self.family_push(
                Diagnostic::new(
                    format!(
                        "[E_ATTR_TARGET_MISMATCH] `#{snake}` is declared for {} and is read from a {target} (D520 §4).",
                        one.targets.iter().filter(|t| **t != target).map(|t| if *t == "fn" { "functions" } else { *t }).collect::<Vec<_>>().join(" and ")
                    ),
                    at,
                ),
                errors,
            );
            return None;
        }
        Some(one)
    }

    /// The attribute a type names in `T in v.attrs`, `v.attrs[T]` and
    /// `v.attrs.all[T]()`: a declared type of the module of the family, or a
    /// parameter of the family once it has its argument.
    fn family_attr_of_type(
        &self,
        e: &Expr,
        d: &Described,
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<SeenAttr<'a>> {
        let here = d.var_span.file_id;
        let name = match &e.kind {
            ExprKind::Ident(n) => n.clone(),
            ExprKind::Path(p) => p.last()?.clone(),
            ExprKind::TurboFish { type_args, .. } if !type_args.is_empty() => {
                self.family_push(
                    Diagnostic::new("[E_ATTR_UNKNOWN] an attribute is a record without type parameters (D520 §1).".to_string(), e.span),
                    errors,
                );
                return None;
            }
            ExprKind::TurboFish { base, .. } => match &base.kind {
                ExprKind::Ident(n) => n.clone(),
                ExprKind::Path(p) => p.last()?.clone(),
                _ => return None,
            },
            _ => return None,
        };
        // §4: before the substitution a type variable of an attribute has
        // no value to read.
        let name = match d.subst.get(&name).and_then(|t| match t.strip_modifiers() {
            TypeRef::Named { path, .. } => path.last().cloned(),
            _ => None,
        }) {
            Some(concrete) => concrete,
            None if is_open(&name) => {
                self.family_push(
                    Diagnostic::new(
                        format!(
                            "[E_ATTR_UNKNOWN] `{name}` is a type parameter of the family here; the type of an \
                             attribute read must be concrete (D525 §4)."
                        ),
                        e.span,
                    ),
                    errors,
                );
                return None;
            }
            None => name,
        };
        let snake = attr_name_of(&name);
        let attr = self.family_attr_for_target(d.target, &snake, here, at, errors)?;
        // The type the name reaches is the attribute, whatever it is called.
        if !self.types_get_for_file(&name, here).is_some_and(|t| t.span == attr.decl.span) {
            self.family_push(
                Diagnostic::new(
                    format!("[E_ATTR_UNKNOWN] `{name}` is not a type the module of the family sees (D520 §4)."),
                    at,
                ),
                errors,
            );
            return None;
        }
        Some(attr)
    }

    /// D520 §3: the values an attribute has on the field of the descriptor --
    /// none when it is not applied, one merged value for a single attribute,
    /// one per application, in the order of the source, for a repeatable one.
    fn family_attr_values(
        &self,
        d: &Described,
        attr: &SeenAttr,
        at: Span,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<Vec<AttrRecord>> {
        let entry = (d.field.span, attr.decl.span);
        if let Some(hit) = self.family_attr_values.borrow().get(&entry) {
            return hit.clone();
        }
        let here = d.field.span.file_id;
        let uses: Vec<&crate::ast::AttrUse> =
            d.field.attr_uses.iter().filter(|u| self.family_use_is(u, attr.decl, here)).collect();
        let TypeDeclKind::Record(fields) = &attr.decl.kind else { return None };
        let mut values = Vec::new();
        let mut fault = false;
        if attr.repeatable {
            for u in &uses {
                match self.family_attr_record(fields, &[u], attr, d, at, errors) {
                    Some(v) => values.push(v),
                    None => fault = true,
                }
            }
        } else if !uses.is_empty() {
            match self.family_attr_record(fields, &uses, attr, d, at, errors) {
                Some(v) => values.push(v),
                None => fault = true,
            }
        }
        let found = (!fault).then_some(values);
        self.family_attr_values.borrow_mut().insert(entry, found.clone());
        found
    }

    /// One value: the arguments of its applications merged by name (D520 §3
    /// item 1), then the defaults of the parameters nothing gave. An explicit
    /// value is computed where it is written, a default where it is declared.
    fn family_attr_record(
        &self,
        fields: &[RecordField],
        uses: &[&crate::ast::AttrUse],
        attr: &SeenAttr,
        d: &Described,
        _at: Span,
        _errors: &mut Vec<Diagnostic>,
    ) -> Option<AttrRecord> {
        let mut record: AttrRecord = Vec::new();
        let mut fault = false;
        let mut explicitly = self.family_evaluator(d.field.span.file_id);
        let mut by_default = self.family_evaluator(attr.decl.span.file_id);
        for field in fields {
            let given = uses.iter().flat_map(|u| u.args.iter()).rev().find(|arg| arg.name == field.name);
            let value = match given {
                // A flag is `name = true` (D520 §1 item 4).
                Some(arg) if arg.value.is_none() => Some(ConstValue::Bool(true)),
                // A value that does not compute was already refused where it is
                // written (`check_declared_attributes`, D520 §6).
                Some(arg) => match arg.value.as_ref().and_then(|v| explicitly.eval(v).ok()) {
                    Some(v) => Some(v),
                    None => {
                        fault = true;
                        None
                    }
                },
                None => match &field.default {
                    // §3 item 4: required last -- a parameter given in one
                    // application is not required in another.
                    None if uses.iter().flat_map(|u| u.args.iter()).any(|a| a.name == field.name) => continue,
                    // A parameter nothing gave, or a default that does not compute,
                    // was already refused at the application (D520 §1 item 6, §3 item 5).
                    None => {
                        fault = true;
                        continue;
                    }
                    Some(expr) => match by_default.eval(expr).ok() {
                        Some(v) => Some(v),
                        None => {
                            fault = true;
                            continue;
                        }
                    },
                },
            };
            if let Some(v) = value {
                record.push((field.name.clone(), v));
            }
        }
        (!fault).then_some(record)
    }

    /// Is this application one of the attribute `decl` declares? The name is
    /// the one the module of the application reaches the type by -- its own
    /// name, or the alias of an import.
    fn family_use_is(&self, u: &crate::ast::AttrUse, decl: &TypeDecl, from: crate::diag::FileId) -> bool {
        if self.types.iter().filter(|(_, td)| td.span == decl.span).any(|(visible, _)| attr_name_of(visible) == u.name) {
            return true;
        }
        let module = self.family_module;
        let own = (module.span.file_id == from).then_some(&module.imports);
        let imported = module.peer_files.iter().find(|p| p.file_id == from).map(|p| &p.imports);
        own.into_iter().chain(imported).flat_map(|im| im.iter()).any(|import| {
            import.items.iter().flatten().any(|item| {
                item.alias.as_ref().is_some_and(|a| attr_name_of(a) == u.name)
                    && self.types_get_for_file(&item.name, from).is_some_and(|t| t.span == decl.span)
            })
        })
    }

    // ---- the descriptor in expressions ----

    /// §2 items 3–4: the expression of a projection with the descriptor read
    /// out -- every read replaced by its value, the arguments of the family in
    /// place of its parameters. `live` false judges the forms only.
    fn family_subst_expr(&self, expr: &Expr, d: &mut Described, live: bool, errors: &mut Vec<Diagnostic>) -> Option<Expr> {
        match self.family_descriptor(expr, d, live, false, errors) {
            Found::Value(v) => return Some(v),
            Found::Fault => return None,
            Found::Other => {}
        }
        if !format!("{:?}", expr.kind).contains(&format!("Ident(\"{}\")", d.var)) {
            return Some(expr.clone());
        }
        let at = expr.span;
        // The types of a cast or a test are the family's, read before the
        // walk of the operands takes the descriptor.
        let cast_ty = match &expr.kind {
            ExprKind::As(_, ty) | ExprKind::Is(_, ty) => Some(self.family_type(ty, d, at, errors)),
            _ => None,
        };
        let mut sub = |e: &Expr, errors: &mut Vec<Diagnostic>| self.family_subst_expr(e, d, live, errors);
        let list_repeat = match &expr.kind {
            ExprKind::ArrayLit(list) => list.repeat,
            _ => None,
        };
        let kind = match &expr.kind {
            ExprKind::RecordLit { type_name, fields, inferred_map_v, inferred_target_type } => {
                let mut out = Vec::new();
                for f in fields {
                    let value = match &f.value {
                        Some(v) => Some(sub(v, errors)?),
                        None => None,
                    };
                    out.push(crate::ast::RecordLitField { value, ..f.clone() });
                }
                ExprKind::RecordLit {
                    type_name: type_name.clone(),
                    fields: out,
                    inferred_map_v: inferred_map_v.clone(),
                    inferred_target_type: inferred_target_type.clone(),
                }
            }
            ExprKind::ArrayLit(list) => {
                let items: Vec<crate::ast::ArrayElem> = list
                    .items()
                    .iter()
                    .cloned()
                    .map(|item| match item {
                        crate::ast::ArrayElem::Item(e) => Some(crate::ast::ArrayElem::Item(sub(&e, errors)?)),
                        crate::ast::ArrayElem::Spread(e) => Some(crate::ast::ArrayElem::Spread(sub(&e, errors)?)),
                    })
                    .collect::<Option<Vec<_>>>()?;
                let mut list = crate::ast::ArrayLiteral::from(items);
                list.repeat = list_repeat;
                ExprKind::ArrayLit(list)
            }
            ExprKind::TupleLit(items) => ExprKind::TupleLit(items.iter().map(|e| sub(e, errors)).collect::<Option<Vec<_>>>()?),
            ExprKind::Call { func, args, trailing } => ExprKind::Call {
                func: Box::new(sub(func, errors)?),
                args: args.iter().map(|a| match a {
                    crate::ast::CallArg::Item(e) => Some(crate::ast::CallArg::Item(sub(e, errors)?)),
                    crate::ast::CallArg::Spread(e) => Some(crate::ast::CallArg::Spread(sub(e, errors)?)),
                    crate::ast::CallArg::Named { name, value } => {
                        Some(crate::ast::CallArg::Named { name: name.clone(), value: sub(value, errors)? })
                    }
                }).collect::<Option<Vec<_>>>()?,
                trailing: trailing.clone(),
            },
            ExprKind::Binary { op, left, right } => {
                ExprKind::Binary { op: *op, left: Box::new(sub(left, errors)?), right: Box::new(sub(right, errors)?) }
            }
            ExprKind::Unary { op, operand } => ExprKind::Unary { op: *op, operand: Box::new(sub(operand, errors)?) },
            ExprKind::Member { obj, name } => ExprKind::Member { obj: Box::new(sub(obj, errors)?), name: name.clone() },
            ExprKind::Index { obj, index } => {
                ExprKind::Index { obj: Box::new(sub(obj, errors)?), index: Box::new(sub(index, errors)?) }
            }
            ExprKind::As(inner, _) => ExprKind::As(Box::new(sub(inner, errors)?), cast_ty??),
            ExprKind::Is(inner, _) => ExprKind::Is(Box::new(sub(inner, errors)?), cast_ty??),
            _ => {
                // The descriptor inside a form that is not a value of a member.
                self.family_push(
                    Diagnostic::new(
                        format!(
                            "[E_FIELD_DESCRIPTOR_SCOPE] the variable `{}` of a static field iteration is a \
                             descriptor of the field, read as `{}.name`, `{}.type`, `{}.serde.…` or an \
                             attribute; here it is used as an ordinary value (D525 §1, §6).",
                            d.var, d.var, d.var, d.var
                        ),
                        at,
                    ),
                    errors,
                );
                return None;
            }
        };
        Some(Expr::new(kind, at))
    }

    /// A read of the descriptor: the whole of `expr` is one form of D520 §4
    /// or of §5 of the decision, and its value is the expression it becomes.
    fn family_descriptor(&self, expr: &Expr, d: &mut Described, live: bool, in_function: bool, errors: &mut Vec<Diagnostic>) -> Found {
        let at = expr.span;
        let here = d.var_span.file_id;
        let is_var = |e: &Expr| matches!(&e.kind, ExprKind::Ident(n) if *n == d.var);
        let member = member_of;
        // `v.prop`
        if let Some((obj, prop)) = member(expr) {
            if is_var(obj) {
                return match prop {
                    "name" => Found::Value(literal(&ConstValue::Str(d.field.name.clone()), at)),
                    "type" => {
                        self.family_push(
                            Diagnostic::new(
                                format!(
                                    "[E_FIELD_DESCRIPTOR_SCOPE] `{}.type` names a type: it stands in a type \
                                     argument, as in `Src[T, {}.type]` (D525 §2 item 3).",
                                    d.var, d.var
                                ),
                                at,
                            ),
                            errors,
                        );
                        Found::Fault
                    }
                    "attrs" => {
                        self.family_push(
                            Diagnostic::new(
                                format!(
                                    "[E_FIELD_DESCRIPTOR_SCOPE] `{}.attrs` is read by `T in {}.attrs`, \
                                     `{}.attrs[T]` or `{}.attrs.all[T]()` (D520 §4).",
                                    d.var, d.var, d.var, d.var
                                ),
                                at,
                            ),
                            errors,
                        );
                        Found::Fault
                    }
                    "serde" => {
                        self.family_push(
                            Diagnostic::new(
                                format!("[E_FIELD_DESCRIPTOR_SCOPE] `{}.serde` has `name` and `skip` (D525 §5).", d.var),
                                at,
                            ),
                            errors,
                        );
                        Found::Fault
                    }
                    // §4: the short form of a single attribute, by the name
                    // the type is reached under.
                    short => {
                        let Some(attr) = self.family_attr_for_target(d.target, short, here, at, errors) else { return Found::Fault };
                        if attr.repeatable {
                            return self.family_requires_all(d, &attr, at, errors);
                        }
                        self.family_short(d, &attr, at, live, errors)
                    }
                };
            }
            // `v.serde.skip`, `v.serde.name`
            if let Some((inner, "serde")) = member(obj) {
                if is_var(inner) {
                    return match prop {
                        "skip" => {
                            let skip = d.field.serde_attrs.iter().any(|a| matches!(a, crate::ast::SerdeArg::Skip));
                            Found::Value(literal(&ConstValue::Bool(skip), at))
                        }
                        "name" => match &d.wire {
                            Some(wire) => Found::Value(literal(&ConstValue::Str(wire.clone()), at)),
                            None => {
                                if live {
                                    self.family_push(
                                        Diagnostic::new(
                                            format!(
                                                "[E_FIELD_DESCRIPTOR_SCOPE] field `{}` of `{}` has no wire name: its \
                                                 record refuses the wire contract (D525 §5).",
                                                d.field.name,
                                                d.field.ty.span()
                                            ),
                                            at,
                                        ),
                                        errors,
                                    );
                                }
                                Found::Fault
                            }
                        },
                        other => {
                            self.family_push(
                                Diagnostic::new(
                                    format!(
                                        "[E_FIELD_DESCRIPTOR_SCOPE] `{}.serde` has `name` and `skip`, not `{other}` (D525 §5).",
                                        d.var
                                    ),
                                    at,
                                ),
                                errors,
                            );
                            Found::Fault
                        }
                    };
                }
            }
            // `v.<attr>.<field>`: a field of the value of the short form.
            if let Some((inner, short)) = member(obj) {
                if is_var(inner) {
                    let Some(attr) = self.family_attr_for_target(d.target, short, here, at, errors) else { return Found::Fault };
                    if attr.repeatable {
                        return self.family_requires_all(d, &attr, at, errors);
                    }
                    let TypeDeclKind::Record(declared) = &attr.decl.kind else { return Found::Fault };
                    // A branch not chosen is judged for its form: the field is
                    // one the attribute declares; its value is not computed.
                    if !live {
                        return if declared.iter().any(|f| f.name == prop) {
                            Found::Value(literal(&ConstValue::Unit, at))
                        } else {
                            self.family_push(
                                Diagnostic::new(
                                    format!(
                                        "[E7320] no field or method `{prop}` on type `{}`; its members are: {} (D520 §4).",
                                        attr.visible,
                                        declared.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")
                                    ),
                                    at,
                                ),
                                errors,
                            );
                            Found::Fault
                        };
                    }
                    let Found::Value(value) = self.family_short(d, &attr, at, live, errors) else { return Found::Fault };
                    let ExprKind::RecordLit { fields, .. } = &value.kind else { return Found::Other };
                    return match fields.iter().find(|f| f.name == prop) {
                        Some(f) => Found::Value(f.value.as_ref().cloned().unwrap_or_else(|| literal(&ConstValue::Unit, at))),
                        None => {
                            self.family_push(
                                Diagnostic::new(
                                    format!(
                                        "[E7320] no field or method `{prop}` on type `{}`; its members are: {} (D520 §4).",
                                        attr.visible,
                                        fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")
                                    ),
                                    at,
                                ),
                                errors,
                            );
                            Found::Fault
                        }
                    };
                }
            }
            return Found::Other;
        }
        // `v` alone: the descriptor is no value.
        if is_var(expr) {
            self.family_push(
                Diagnostic::new(
                    format!(
                        "[E_FIELD_DESCRIPTOR_SCOPE] `{}` is the descriptor of a field, not a value; a member named \
                         `{0}` carries its name, type and mode (D525 §1).",
                        d.var
                    ),
                    at,
                ),
                errors,
            );
            return Found::Fault;
        }
        // `v.attrs[T]`
        if let ExprKind::Index { obj, index } = &expr.kind {
            if let Some((inner, "attrs")) = member(obj) {
                if is_var(inner) {
                    let Some(attr) = self.family_attr_of_type(index, d, at, errors) else { return Found::Fault };
                    if attr.repeatable {
                        return self.family_requires_all(d, &attr, at, errors);
                    }
                    // §4: never computes a default; `None` when not applied.
                    let Some(values) = self.family_attr_values(d, &attr, at, errors) else { return Found::Fault };
                    return match values.first() {
                        // A bare None has no type argument. In a direct match the
                        // payload arm must still be checked as A, even on a step
                        // where the attribute is absent. Use the same typed binding
                        // as handwritten Option[A] code. D525 still needs a literal.
                        None if in_function => {
                            let name = "__nova_absent_attribute".to_owned();
                            let option = TypeRef::Named {
                                path: vec!["Option".into()],
                                generics: vec![TypeRef::Named {
                                    path: vec![attr.visible.clone()], generics: vec![], span: at,
                                }],
                                span: at,
                            };
                            Found::Value(Expr::new(ExprKind::Block(Block {
                                placement: None, is_unsafe: false, span: at,
                                stmts: vec![Stmt::Let(LetDecl {
                                    thread_storage: None, mutable: false, is_ghost: false, consume: false,
                                    pattern: Pattern::Ident { name: name.clone(), span: at, is_mut: false, is_consume: false },
                                    ty: Some(option), span: at,
                                    value: Expr::new(ExprKind::Ident("None".into()), at),
                                })],
                                trailing: Some(Box::new(Expr::new(ExprKind::Ident(name), at))),
                            }), at))
                        }
                        None => Found::Value(Expr::new(ExprKind::Ident("None".to_string()), at)),
                        Some(record) => {
                            let inner = self.record_expr(&attr, record, at);
                            Found::Value(Expr::new(
                                ExprKind::Call {
                                    func: Box::new(Expr::new(ExprKind::Ident("Some".to_string()), at)),
                                    args: vec![crate::ast::CallArg::Item(inner)],
                                    trailing: None,
                                },
                                at,
                            ))
                        }
                    };
                }
            }
        }
        // `v.attrs.all[T]()`: written with brackets or as a turbofish
        if let ExprKind::Call { func, args, .. } = &expr.kind {
            if args.is_empty() {
                // The parser reads `a.b[T]()` as a turbofish on `a.b`.
                let indexed = match &func.kind {
                    ExprKind::Index { obj, index } => Some((obj.as_ref(), Box::new(Expr::new(index.kind.clone(), index.span)))),
                    ExprKind::TurboFish { base, type_args } => type_args.first().and_then(|t| match t.strip_modifiers() {
                        TypeRef::Named { path, generics, span } if generics.is_empty() => path.last().map(|n| {
                            (base.as_ref(), Box::new(Expr::new(ExprKind::Ident(n.clone()), *span)))
                        }),
                        _ => None,
                    }),
                    _ => None,
                };
                if let Some((obj, index)) = indexed {
                    if let Some((inner, "all")) = member(obj) {
                        if let Some((base, "attrs")) = member(inner) {
                            if is_var(base) {
                                let Some(attr) = self.family_attr_of_type(&index, d, at, errors) else { return Found::Fault };
                                if !attr.repeatable {
                                    self.family_push(
                                        Diagnostic::new(
                                            format!(
                                                "[E_ATTR_REQUIRES_ALL] `#{}` is not repeatable: read its one value with \
                                                 `{}.attrs[{}]` (D520 §4).",
                                                attr_name_of(&attr.visible),
                                                d.var,
                                                attr.visible
                                            ),
                                            at,
                                        ),
                                        errors,
                                    );
                                    return Found::Fault;
                                }
                                let Some(values) = self.family_attr_values(d, &attr, at, errors) else { return Found::Fault };
                                let items: Vec<crate::ast::ArrayElem> = values.iter().map(|r| crate::ast::ArrayElem::Item(self.record_expr(&attr, r, at))).collect();
                                let mut list = crate::ast::ArrayLiteral::from(items);
                                list.repeat = None;
                                return Found::Value(Expr::new(
                                    ExprKind::ArrayLit(list),
                                    at,
                                ));
                            }
                        }
                    }
                }
            }
        }
        // `T in v.attrs`, as the parser lifts it (D525: a read, not a call).
        if let ExprKind::Call { func, args, .. } = &expr.kind {
            if let ExprKind::Ident(marker) = &func.kind {
                if (marker == crate::ast::FIELD_MEMBERSHIP_READ || marker == crate::ast::FIELD_NOT_MEMBERSHIP_READ) && args.len() == 2 {
                    let [crate::ast::CallArg::Item(t), crate::ast::CallArg::Item(attrs)] = args.as_slice() else { return Found::Other };
                    if let Some((inner, "attrs")) = member(attrs) {
                        if is_var(inner) {
                            let Some(attr) = self.family_attr_of_type(t, d, at, errors) else { return Found::Fault };
                            let Some(values) = self.family_attr_values(d, &attr, at, errors) else { return Found::Fault };
                            let present = !values.is_empty();
                            return Found::Value(literal(&ConstValue::Bool(if marker == crate::ast::FIELD_NOT_MEMBERSHIP_READ { !present } else { present }), at));
                        }
                    }
                }
            }
        }
        Found::Other
    }

    /// D520 §4 "Диагностики чтения": a repeatable attribute is read through
    /// `all` only, at any number of its records.
    fn family_requires_all(&self, d: &Described, attr: &SeenAttr, at: Span, errors: &mut Vec<Diagnostic>) -> Found {
        self.family_push(
            Diagnostic::new(
                format!(
                    "[E_ATTR_REQUIRES_ALL] `#{}` is repeatable: its records are read with `{}.attrs.all[{}]()`, \
                     at any number of them (D520 §4).",
                    attr_name_of(&attr.visible),
                    d.var,
                    attr.visible
                ),
                at,
            ),
            errors,
        );
        Found::Fault
    }

    /// D520 §4 "Атрибут поля": the short form. Applied, it is the merged
    /// value; not applied, the defaults of all its fields, computed here.
    fn family_short(&self, d: &Described, attr: &SeenAttr, at: Span, live: bool, errors: &mut Vec<Diagnostic>) -> Found {
        let name = attr_name_of(&attr.visible);
        if !live {
            // A branch not chosen computes no default; every field needs one,
            // and that is judged where a value is.
            return Found::Value(literal(&ConstValue::Unit, at));
        }
        let Some(values) = self.family_attr_values(d, attr, at, errors) else { return Found::Fault };
        if let [record] = values.as_slice() {
            return Found::Value(self.record_expr(attr, record, at));
        }
        // Not applied: every field needs a default, and each is computed in
        // the module of the attribute.
        let TypeDeclKind::Record(fields) = &attr.decl.kind else { return Found::Fault };
        let mut record: AttrRecord = Vec::new();
        let mut by_default = self.family_evaluator(attr.decl.span.file_id);
        for field in fields {
            let Some(expr) = &field.default else {
                if live {
                    self.family_push(
                        Diagnostic::new(
                            format!(
                                "[E_ATTR_READ_UNDEFINED] `{}.{name}` has no application to read and `{}` has a field \
                                 without a default, `{}`; apply `#{name}` or read `{}.attrs[{}]` (D520 §4).",
                                d.var, attr.visible, field.name, d.var, attr.visible
                            ),
                            at,
                        ),
                        errors,
                    );
                }
                return Found::Fault;
            };
            match by_default.eval(expr) {
                Ok(v) => record.push((field.name.clone(), v)),
                Err(_) => {
                    self.family_push(
                        Diagnostic::new(
                            format!(
                                "[E_ATTR_ARGUMENT_NOT_STATIC] the default of `{}` that `{}.{name}` takes is not a \
                                 constant expression without effects (D520 §4).",
                                field.name, d.var
                            ),
                            at,
                        )
                        .with_note_at("the default is declared here", expr.span),
                        errors,
                    );
                    return Found::Fault;
                }
            }
        }
        Found::Value(self.record_expr(attr, &record, at))
    }

    /// The literal of one attribute value: `Ui { label: "…", … }`, the type
    /// under the name the module of the family reaches it by.
    fn record_expr(&self, attr: &SeenAttr, record: &AttrRecord, at: Span) -> Expr {
        Expr::new(
            ExprKind::RecordLit {
                type_name: Some(vec![attr.visible.clone()]),
                fields: record
                    .iter()
                    .map(|(name, v)| crate::ast::RecordLitField {
                        name: name.clone(),
                        value: Some(literal(v, at)),
                        is_spread: false,
                        shorthand_id: Default::default(),
                        at_shorthand: false,
                        span: at,
                    })
                    .collect(),
                inferred_map_v: None,
                inferred_target_type: None,
            },
            at,
        )
    }
}

/// Does a type still name a type parameter? A parameter is one capital
/// letter (D514), inside its arguments too.
fn mentions_open(t: &TypeRef) -> bool {
    match t.strip_modifiers() {
        TypeRef::Named { path, generics, .. } => {
            path.last().is_some_and(|n| is_open(n)) || generics.iter().any(mentions_open)
        }
        TypeRef::Array(inner, _) | TypeRef::Pointer(inner, _) => mentions_open(inner),
        TypeRef::FixedArray(_, inner, _) => mentions_open(inner),
        TypeRef::Tuple(items, _) => items.iter().any(mentions_open),
        _ => false,
    }
}

/// `obj.name` of a member expression.
fn member_of(e: &Expr) -> Option<(&Expr, &str)> {
    match &e.kind {
        ExprKind::Member { obj, name } => Some((obj.as_ref(), name.as_str())),
        _ => None,
    }
}

/// The types a unit writes, collected without judging them: the places a
/// specialization of a record family can be named in.
struct Walker {
    list: Vec<TypeRef>,
    seen: HashSet<Span>,
}

impl Walker {
    fn item(&mut self, item: &Item) {
        match item {
            Item::Type(td) => match &td.kind {
                TypeDeclKind::Record(fields) => fields.iter().for_each(|f| self.ty(&f.ty)),
                TypeDeclKind::NamedTuple(fields) => fields.iter().for_each(|f| self.ty(&f.ty)),
                TypeDeclKind::Newtype(inner) | TypeDeclKind::Alias(inner) => self.ty(inner),
                TypeDeclKind::Sum(variants) => {
                    for v in variants {
                        match &v.kind {
                            crate::ast::SumVariantKind::Tuple(ts) => ts.iter().for_each(|t| self.ty(t)),
                            crate::ast::SumVariantKind::Record(fs) => fs.iter().for_each(|f| self.ty(&f.ty)),
                            crate::ast::SumVariantKind::Unit => {}
                        }
                    }
                }
                _ => {}
            },
            Item::Fn(f) => {
                if let Some(receiver) = &f.receiver {
                    receiver.generics.iter().for_each(|g| self.ty(g));
                }
                f.params.iter().for_each(|p| self.ty(&p.ty));
                if let Some(ret) = &f.return_type {
                    self.ty(ret);
                }
                match &f.body {
                    crate::ast::FnBody::Expr(e) => self.expr_root(e),
                    crate::ast::FnBody::Block(b) => self.block(b),
                    crate::ast::FnBody::External => {}
                }
            }
            Item::Const(c) => {
                if let Some(t) = &c.ty {
                    self.ty(t);
                }
                self.expr_root(&c.value);
            }
            _ => {}
        }
    }

    fn ty(&mut self, t: &TypeRef) {
        if !self.seen.insert(t.span()) {
            return;
        }
        self.list.push(t.clone());
        match t.strip_modifiers() {
            TypeRef::Named { generics, .. } => generics.iter().for_each(|g| self.ty(g)),
            TypeRef::Array(inner, _) | TypeRef::Pointer(inner, _) => self.ty(inner),
            TypeRef::FixedArray(_, inner, _) => self.ty(inner),
            TypeRef::Tuple(items, _) => items.iter().for_each(|g| self.ty(g)),
            _ => {}
        }
    }

    // The walk is iterative: an expression of the corpus nests deeper than
    // a thread's stack holds frames.
    fn block(&mut self, b: &crate::ast::Block) {
        self.run(vec![Job::Block(b)]);
    }

    fn expr_root(&mut self, e: &Expr) {
        self.run(vec![Job::Expr(e)]);
    }

    fn run(&mut self, jobs: Vec<Job>) {
        let mut jobs = jobs;
        while let Some(job) = jobs.pop() {
            match job {
                Job::Block(b) => {
                    if let Some(t) = &b.trailing {
                        jobs.push(Job::Expr(t));
                    }
                    for s in b.stmts.iter().rev() {
                        jobs.push(Job::Stmt(s));
                    }
                }
                Job::Stmt(s) => self.stmt(s, &mut jobs),
                Job::Expr(e) => self.expr(e, &mut jobs),
            }
        }
    }

    fn stmt<'i>(&mut self, s: &'i Stmt, jobs: &mut Vec<Job<'i>>) {
        match s {
            Stmt::Let(l) => {
                if let Some(t) = &l.ty {
                    self.ty(t);
                }
                jobs.push(Job::Expr(&l.value));
            }
            Stmt::Const(c) => {
                if let Some(t) = &c.ty {
                    self.ty(t);
                }
                jobs.push(Job::Expr(&c.value));
            }
            Stmt::Expr(e) => jobs.push(Job::Expr(e)),
            Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
                if let Some(e) = value {
                    jobs.push(Job::Expr(e));
                }
            }
            Stmt::Throw { value, .. } => jobs.push(Job::Expr(value)),
            Stmt::Defer { body, .. } => jobs.push(Job::Expr(body)),
            Stmt::AssertStatic { expr, .. } => jobs.push(Job::Expr(expr)),
            Stmt::Assign { target, value, .. } => {
                jobs.push(Job::Expr(target));
                jobs.push(Job::Expr(value));
            }
            Stmt::TupleAssign { lhs, rhs, .. } => {
                lhs.iter().for_each(|e| jobs.push(Job::Expr(e)));
                rhs.iter().for_each(|e| jobs.push(Job::Expr(e)));
            }
            Stmt::ConsumeScope { type_annot, init, body, .. } => {
                if let Some(t) = type_annot {
                    self.ty(t);
                }
                jobs.push(Job::Expr(init));
                jobs.push(Job::Block(body));
            }
            Stmt::ConsumeReceiver(_) | Stmt::Continue(_) => {}
            _ => {}
        }
    }

    fn expr<'i>(&mut self, e: &'i Expr, jobs: &mut Vec<Job<'i>>) {
        macro_rules! both {
            ($($e:expr),* $(,)?) => {{ $( jobs.push(Job::Expr($e)); )* }};
        }
        match &e.kind {
            ExprKind::RecordLit { fields, .. } => {
                for f in fields {
                    if let Some(v) = &f.value {
                        jobs.push(Job::Expr(v));
                    }
                }
            }
            ExprKind::As(inner, t) | ExprKind::Is(inner, t) => {
                self.ty(t);
                jobs.push(Job::Expr(inner));
            }
            ExprKind::TurboFish { base, type_args } => {
                type_args.iter().for_each(|t| self.ty(t));
                jobs.push(Job::Expr(base));
            }
            ExprKind::Block(b) => jobs.push(Job::Block(b)),
            ExprKind::If { cond, then, else_ } => {
                jobs.push(Job::Expr(cond));
                jobs.push(Job::Block(then));
                self.else_(else_.as_ref(), jobs);
            }
            ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
                jobs.push(Job::Expr(scrutinee));
                if let Some(g) = guard {
                    jobs.push(Job::Expr(g));
                }
                jobs.push(Job::Block(then));
                self.else_(else_.as_ref(), jobs);
            }
            ExprKind::Match { scrutinee, arms } => {
                jobs.push(Job::Expr(scrutinee));
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        jobs.push(Job::Expr(g));
                    }
                    match &arm.body {
                        crate::ast::MatchArmBody::Expr(e) => jobs.push(Job::Expr(e)),
                        crate::ast::MatchArmBody::Block(b) => jobs.push(Job::Block(b)),
                    }
                }
            }
            ExprKind::For { iter, body, elem_type, .. } => {
                jobs.push(Job::Expr(iter));
                if let Some(t) = elem_type {
                    self.ty(t);
                }
                jobs.push(Job::Block(body));
            }
            ExprKind::While { cond, body, .. } => {
                jobs.push(Job::Expr(cond));
                jobs.push(Job::Block(body));
            }
            ExprKind::Loop { body, .. } => jobs.push(Job::Block(body)),
            ExprKind::Lambda { params, effects, return_type, body, .. } => {
                for p in params {
                    if let Some(t) = &p.ty {
                        self.ty(t);
                    }
                }
                effects.iter().for_each(|t| self.ty(t));
                if let Some(t) = return_type {
                    self.ty(t);
                }
                jobs.push(Job::Expr(body));
            }
            ExprKind::ClosureLight { body, .. } => match body {
                crate::ast::ClosureBody::Expr(e) => jobs.push(Job::Expr(e)),
                crate::ast::ClosureBody::Block(b) => jobs.push(Job::Block(b)),
            },
            ExprKind::Call { func, args, trailing } => {
                jobs.push(Job::Expr(func));
                for a in args {
                    jobs.push(Job::Expr(a.expr()));
                }
                match trailing {
                    Some(crate::ast::Trailing::Block(b)) => jobs.push(Job::Block(b)),
                    Some(crate::ast::Trailing::LegacyBlockWithParams(t)) => jobs.push(Job::Block(&t.body)),
                    _ => {}
                }
            }
            ExprKind::Binary { left, right, .. } => both!(left, right),
            ExprKind::Unary { operand, .. }
            | ExprKind::Try(operand)
            | ExprKind::Bang(operand)
            | ExprKind::RefArg(operand) => jobs.push(Job::Expr(operand)),
            ExprKind::Coalesce(a, b) => both!(a, b),
            ExprKind::Member { obj, .. } => jobs.push(Job::Expr(obj)),
            ExprKind::Index { obj, index } => both!(obj, index),
            ExprKind::TupleLit(items) => items.iter().for_each(|i| jobs.push(Job::Expr(i))),
            ExprKind::ArrayLit(list) => {
                for item in list.items() {
                    match item {
                        crate::ast::ArrayElem::Item(i) | crate::ast::ArrayElem::Spread(i) => jobs.push(Job::Expr(i)),
                    }
                }
            }
            _ => {}
        }
    }

    fn else_<'i>(&mut self, branch: Option<&'i crate::ast::ElseBranch>, jobs: &mut Vec<Job<'i>>) {
        match branch {
            Some(crate::ast::ElseBranch::Block(b)) => jobs.push(Job::Block(b)),
            Some(crate::ast::ElseBranch::If(e)) => jobs.push(Job::Expr(e)),
            None => {}
        }
    }
}

enum Job<'i> {
    Stmt(&'i Stmt),
    Expr(&'i Expr),
    Block(&'i crate::ast::Block),
}

/// What a read of the descriptor gave.
enum Found {
    Value(Expr),
    Fault,
    Other,
}

/// A computed value as the expression that carries it.
fn literal(v: &ConstValue, at: Span) -> Expr {
    let kind = match v {
        ConstValue::Int(n) => ExprKind::IntLit(*n),
        ConstValue::Float(n) => ExprKind::FloatLit(*n),
        ConstValue::Bool(b) => ExprKind::BoolLit(*b),
        ConstValue::Str(s) => ExprKind::StrLit(s.clone()),
        ConstValue::Char(c) => ExprKind::CharLit(*c),
        ConstValue::Unit => ExprKind::UnitLit,
        ConstValue::Tuple(items) => ExprKind::TupleLit(items.iter().map(|v| literal(v, at)).collect()),
        ConstValue::Variant(name, args) => ExprKind::Call {
            func: Box::new(Expr::new(ExprKind::Ident(name.clone()), at)),
            args: args.iter().map(|v| crate::ast::CallArg::Item(literal(v, at))).collect(),
            trailing: None,
        },
        ConstValue::Record(fields) => ExprKind::RecordLit {
            type_name: None,
            fields: fields
                .iter()
                .map(|(name, v)| crate::ast::RecordLitField {
                    name: name.clone(),
                    value: Some(literal(v, at)),
                    is_spread: false,
                    shorthand_id: Default::default(),
                    at_shorthand: false,
                    span: at,
                })
                .collect(),
            inferred_map_v: None,
            inferred_target_type: None,
        },
    };
    Expr::new(kind, at)
}

fn mentions(t: &TypeRef, var: &str) -> bool {
    format!("{:?}", t).contains(&format!("\"{var}\""))
}

/// D514: a type parameter is one capital letter.
fn is_open(name: &str) -> bool {
    name.len() == 1 && name.as_bytes()[0].is_ascii_uppercase()
}

/// The same type as written, whatever the positions: `int` written in the
/// projection and `int` of the source field are one type, and the default of
/// the source travels with it (D525 2 item 4).
fn same_type(a: &TypeRef, b: &TypeRef) -> bool {
    super::typeref_equal(a.strip_modifiers(), b.strip_modifiers())
}

fn replace_descriptor(t: &TypeRef, var: &str, with: &TypeRef) -> TypeRef {
    match t {
        TypeRef::Named { path, generics, .. } if path.len() == 2 && path[0] == var && path[1] == "type" && generics.is_empty() => {
            with.clone()
        }
        TypeRef::Named { path, generics, span } => TypeRef::Named {
            path: path.clone(),
            generics: generics.iter().map(|g| replace_descriptor(g, var, with)).collect(),
            span: *span,
        },
        TypeRef::Readonly(inner, span) => TypeRef::Readonly(Box::new(replace_descriptor(inner, var, with)), *span),
        TypeRef::Mut(inner, span) => TypeRef::Mut(Box::new(replace_descriptor(inner, var, with)), *span),
        TypeRef::Array(inner, span) => TypeRef::Array(Box::new(replace_descriptor(inner, var, with)), *span),
        TypeRef::FixedArray(n, inner, span) => TypeRef::FixedArray(*n, Box::new(replace_descriptor(inner, var, with)), *span),
        TypeRef::Tuple(items, span) => TypeRef::Tuple(items.iter().map(|g| replace_descriptor(g, var, with)).collect(), *span),
        TypeRef::Pointer(inner, span) => TypeRef::Pointer(Box::new(replace_descriptor(inner, var, with)), *span),
        other => other.clone(),
    }
}

fn nearest_attr(name: &str, known: impl Iterator<Item = String>) -> String {
    let mut best: Option<(usize, String)> = None;
    for k in known {
        let d = edit_distance(name, &k);
        if d <= 3 && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, k));
        }
    }
    best.map(|(_, k)| format!(" The nearest declared attribute is `#{k}`.")).unwrap_or_default()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut next = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            next.push((row[j] + usize::from(ca != *cb)).min(row[j + 1] + 1).min(next[j] + 1));
        }
        row = next;
    }
    row[b.len()]
}
