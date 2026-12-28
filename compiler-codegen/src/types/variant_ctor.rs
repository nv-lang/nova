//! Registry 221.1 #1517: a sum's variant constructor is checked against the
//! instance it builds.
//!
//! A record literal got its door with #1448 (`record_lit_schema.rs`); the
//! constructor of a TUPLE variant -- `Some(x)`, `Ok(v)`, `Err(e)`,
//! `Shape.Sq(1, 2)`, `Two(a, b)` -- had none. Its payload was walked for its own
//! sake and never compared with the variant's declared field type of the
//! instance the position expects, so `fn f() -> Option[str] => Some(1)` passed
//! `check` and failed in the C compiler (`NovaOpt_nova_int` returned as
//! `NovaOpt_nova_str`); `Some(1, 2)` passed `check` and failed in C ("too many
//! arguments"); and a bare `ro x = None` -- nothing says which `Option` it is --
//! was typed by whatever codegen defaulted to. One class (child of #262, the
//! "permissive by design / checker already guaranteed" ring): the checker
//! decided nothing about a variant constructor and codegen took what it found.
//!
//! Four doors, one per question:
//!
//! * `variant_ctor_compat` -- payload against the INSTANCE's field types; called
//!   from `assignable_direct`, so every position that already has a door (`let`
//!   annotation, argument, return, `if`/`match` tail, record field, collection
//!   element) gets this one too, nested constructors included (the payload is
//!   itself checked through the full `assignable`, D55 auto-wrap and literal
//!   adaptation kept). A mismatch is the position's own `E7301`.
//! * `check_variant_ctor_arity` -- the number of payload values, in every
//!   position (called from `f1_expr_inner`'s call arm): `E_VARIANT_CTOR_ARITY`.
//! * `check_variant_ctor_payload` (#1645) -- the payload against the fields
//!   that name no type parameter of the sum, in EVERY position: `Sv.Int(x)`
//!   with `x u8` and `Sv.Txt(5)` were accepted wherever nothing expected the
//!   sum (`ro s = Sv.Int(x)`), because door 1 asks only with an expected
//!   instance. Such a field's type is the same in every instance, so no
//!   position is needed to know it; door 1 leaves those fields to this one (one
//!   reason, one report). D491: a number keeps its type in a payload too.
//! * `check_untyped_variant_ctor` -- a binding with no declared type whose
//!   value is a generic sum's constructor that fixes not every parameter
//!   (`None`, `Err(e)`): `E_VARIANT_CTOR_UNTYPED`. D55 (`let x = value` without
//!   an annotation: "выводится тип значения") and D88 (a parameter neither the
//!   arguments nor a default fix is not inferred -- `first[]([])` is an error)
//!   give no third source, in particular no inference from a later use.
//!
//! What is NOT judged, on purpose: a constructor whose name is shadowed by a
//! local, a module value, a free fn or a type, or that two sums share (the bare name then names
//! no one sum, #962); a sum whose NAME two files of the unit declare (the lookup
//! may pick the wrong one -- measured on `std/src/net/error.nv`); a record variant (`record_lit_schema.rs` owns it); an
//! expected type that is not the constructor's own sum (D55 auto-wrap and
//! `#coerce` decide those, as before), and a bare name that more than one sum
//! declares -- save in the one place that reads such a name by the expected
//! builtin sum anyway (`shared_builtin_ctor_payload_compat`, No.2151).

use super::*;

/// Registry 221.1 №2599: one level of a nested constructor chain (see
/// `ctor_chain_frames`): the constructor call, the type its position expects,
/// its sum's declaration and variant, the payload values and the instance's
/// type arguments.
struct CtorFrame<'e> {
    expr: &'e Expr,
    expected: TypeRef,
    td: &'e TypeDecl,
    variant: String,
    args: &'e [CallArg],
    targs: Vec<TypeRef>,
}

/// A variant constructor as written: the sum it belongs to, its variant, and
/// the call arguments (`None` for a unit variant written without a call).
pub(super) struct CtorUse<'e> {
    pub(super) sum: String,
    pub(super) variant: String,
    pub(super) args: Option<&'e [CallArg]>,
}

/// `E_VARIANT_CTOR_ARITY` text.
fn arity_message(sum: &str, variant: &str, want: usize, got: usize) -> String {
    format!(
        "[E_VARIANT_CTOR_ARITY] variant `{sum}.{variant}` takes {want} payload value{}, \
         but {got} {} given",
        if want == 1 { "" } else { "s" },
        if got == 1 { "was" } else { "were" },
    )
}

/// The prelude's own sums (D26, registry 221.1 №2347): in scope in every file
/// without an `import`, so they share `Some` / `None` / `Ok` / `Err` with a
/// file's own sum of the same variant names.
fn is_prelude_sum(td: &TypeDecl) -> bool {
    matches!(td.name.as_str(), "Option" | "Result")
}

impl<'a> TypeCheckCtx<'a> {
    /// The constructor `expr` names, if any: `V`, `V(..)`, `Sum.V`, `Sum.V(..)`.
    /// A bare name counts only when it is not a local, module value, free fn or type, and
    /// exactly one sum declares it; a qualified one when `Sum` is a declared sum
    /// with that variant and no static method of the same name.
    pub(super) fn variant_ctor_use<'e>(
        &self,
        expr: &'e Expr,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<CtorUse<'e>> {
        let (callee, args) = match &expr.kind {
            ExprKind::Call { func, args, .. } => (&**func, Some(args.as_slice())),
            _ => (expr, None),
        };
        let shadows_type_or_variant = |name: &str| {
            scope.contains_key(name)
                || scope.contains_key(&super::local_shadow_key(name))
                || self.has_visible_module_value(name, callee.span)
        };
        let (sum, variant) = match &callee.kind {
            ExprKind::Ident(name) => {
                if shadows_type_or_variant(name)
                    || self.sig.bare_fn_decls(name, callee.span).is_some()
                    || self.types_get_here(name).is_some()
                {
                    return None;
                }
                // Only a single visible owner decides here: the payload-against-
                // instance check below would otherwise judge a generic sum's bare
                // unit variant (`mut acc = Empty` in `LinkedList[T].from_array`).
                let owners = self.variant_owners_here(name)?;
                let [owner] = owners.as_slice() else { return None };
                (owner.name.clone(), name.clone())
            }
            ExprKind::Path(parts) if parts.len() == 2 && !shadows_type_or_variant(&parts[0]) => {
                (parts[0].clone(), parts[1].clone())
            }
            ExprKind::Member { obj, name } => match &obj.kind {
                ExprKind::Ident(q) if !shadows_type_or_variant(q) => (q.clone(), name.clone()),
                _ => return None,
            },
            _ => return None,
        };
        // A sum name declared in more than one file of the unit may resolve to
        // the wrong declaration here (#705's import-aware lookup does not match
        // every import spelling: `import std.io.{ErrorKind}` against
        // `std/src/io/error.nv`, while `nova-http` declares its own `ErrorKind`)
        // -- a verdict against the wrong schema would be a false refusal.
        if self.colliding_type_names.contains(&sum) {
            return None;
        }
        let td = self.types_get_here(&sum)?;
        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
        if !variants.iter().any(|v| v.name == variant)
            || td.assoc_consts.iter().any(|value| value.name == variant)
            || self.method_overloads(&sum, &variant).is_some()
        {
            return None;
        }
        Some(CtorUse { sum, variant, args })
    }

    /// An explicitly qualified unit constructor has the instance it writes,
    /// even when the value position expects a different instantiation.
    pub(super) fn qualified_generic_unit_type(
        &self, obj: &Expr, variant: &str, scope: &HashMap<String, TypeRef>,
    ) -> Option<TypeRef> {
        let written = obj.written_generic_receiver()?;
        let TypeRef::Named { path, span, .. } = &written else { return None };
        let head = path.first()?;
        if scope.contains_key(head) || scope.contains_key(&local_shadow_key(head))
            || self.has_visible_module_value(head, *span)
        {
            return None;
        }
        let (td, generics) = self.expected_sum_decl(&written, 0)?;
        if is_prelude_sum(td) || td.generics.is_empty()
            || td.assoc_consts.iter().any(|c| c.name == variant)
        {
            return None;
        }
        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
        if !variants.iter().any(|v| v.name == variant && matches!(v.kind, SumVariantKind::Unit)) {
            return None;
        }
        let mut path = self.type_decl_module(td);
        path.push(td.name.clone());
        Some(TypeRef::Named { path, generics, span: td.span })
    }

    /// The sum an expected type names, through plain aliases, with its type
    /// arguments (defaults filled in, D88). `None` for anything else.
    fn expected_sum_instance(&self, expected: &TypeRef, depth: u8) -> Option<(String, Vec<TypeRef>)> {
        let (td, args) = self.expected_sum_decl(expected, depth)?;
        Some((td.name.clone(), args))
    }

    /// `expected_sum_instance`, with the DECLARATION itself: resolved by what
    /// the reference writes (`type_decl_by_reference`), never by the short
    /// name alone.
    fn expected_sum_decl(&self, expected: &TypeRef, depth: u8) -> Option<(&'a TypeDecl, Vec<TypeRef>)> {
        let TypeRef::Named { path, generics, span, .. } = expected else { return None };
        let td = self.type_decl_by_reference(path, *span)?;
        match &td.kind {
            TypeDeclKind::Sum(_) => {
                let mut args = generics.clone();
                for g in td.generics.iter().skip(args.len()) {
                    args.push(g.default.clone()?);
                }
                (args.len() == td.generics.len()).then(|| (td, args))
            }
            TypeDeclKind::Alias(target) if depth < 8 && td.generics.is_empty() => {
                self.expected_sum_decl(target, depth + 1)
            }
            _ => None,
        }
    }

    /// Registry 221.1 №2599: the sum a type reference written through plain
    /// aliases NAMES (`type Left alias Box[int]`): each alias by its own
    /// written reference. `None`-free: a declaration that is no alias, or one
    /// past eight links, is returned as it is (and declines the door above).
    fn through_type_aliases(&self, td: &'a TypeDecl, depth: u8) -> &'a TypeDecl {
        let TypeDeclKind::Alias(target) = &td.kind else { return td };
        if depth >= 8 || !td.generics.is_empty() {
            return td;
        }
        match target {
            TypeRef::Named { path, span, .. } => match self.type_decl_by_reference(path, *span) {
                Some(next) => self.through_type_aliases(next, depth + 1),
                None => td,
            },
            _ => td,
        }
    }

    /// Registry 221.1 №2599: the declaration a type reference NAMES. A
    /// qualified reference (`m.Pick`) is the declaration of that module -- a
    /// file's own view of the short name may reach another module's same-named
    /// sum; an alias of the import (`g.Pick`) names the imported module's. A
    /// bare name is read as the reference's file sees it (№2576). `None` when
    /// two declarations answer the written path alike.
    pub(super) fn type_decl_by_reference(&self, path: &[String], span: Span) -> Option<&'a TypeDecl> {
        let name = path.last()?;
        if path.len() == 1 {
            return self.type_decl_at_ref(name, span);
        }
        let written = &path[..path.len() - 1];
        let via_alias = self
            .import_alias_refs
            .get(&span)
            .filter(|r| r.name == *name && written.last() == Some(&r.alias))
            .map(|r| r.path.clone());
        let modules = self.file_modules.borrow();
        let mut matches = self.file_local_types.iter().filter_map(|(file, types)| {
            let decl = types.get(name).copied()?;
            let module = modules.get(file)?;
            let owns = match &via_alias {
                Some(imp) => Self::path_matches_import(self.file_paths.get(file)?, imp),
                None => module.ends_with(written),
            };
            owns.then_some(decl)
        });
        let decl = matches.next()?;
        matches.next().is_none().then_some(decl)
    }

    /// Is `expr` a call of a constructor of `expected`'s own sum? Then a `Bad`
    /// from `assignable` is this door's payload verdict, not an inference gap --
    /// what lets the return door (`check_return_compat`, which reports `Bad`
    /// only for primitive returns, #959) report it too.
    pub(super) fn is_ctor_of_expected_sum(
        &self,
        expr: &Expr,
        expected: &TypeRef,
        scope: &HashMap<String, TypeRef>,
    ) -> bool {
        let Some(ctor) = self.variant_ctor_use(expr, scope)
            .or_else(|| self.ctor_read_by_expected(expr, expected, scope)) else { return false };
        ctor.args.is_some()
            && self.expected_sum_instance(expected, 0).is_some_and(|(sum, _)| sum == ctor.sum)
    }

    /// Registry 221.1 №2599: a bare (or sum-qualified) constructor call that
    /// `variant_ctor_use` names no owner for -- the name is a type's too
    /// (`type Fault` beside `Fault(E)`), or several sums declare it -- read by
    /// the POSITION's expected user sum instead (D478 rule 2, as №1647 reads
    /// a builtin one). The expected instance must declare a TUPLE variant of
    /// that name with exactly the call's count of positional values; the
    /// prelude's sums, a sum name two files of the unit share (the lookup may
    /// reach another declaration) and anything shadowed by a local or a free
    /// fn keep their silence. `None` for a call `variant_ctor_use` resolved.
    pub(super) fn ctor_read_by_expected<'e>(
        &self,
        expr: &'e Expr,
        expected: &TypeRef,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<CtorUse<'e>> {
        self.ctor_read_by_expected_in(expr, expected, scope, false)
    }

    /// `ctor_read_by_expected`; `builtin` also reads a constructor of the
    /// prelude's sums (the nested-call record of №2599, which judges nothing).
    pub(super) fn ctor_read_by_expected_in<'e>(
        &self,
        expr: &'e Expr,
        expected: &TypeRef,
        scope: &HashMap<String, TypeRef>,
        builtin: bool,
    ) -> Option<CtorUse<'e>> {
        let (func, args) = match &expr.kind {
            ExprKind::Call { func, args, .. } => (&**func, Some(args.as_slice())),
            ExprKind::Ident(_) => (expr, None),
            _ => return None,
        };
        let (variant, qualifier): (&String, Option<&String>) = match &func.kind {
            ExprKind::Ident(name) => (name, None),
            ExprKind::Path(parts) if parts.len() == 2 => (&parts[1], Some(&parts[0])),
            ExprKind::Member { obj, name } => match &obj.kind {
                ExprKind::Ident(q) => (name, Some(q)),
                _ => return None,
            },
            _ => return None,
        };
        if scope.contains_key(variant)
            || scope.contains_key(&super::local_shadow_key(variant))
            || self.sig.fn_decls.contains_key(variant)
            || self.has_visible_module_value(variant, func.span)
        {
            return None;
        }
        let expected = expected.strip_modifiers();
        let TypeRef::Named { path, span, .. } = expected else { return None };
        let simple = path.last()?;
        if qualifier.is_some_and(|q| q != simple) {
            return None;
        }
        // №2599: the owner is the declaration the expected type NAMES (its
        // written path, an import's alias, the reference's file), never the
        // short name alone.
        let td = self.through_type_aliases(self.type_decl_by_reference(path, *span)?, 0);
        if is_prelude_sum(td) && !builtin {
            return None;
        }
        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
        let declared = variants.iter().find(|v| v.name == *variant)?;
        let matches_payload = match (&declared.kind, args) {
            (SumVariantKind::Unit, None) => !td.generics.is_empty(),
            (SumVariantKind::Tuple(fields), Some(args)) =>
                fields.len() == args.len() && args.iter().all(|a| matches!(a, CallArg::Item(_))),
            _ => false,
        };
        if td.assoc_consts.iter().any(|value| &value.name == variant) || !matches_payload {
            return None;
        }
        // The owner is named by its DECLARATION (`td.name`): the written name may
        // be an import's alias or a type alias, which `expected_sum_instance`
        // (through the same declaration) never answers.
        Some(CtorUse { sum: td.name.clone(), variant: variant.clone(), args })
    }

    /// Registry 221.1 №2599: the module path of the file DECLARING `td` (the
    /// identity codegen keys a colliding template by). Empty for a declaration
    /// of no file of this unit (the prelude's sums).
    fn type_decl_module(&self, td: &TypeDecl) -> Vec<String> {
        let modules = self.file_modules.borrow();
        modules.get(&td.span.file_id).cloned().unwrap_or_default()
    }

    /// Registry 221.1 №2599: is `expr` a constructor call of a variant SOME
    /// visible sum declares (the prelude's included), whatever the position
    /// expects? Same shape and shadowing rule as `ctor_read_by_expected_in`.
    fn names_a_variant_ctor<'e>(&self, expr: &'e Expr, scope: &HashMap<String, TypeRef>) -> Option<&'e str> {
        let ExprKind::Call { func, args, .. } = &expr.kind else { return None };
        let variant = match &func.kind {
            ExprKind::Ident(name) => name,
            _ => return None,
        };
        if scope.contains_key(variant)
            || scope.contains_key(&super::local_shadow_key(variant))
            || self.sig.fn_decls.contains_key(variant)
            || self.has_visible_module_value(variant, func.span)
            || !args.iter().all(|a| matches!(a, CallArg::Item(_)))
            || self.variant_owners_here(variant).map_or(true, |owners| owners.is_empty())
        {
            return None;
        }
        Some(variant)
    }

    /// #1517 door 1: a constructor of `expected`'s own sum, its payload against
    /// the instance's field types. `None` = not this door's shape (the caller
    /// goes on as before).
    pub(super) fn variant_ctor_compat(
        &self,
        expr: &Expr,
        expected: &TypeRef,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<Compat> {
        let read_by_expected = self.variant_ctor_use(expr, scope).is_none();
        let ctor = match self
            .variant_ctor_use(expr, scope)
            // №2599: a name the single-owner rule declines is read by the
            // expected instance, and its payload judged by that instance.
            .or_else(|| self.ctor_read_by_expected(expr, expected, scope))
        {
            Some(ctor) => ctor,
            // №2599: a builtin `Ok`/`Some` whose name a user sum shares too. The
            // category comparison then passes the call by its own guessed type
            // and nothing judges its payload (`Ok(Fault(Fault { .. }))` against
            // `Result[Pick[Fault, int], str]`): door 1 of the expected builtin
            // instance, as №2151 reads it for the prelude's own two sums.
            None => return self.builtin_ctor_payload_compat(expr, expected, expr_gs, exp_gs, scope),
        };
        let expected = if ctor.args.is_none() { expected.strip_modifiers() } else { expected };
        let (sum, targs) = self.expected_sum_instance(expected, 0)?;
        if sum != ctor.sum {
            return None;
        }
        let td = if read_by_expected { self.expected_sum_decl(expected, 0)?.0 } else { self.types_get_here(&sum)? };
        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
        let (index, variant) = variants.iter().enumerate().find(|(_, v)| v.name == ctor.variant)?;
        if let Some(args) = ctor.args {
            let verdict = self.payload_against_instance(
                td, &variant.name, args, &targs, expr_gs, exp_gs, scope, read_by_expected);
            // Publish the checked user-sum instance for codegen, including
            // constructors whose payload does not fix every type argument.
            if verdict.is_none() && (read_by_expected || !is_prelude_sum(td)) {
                // A nested constructor whose name several sums share is read by
                // ITS field's type here; the name-based doors cannot (№2599).
                if let Some(frames) = self.ctor_chain_frames(expr, expected, td, &variant.name, args, &targs, scope) {
                    if let Some(refused) = self.judge_ctor_chain(&frames, expr_gs, exp_gs, scope) {
                        return Some(refused);
                    }
                    self.record_ctor_instance_chain(&frames);
                }
            }
            return verdict;
        }
        if targs.is_empty()
            || !matches!(variant.kind, SumVariantKind::Unit)
            || is_prelude_sum(td) && matches!(&expr.kind, ExprKind::Ident(_))
        {
            return None;
        }
        if expr.id.is_set() {
            // Unit variants cannot infer instance arguments from a payload.
            self.resolved_types_buf.borrow_mut().insert(expr.id, super::ResolvedType::Named {
                name: sum.clone(),
                module: self.type_decl_module(td),
                args: targs.iter().map(super::ResolvedType::from_type_ref).collect(),
            });
            self.resolved_variant_ctors_buf.borrow_mut().insert(expr.id, (sum, index));
        }
        Some(Compat::Ok)
    }

    /// №2599: door 1 for a builtin constructor that reached
    /// `variant_ctor_compat` UNRESOLVED -- its name is declared by the prelude's
    /// sum and by a user sum alike. The expected type names the builtin
    /// instance; its payload is judged against that instance, every field (a
    /// nested user constructor is judged by `assignable`'s own consult of this
    /// door). `None` = not this door's shape or nothing to refuse.
    fn builtin_ctor_payload_compat(
        &self,
        expr: &Expr,
        expected: &TypeRef,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<Compat> {
        let ExprKind::Call { func, args, .. } = &expr.kind else { return None };
        let ExprKind::Ident(variant) = &func.kind else { return None };
        if scope.contains_key(variant)
            || scope.contains_key(&super::local_shadow_key(variant))
            || self.sig.fn_decls.contains_key(variant)
            || self.has_visible_module_value(variant, func.span)
            || !matches!(variant.as_str(), "Ok" | "Err" | "Some" | "None")
        {
            return None;
        }
        let expected = expected.strip_modifiers();
        let Some(td) = self.expected_sum_decl(expected, 0).map(|(td, _)| td) else { return None };
        if !is_prelude_sum(td) {
            return None;
        }
        match self.payload_against_instance(td, variant, args, &self.expected_sum_instance(expected, 0)?.1, expr_gs, exp_gs, scope, true) {
            None | Some(Compat::Unknown) => None,
            Some(verdict) => Some(verdict),
        }
    }

    /// The payload of a tuple variant's constructor against the field types of
    /// one instance (`targs` = the instance's type arguments, in declaration
    /// order). `None` = judged, nothing to refuse (the caller goes on as
    /// before); `Some(Unknown)` = not this door's to judge (the count is door
    /// 2's); `Some(Bad)` = a payload value does not fit its field.
    fn payload_against_instance(
        &self,
        td: &TypeDecl,
        variant: &str,
        args: &[CallArg],
        targs: &[TypeRef],
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        judge_all: bool,
    ) -> Option<Compat> {
        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
        let Some(v) = variants.iter().find(|v| v.name == variant) else { return None };
        let SumVariantKind::Tuple(fields) = &v.kind else { return None };
        if fields.len() != args.len() || args.iter().any(|a| !matches!(a, CallArg::Item(_))) {
            // The count is `check_variant_ctor_arity`'s; one reason, one report.
            return Some(Compat::Unknown);
        }
        let subst: HashMap<String, TypeRef> =
            td.generics.iter().map(|g| g.name.clone()).zip(targs.iter().cloned()).collect();
        let params: HashSet<String> = td.generics.iter().map(|g| g.name.clone()).collect();
        for (i, (field, arg)) in fields.iter().zip(args).enumerate() {
            // A name read by the expected instance (№2599) has no door 4:
            // `check_variant_ctor_payload` starts from the same single-owner rule.
            if !judge_all && !typeref_mentions_any(field, &params) {
                // The same type in every instance: door 4's (`check_variant_ctor_payload`).
                continue;
            }
            let want = subst_typeref(field, &subst);
            match self.assignable(arg.expr(), &want, expr_gs, exp_gs, scope) {
                Compat::Ok | Compat::Unknown => {}
                Compat::Bad { found } => {
                    return Some(Compat::Bad {
                        found: self.ctor_found_display(td, variant, fields, targs, i, &found),
                    });
                }
                other => return Some(other),
            }
        }
        None
    }

    /// Registry 221.1 №2599: the constructor chain below a constructor, one
    /// frame per level. `Ok(Fault { .. })` in `Fault(Ok(x))` against
    /// `Pick[Res, Result[Inner, Fault]]` passed wherever another visible sum
    /// declares `Ok` too: the name then names no owner (#962), the builtin
    /// door answers only after a `Bad` the category comparison never gives,
    /// and the nested payload was never compared with `Inner`. Each field's
    /// type names the sum of the value it holds (D478 rule 2) and the same
    /// `payload_against_instance` judges it.
    ///
    /// A loop over an explicit stack, not recursion, with no limit of its
    /// own: the parser already refuses nesting deeper than 512 levels
    /// (`E_NESTING_TOO_DEEP`), and a walk that stopped at a level of its own
    /// accepted a wrong payload below it in silence. The frames are collected
    /// once; judging and recording each run over that list.
    fn ctor_chain_frames<'e>(
        &'e self,
        expr: &'e Expr,
        expected: &'e TypeRef,
        td: &'e TypeDecl,
        variant: &str,
        args: &'e [CallArg],
        targs: &[TypeRef],
        scope: &HashMap<String, TypeRef>,
    ) -> Option<Vec<CtorFrame<'e>>> {
        let fits = |fields: Option<&[TypeRef]>, args: &[CallArg]| {
            fields.is_some_and(|fields| {
                fields.len() == args.len() && args.iter().all(|a| matches!(a, CallArg::Item(_)))
            })
        };
        if !fits(Self::tuple_variant(td, variant), args) {
            return None;
        }
        let mut frames = Vec::new();
        let mut stack = vec![(expr, expected.clone(), td, variant.to_string(), args, targs.to_vec())];
        while let Some((expr, expected, td, variant, args, targs)) = stack.pop() {
            if !fits(Self::tuple_variant(td, &variant), args) {
                continue;
            }
            let subst: HashMap<String, TypeRef> =
                td.generics.iter().map(|g| g.name.clone()).zip(targs.iter().cloned()).collect();
            for (field, arg) in Self::tuple_variant(td, &variant).unwrap().iter().zip(args) {
                let inner = arg.expr();
                let want = subst_typeref(field, &subst);
                let ExprKind::Call { args: inner_args, .. } = &inner.kind else { continue };
                let Some(ctor) = self.ctor_read_by_expected_in(inner, &want, scope, true) else { continue };
                let Some((_, inner_targs)) = self.expected_sum_instance(&want, 0) else { continue };
                let Some(inner_td) = self.expected_sum_decl(&want, 0).map(|(td, _)| td) else { continue };
                stack.push((inner, want, inner_td, ctor.variant, inner_args, inner_targs));
            }
            frames.push(CtorFrame { expr, expected, td, variant, args, targs });
        }
        Some(frames)
    }

    fn tuple_variant<'t>(td: &'t TypeDecl, variant: &str) -> Option<&'t [TypeRef]> {
        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
        match &variants.iter().find(|v| v.name == variant)?.kind {
            SumVariantKind::Tuple(fields) => Some(fields),
            _ => None,
        }
    }

    /// The payload of every frame against its own field types. `None` =
    /// nothing refused.
    fn judge_ctor_chain(
        &self,
        frames: &[CtorFrame<'_>],
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<Compat> {
        for (index, frame) in frames.iter().enumerate() {
            // The root's generic slots were checked by variant_ctor_compat.
            // Its fixed slots are checked there too for an ambiguous owner,
            // or by check_variant_ctor_payload at the argument otherwise.
            // Rechecking them at the call would emit a second diagnostic.
            if index != 0 {
                match self.payload_against_instance(
                    frame.td, &frame.variant, frame.args, &frame.targs,
                    expr_gs, exp_gs, scope, true,
                ) {
                    Some(verdict) if Self::chain_refused(&verdict) => return Some(verdict),
                    Some(_) => continue,
                    None => {}
                }
            }
            // A payload slot that is no sum (`Ok(Err(Fault { .. }))` where the
            // user sum's `Ok` carries a record) was judged by nobody: the builtin
            // door answers only against an expected builtin sum, and `assignable`
            // passes a bare constructor through. A constructor value is an
            // instance of the sum that declares it, never the slot's record,
            // primitive or pointer -- unless the slot names a type parameter of
            // the enclosing generic fn, where nothing is judged (as before).
            let Some(fields) = Self::tuple_variant(frame.td, &frame.variant) else { continue };
            let subst: HashMap<String, TypeRef> =
                frame.td.generics.iter().map(|g| g.name.clone()).zip(frame.targs.iter().cloned()).collect();
            for (i, (field, arg)) in fields.iter().zip(frame.args).enumerate() {
                let value = arg.expr();
                let want_plain = subst_typeref(field, &subst);
                let want = want_plain.strip_modifiers();
                // A slot naming a type parameter of the enclosing generic fn
                // is judged by nobody, as before -- read AFTER the substitution:
                // a sum's `T` the instance filled (`Pick[Res, ..]`) is `Res` here
                // whatever the fn's own parameters are called.
                if typeref_mentions_any(&want_plain, exp_gs) {
                    continue;
                }
                // A slot that is a sum (through its aliases) is the walk's own,
                // and so its count of payload values. One that takes a value of
                // another shape is `assignable`'s: a newtype, a protocol (a
                // constructor value of a conforming sum is not refused by the
                // fact that it is a constructor), a type set, an effect, an
                // opaque, and the erased top type `any`.
                if self.expected_sum_decl(want, 0).is_some() {
                    continue;
                }
                let declared = match want {
                    TypeRef::Named { path, span, generics, .. } => {
                        if path.len() == 1 && path[0] == "any" && generics.is_empty() {
                            continue;
                        }
                        self.type_decl_by_reference(path, *span)
                    }
                    _ => None,
                };
                if matches!(
                    declared.map(|td| &td.kind),
                    Some(TypeDeclKind::Newtype(_) | TypeDeclKind::Protocol { .. }
                        | TypeDeclKind::TypeSet(_) | TypeDeclKind::Effect(_)
                        | TypeDeclKind::Opaque | TypeDeclKind::Alias(_))
                ) {
                    continue;
                }
                let Some(variant) = self.names_a_variant_ctor(value, scope) else { continue };
                let found = self
                    .infer_expr_type(value, scope)
                    .map(|t| typeref_display(&t))
                    .unwrap_or_else(|| format!("a `{variant}` constructor"));
                return Some(Compat::Bad {
                    found: self.ctor_found_display(frame.td, &frame.variant, fields, &frame.targs, i, &found),
                });
            }
        }
        None
    }

    /// Does a `Compat` refuse (anything but a pass and door 2's "not mine")?
    fn chain_refused(verdict: &Compat) -> bool {
        !matches!(verdict, Compat::Ok | Compat::Unknown)
    }

    /// Registry 221.1 №2599: the instance a generic sum's constructor builds,
    /// written for codegen -- and, down the chain, the instance of every
    /// directly nested constructor (`Fault(Ok(x))` in
    /// `Pick[Res, Result[Inner, Fault]]`: `Pick[Res, Result[Inner, Fault]]` for
    /// the call, `Result[Inner, Fault]` for the `Ok`). Codegen's own inference
    /// reads the nested call's payload (`x`: `Inner`) and names the builtin
    /// `Result[Inner, str]`, or the user sum that first declares the name; the
    /// checker's verdict is the one that knows the position. An inner generic
    /// fn keeps its type parameters (`Pick[T, Result[T, Fault]]`) for codegen
    /// to specialize per instance. Never overwrites: an entry is written once,
    /// by the innermost position. Even a name with one owner can need the
    /// position to fix generic parameters absent from the payload.
    fn record_ctor_instance_chain(&self, frames: &[CtorFrame<'_>]) {
        for frame in frames {
            if frame.td.generics.is_empty() || !frame.expr.id.is_set() {
                continue;
            }
            let written = super::ResolvedType::from_type_ref(&frame.expected);
            // The identity the DECLARATION names. A reference written through an
            // import's alias (`Box as LeftBox`) or a type alias of an instance
            // lowers to the alias's own name, which codegen has no template
            // under (No.1030: the colliding sum behind it is then looked up by
            // its bare name and stops the compile). A BARE name some other file
            // declares too is written with its declaring module as well: the
            // file reading the constructor may not see that name at all. A name
            // of one declaration keeps what the reference wrote, as before.
            let owner = self.type_decl_module(frame.td);
            let needs_identity = match &written {
                super::ResolvedType::Named { name, module, .. } => {
                    *name != frame.td.name
                        || (module.is_empty()
                            && !owner.is_empty()
                            && self.colliding_type_names.contains(&frame.td.name))
                }
                _ => false,
            };
            let identity = || super::ResolvedType::Named {
                name: frame.td.name.clone(),
                module: owner,
                args: frame.targs.iter().map(super::ResolvedType::from_type_ref).collect(),
            };
            // Never overwrites a verdict -- except the written form of THIS call,
            // recorded by an earlier door before the position's type was known.
            let replace_written = {
                let resolved = self.resolved_types_buf.borrow();
                match resolved.get(&frame.expr.id) {
                    Some(super::ResolvedType::Named { name, module, .. }) => {
                        *name != frame.td.name && module.is_empty() && needs_identity
                    }
                    Some(_) => false,
                    None => true,
                }
            };
            if replace_written {
                self.resolved_types_buf.borrow_mut().insert(frame.expr.id, if needs_identity { identity() } else { written });
            }
        }
    }
    /// №2151: a bare `Ok`/`Err`/`Some`/`None` call that D478 rule 2 reads by the
    /// expected builtin sum (`expected_builtin_variant_sum`), one owner of the
    /// name or several. `assignable_no_mono` answers for such a call only with
    /// its payload's verdict against that instance, so a `Bad` the return door
    /// (`check_return_compat`, #959) sees here is a precise one, to report.
    pub(super) fn is_builtin_ctor_read_by_expected(
        &self,
        expr: &Expr,
        expected: &TypeRef,
        scope: &HashMap<String, TypeRef>,
    ) -> bool {
        self.expected_builtin_variant_sum(expr, expected, scope).is_some()
    }

    /// №2151: door 1 for a bare constructor of a builtin sum whose name MORE
    /// THAN ONE visible sum declares (a file's own `Verdict.Ok` beside
    /// `Result.Ok`). `variant_ctor_use` names no owner there (#962), so door 1
    /// is silent; D478 rule 2 reads the call by the position's expected sum
    /// (№1966), and then the payload is that instance's to judge, as in the
    /// single-owner case. `Ok` = nothing to refuse (fits, no call, or a count
    /// that is door 2's); the payload's own verdict (`Bad`, `Narrowing`,
    /// `OutOfRange`) is returned as door 1 would.
    pub(super) fn shared_builtin_ctor_payload_compat(
        &self,
        expr: &Expr,
        expected: &TypeRef,
        expr_gs: &GenericScope,
        exp_gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
    ) -> Compat {
        let ExprKind::Call { func, args, .. } = &expr.kind else { return Compat::Ok };
        let ExprKind::Ident(variant) = &func.kind else { return Compat::Ok };
        let Some((sum, targs)) = self.expected_sum_instance(expected, 0) else { return Compat::Ok };
        let Some(td) = self.types_get_here(&sum) else { return Compat::Ok };
        match self.payload_against_instance(td, variant, args, &targs, expr_gs, exp_gs, scope, false) {
            None | Some(Compat::Unknown) => Compat::Ok,
            Some(v) => v,
        }
    }

    /// How a refused constructor is named in the position's `E7301`: the
    /// instance its payload would build (`Option[int]`) when the refused field is
    /// one bare type parameter, else the constructor with the payload's type
    /// (`Shape.Sq(int, str)` style, the refused slot spelled `found`).
    fn ctor_found_display(
        &self,
        td: &TypeDecl,
        variant: &str,
        fields: &[TypeRef],
        targs: &[TypeRef],
        slot: usize,
        found: &str,
    ) -> String {
        if let TypeRef::Named { path, generics, .. } = &fields[slot] {
            if path.len() == 1 && generics.is_empty() {
                if let Some(pos) = td.generics.iter().position(|g| g.name == path[0]) {
                    let shown: Vec<String> = targs
                        .iter()
                        .enumerate()
                        .map(|(i, t)| if i == pos { found.to_string() } else { typeref_display(t) })
                        .collect();
                    return format!("{}[{}]", td.name, shown.join(", "));
                }
            }
        }
        let shown: Vec<String> = fields
            .iter()
            .enumerate()
            .map(|(i, f)| if i == slot { found.to_string() } else { typeref_display(f) })
            .collect();
        format!("{}.{}({})", td.name, variant, shown.join(", "))
    }

    /// A resolved unit variant carries no payload graph.
    pub(super) fn is_unit_variant_value(
        &self,
        expr: &Expr,
        scope: &HashMap<String, TypeRef>,
    ) -> bool {
        let Some(ctor) = self.variant_ctor_use(expr, scope) else { return false };
        if ctor.args.is_some() {
            return false;
        }
        let Some(td) = self.types_get_here(&ctor.sum) else { return false };
        let TypeDeclKind::Sum(variants) = &td.kind else { return false };
        variants.iter().any(|variant| {
            variant.name == ctor.variant && matches!(variant.kind, SumVariantKind::Unit)
        })
    }

    /// #1517 door 2: the payload count of a tuple variant's constructor, and a
    /// unit variant called with values.
    pub(super) fn check_variant_ctor_arity(
        &self,
        expr: &Expr,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(ctor) = self.variant_ctor_use(expr, scope) else { return };
        let Some(args) = ctor.args else { return };
        let Some(td) = self.types_get_here(&ctor.sum) else { return };
        let TypeDeclKind::Sum(variants) = &td.kind else { return };
        let Some(v) = variants.iter().find(|v| v.name == ctor.variant) else { return };
        let want = match &v.kind {
            SumVariantKind::Tuple(fields) => fields.len(),
            SumVariantKind::Unit if !args.is_empty() => 0,
            _ => return,
        };
        if args.iter().any(|a| matches!(a, CallArg::Spread(_))) || args.len() == want {
            return;
        }
        errors.push(Diagnostic::new(arity_message(&ctor.sum, &ctor.variant, want, args.len()), expr.span));
    }

    /// #1645 door 4: each payload value whose field names no type parameter of
    /// the sum, against that field -- in every position, an expected type or not.
    pub(super) fn check_variant_ctor_payload(
        &self,
        expr: &Expr,
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(ctor) = self.variant_ctor_use(expr, scope) else { return };
        let Some(args) = ctor.args else { return };
        let Some(td) = self.types_get_here(&ctor.sum) else { return };
        let TypeDeclKind::Sum(variants) = &td.kind else { return };
        let Some(v) = variants.iter().find(|v| v.name == ctor.variant) else { return };
        let SumVariantKind::Tuple(fields) = &v.kind else { return };
        if fields.len() != args.len() || args.iter().any(|a| !matches!(a, CallArg::Item(_))) {
            // The count is door 2's.
            return;
        }
        let params: HashSet<String> = td.generics.iter().map(|g| g.name.clone()).collect();
        for (field, arg) in fields.iter().zip(args) {
            if typeref_mentions_any(field, &params) {
                // Its type is the instance's: door 1 judges it where one is expected.
                continue;
            }
            let value = arg.expr();
            let shown = typeref_display(field);
            let what = format!("the payload of `{}.{}`", ctor.sum, ctor.variant);
            match self.assignable(value, field, gs, gs, scope) {
                Compat::Ok | Compat::Unknown => {}
                Compat::Bad { found } => errors.push(Diagnostic::new(
                    format!("[E7301] cannot pass value of type `{found}` as {what} of type `{shown}`"),
                    value.span,
                )),
                Compat::OutOfRange { msg } => {
                    errors.push(Diagnostic::new(literal_exact::literal_diag(&msg), value.span))
                }
                Compat::Narrowing { from, to } => errors.push(Diagnostic::new(
                    format!(
                        "[E_IMPLICIT_NARROWING] cannot pass value of type `{from}` as {what} of \
                         type `{to}` — {}; use an explicit `... as {to}` cast",
                        numeric_change::numeric_change_why(&from, &to),
                    ),
                    value.span,
                )),
                Compat::CoerceConflict { msg } => errors.push(Diagnostic::new(msg, value.span)),
                Compat::FnDoor { msg } => errors.push(Diagnostic::new(msg, value.span)),
                Compat::RecordLit { faults } => {
                    errors.extend(faults)
                }
            }
        }
    }

    /// Registry 221.1 №971, the constructor-call door (plan 279 P31): the name
    /// a bare call constructs by must name something this file can see. Every
    /// door above starts with `types_get_here(&ctor.sum)` and returns on
    /// `None`, and the identifier walker lets every UpperCamelCase name
    /// through (its "a cross-file type arrives undeclared" conservatism) --
    /// so `Box(300)` and `Box[int](300)` with no `type Box` anywhere passed
    /// `check` and died in the C compiler on an undeclared identifier. The
    /// callee is an annotation position like any other (#971's own test,
    /// `annotation_type_name_visible`) unless it is a function or a visible
    /// value the call goes through.
    pub(super) fn check_ctor_callee_declared(
        &self,
        expr: &Expr,
        gs: &GenericScope,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let ExprKind::Call { func, trailing, .. } = &expr.kind else { return };
        let (name, span) = match &func.kind {
            ExprKind::Ident(n) => (n, func.span),
            ExprKind::TurboFish { base, .. } => match &base.kind {
                ExprKind::Ident(n) => (n, base.span),
                _ => return,
            },
            _ => return,
        };
        // D43 and D512 share a Call node. A record literal never reaches
        // this check, and a record declaration cannot bind a callback.
        if trailing.is_some()
            && self.sig.bare_fn_decls(name, span).is_none()
            && !scope.contains_key(name)
            && !self.variant_name_visible_here(name)
            && matches!(self.types_get_here(name).map(|td| &td.kind), Some(TypeDeclKind::Record(_)))
        {
            errors.push(Diagnostic::new(
                format!("[E_CALL_NOT_CALLABLE] `{name}` names a record type here. A trailing block requires a callable value."),
                span,
            ));
            return;
        }
        // The identifier walker's own line: a SCREAMING_SNAKE name is a
        // constant and already refused there when unknown (#882).
        if !name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
            return;
        }
        let screaming = name.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            && name.contains('_');
        if screaming {
            return;
        }
        // The UpperCamelCase names of the capability pass's builtin table.
        if matches!(name.as_str(), "Detach" | "Fail" | "RuntimeError") {
            return;
        }
        if self.sig.fn_decls.contains_key(name)
            || scope.contains_key(name)
            || matches!(self.module_value_ident_type(name, span), Some(TypeRef::Func { .. }))
            || self.annotation_type_name_visible(name, gs)
        {
            return;
        }
        errors.push(Self::unknown_annotation_type_diag(name, span));
    }

    /// Registry 221.1 №2347 (D478 rule 3): is `td` a type the file `file` reads
    /// in scope? By what the resolver made visible to THAT file, never by a
    /// name two files happen to share:
    /// * declared in the reading file;
    /// * made visible by the reading file's own direct imports
    ///   (`PeerFile::imported_item_names`: a whole-module import, a selective
    ///   list or a re-export names it -- a sum the import does not name stays
    ///   out, whatever folder it lives in);
    /// * declared in a peer of the module the reading file belongs to: a
    ///   folder-module is the files of ONE directory declaring ONE `module`
    ///   (07-modules.md "Folder-module = Go-style peers"; the resolver's own
    ///   predicate, imports.rs "entry-folder-module peer collection"), loaded
    ///   as the root or imported. A peer whose `#cfg` is inactive is never
    ///   loaded, so it is not in the tables.
    /// A `priv(file)` sum is its own file's alone (D307). Nothing else counts:
    /// `variant_owners` is unit-wide, and a private `Empty` of some std module
    /// must not make a file's own `Empty` look shared (№1030). The prelude's
    /// sums are in scope everywhere and are added by `shared_variant_sums`
    /// (`is_prelude_sum`); a sum of another embedded source with no file of
    /// its own (`OnceState` of the builtin signatures) does not count: the
    /// checker has no visibility model for it and reads its name
    /// file-locally, as before this door.
    pub(super) fn type_in_scope_of(&self, td: &'a TypeDecl, file: crate::diag::FileId) -> bool {
        if td.span.file_id == file {
            return true;
        }
        if td.file_private {
            return false;
        }
        if self
            .file_imported_names
            .get(&file)
            .is_some_and(|names| names.contains(&td.name))
        {
            return true;
        }
        let same_module = |a: &crate::diag::FileId, b: &crate::diag::FileId| {
            self.module_value_files.get(a).is_some_and(|name| self.module_value_files.get(b) == Some(name))
                && match (self.file_paths.get(a), self.file_paths.get(b)) {
                    (Some(a), Some(b)) => a.parent() == b.parent(),
                    _ => false,
                }
        };
        same_module(&td.span.file_id, &file)
    }

    /// The sums IN SCOPE for `file` that declare `name` as a variant of the
    /// written form -- a unit variant for a bare name, a tuple variant of
    /// `args.len()` fields for a call -- sorted by name and one per name: the
    /// file's own, the ones its imports name, its module's peers' and the
    /// prelude's (`type_in_scope_of`). Empty when the name is no variant or no
    /// owner is in scope. One filter for the D478 rule 3 door
    /// (`shared_variant_sums`) and for the rule 1 reading of a bare name
    /// (`infer_expr_type`, №2391).
    pub(super) fn visible_variant_sums(&self, name: &str, args: Option<&[CallArg]>, file: crate::diag::FileId) -> Vec<&'a TypeDecl> {
        let mut sums: Vec<&'a TypeDecl> = self
            .variant_owners_here(name)
            .unwrap_or_default()
            .into_iter()
            // D26 prelude (07-modules.md "Prelude — без `import`"): `Option`,
            // `Result`, `Some`, `None`, `Ok`, `Err` are in scope in every file.
            .filter(|td| self.type_in_scope_of(td, file) || is_prelude_sum(td))
            .filter(|td| match &td.kind {
                TypeDeclKind::Sum(variants) => variants.iter().any(|v| match (&v.kind, args) {
                    (SumVariantKind::Unit, None) => v.name == name,
                    (SumVariantKind::Tuple(fields), Some(args)) => {
                        v.name == name
                            && fields.len() == args.len()
                            && args.iter().all(|a| matches!(a, CallArg::Item(_)))
                    }
                    _ => false,
                }),
                _ => false,
            })
            .collect();
        sums.sort_by(|a, b| a.name.cmp(&b.name));
        // One sum once: the same name may be declared by a file and again by an
        // embedded registry source (the prelude's `Option` and the builtin one).
        sums.dedup_by(|a, b| a.name == b.name);
        sums
    }

    /// Registry 221.1 №2347 (D478 rule 3, plan 296 observations 36 and 57): a
    /// binding with NO declared type whose value is a bare variant name that
    /// more than one sum in scope declares (`type Color enum Red | Green`
    /// beside `type Signal enum Red | Amber`, `ro c = Red`). The expected type
    /// is what reads a shared name (D478 rule 2, №1966), and a binding without
    /// an annotation has none -- the name used to fall to `infer_expr_type`'s
    /// last resort, which picks the alphabetically first sum: one of two, in
    /// silence. The name must be qualified (`Color.Red`). The elements of a
    /// bare array or tuple literal are judged the same way: they declare no
    /// element type either. An argument of a call is not walked: its parameter
    /// declares its type.
    pub(super) fn check_shared_variant_unqualified(
        &self,
        value: &Expr,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        self.check_shared_variant_unqualified_in(value, scope, errors, 0, false);
    }

    /// D478 does not count assignments as a declared expected position.
    /// The binding's type still checks compatibility after selecting a constructor.
    pub(super) fn check_shared_unit_assignment(
        &self, value: &Expr, scope: &HashMap<String, TypeRef>, errors: &mut Vec<Diagnostic>,
    ) {
        self.check_shared_variant_unqualified_in(value, scope, errors, 0, true);
    }

    fn check_shared_variant_unqualified_in(
        &self,
        value: &Expr,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
        depth: u8,
        assignment: bool,
    ) {
        if depth > 32 {
            return;
        }
        let (name, args) = match &value.kind {
            ExprKind::Ident(name) => (name, None),
            ExprKind::Call { func, args, .. } if !assignment => match &func.kind {
                ExprKind::Ident(name) => (name, Some(args.as_slice())),
                _ => return,
            },
            ExprKind::ArrayLit(items) => {
                for item in items {
                    match item {
                        ArrayElem::Item(item) | ArrayElem::Spread(item) => {
                            self.check_shared_variant_unqualified_in(item, scope, errors, depth + 1, assignment);
                        }
                    }
                }
                return;
            }
            ExprKind::TupleLit(items) => {
                for item in items {
                    self.check_shared_variant_unqualified_in(item, scope, errors, depth + 1, assignment);
                }
                return;
            }
            _ => return,
        };
        let shadowed = scope.contains_key(name)
            || scope.contains_key(&super::local_shadow_key(name))
            || self.has_visible_module_value(name, value.span)
            || self.sig.bare_fn_decls(name, value.span).is_some()
            || self.types_get_here(name).is_some();
        if shadowed {
            return;
        }
        let sums = self.visible_variant_sums(name, args, value.span.file_id);
        // #2541, D478 rule 1: a unit variant identifies its owner even
        // when it cannot supply the generic arguments (#1610). Keep the
        // declaration separate from the as-yet unknown instance type.
        if let [owner] = sums.as_slice() {
            if !assignment && args.is_none() && value.id.is_set() {
                if let TypeDeclKind::Sum(variants) = &owner.kind {
                    if let Some(idx) = variants.iter().position(|v| v.name == *name) {
                        self.resolved_variant_ctors_buf.borrow_mut()
                            .insert(value.id, (owner.name.clone(), idx));
                    }
                }
            }
            return;
        }
        if sums.is_empty() {
            return;
        }
        // Sorted by visible_variant_sums, independent of declaration order.
        let names: Vec<&str> = sums.iter().map(|td| td.name.as_str()).collect();
        let qualified: Vec<String> = sums.iter().map(|td| format!("`{}.{}`", td.name, name)).collect();
        let position = if assignment {
            "this assignment is not a declared expected-type position"
        } else {
            "this binding has no declared type to choose by"
        };
        errors.push(Diagnostic::new(
            format!(
                "[E_AMBIGUOUS_VARIANT] variant name `{name}` is declared by more than one sum in scope ({}) \
                 and {position}: qualify it as `Type.Variant` -- {} (D478)",
                names.join(", "),
                qualified.join(" or "),
            ),
            value.span,
        ));
    }

    /// #1517 door 3: `ro x = None` -- a binding with no declared type whose
    /// value is a generic sum's constructor leaving a parameter unfixed (its
    /// payload does not mention it and it has no default).
    pub(super) fn check_untyped_variant_ctor(
        &self,
        value: &Expr,
        binding: &str,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) {
        let Some(ctor) = self.variant_ctor_use(value, scope) else { return };
        let Some(td) = self.types_get_here(&ctor.sum) else { return };
        if td.generics.is_empty() {
            return;
        }
        let TypeDeclKind::Sum(variants) = &td.kind else { return };
        let Some(v) = variants.iter().find(|v| v.name == ctor.variant) else { return };
        let fields: &[TypeRef] = match &v.kind {
            SumVariantKind::Tuple(fields) => fields,
            SumVariantKind::Unit => &[],
            SumVariantKind::Record(_) => return,
        };
        // A wrong count is door 2's.
        if ctor.args.map_or(0, |a| a.len()) != fields.len() {
            return;
        }
        let open: Vec<&str> = td
            .generics
            .iter()
            .filter(|g| g.default.is_none())
            .filter(|g| {
                let one: HashSet<String> = std::iter::once(g.name.clone()).collect();
                !fields.iter().any(|f| typeref_mentions_any(f, &one))
            })
            .map(|g| g.name.as_str())
            .collect();
        if open.is_empty() {
            return;
        }
        let params: Vec<&str> = td.generics.iter().map(|g| g.name.as_str()).collect();
        errors.push(Diagnostic::new(
            format!(
                "[E_VARIANT_CTOR_UNTYPED] `{}` has no type to take here: nothing fixes {} of `{}[{}]` -- \
                 `{}` has no declared type and the constructor's payload does not mention {}. \
                 Declare the type: `ro {} {}[...] = ...` (a binding's type comes from its value, \
                 never from a later use: D55, D88)",
                ctor.variant,
                open.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", "),
                td.name,
                params.join(", "),
                binding,
                if open.len() == 1 { "it" } else { "them" },
                binding,
                td.name,
            ),
            value.span,
        ));
    }
}
