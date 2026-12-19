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
                    || self.sig.fn_decls.contains_key(name)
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

    /// The sum an expected type names, through plain aliases, with its type
    /// arguments (defaults filled in, D88). `None` for anything else.
    fn expected_sum_instance(&self, expected: &TypeRef, depth: u8) -> Option<(String, Vec<TypeRef>)> {
        let TypeRef::Named { path, generics, .. } = expected else { return None };
        let name = path.last()?;
        let td = self.types_get_here(name)?;
        match &td.kind {
            TypeDeclKind::Sum(_) => {
                let mut args = generics.clone();
                for g in td.generics.iter().skip(args.len()) {
                    args.push(g.default.clone()?);
                }
                (args.len() == td.generics.len()).then(|| (name.clone(), args))
            }
            TypeDeclKind::Alias(target) if depth < 8 && td.generics.is_empty() => {
                self.expected_sum_instance(target, depth + 1)
            }
            _ => None,
        }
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
        let Some(ctor) = self.variant_ctor_use(expr, scope) else { return false };
        ctor.args.is_some()
            && self.expected_sum_instance(expected, 0).is_some_and(|(sum, _)| sum == ctor.sum)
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
        let ctor = self.variant_ctor_use(expr, scope)?;
        let expected = if ctor.args.is_none() { expected.strip_modifiers() } else { expected };
        let (sum, targs) = self.expected_sum_instance(expected, 0)?;
        if sum != ctor.sum {
            return None;
        }
        let td = self.types_get_here(&sum)?;
        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
        let (index, variant) = variants.iter().enumerate().find(|(_, v)| v.name == ctor.variant)?;
        if let Some(args) = ctor.args {
            return self.payload_against_instance(td, &variant.name, args, &targs, expr_gs, exp_gs, scope);
        }
        if targs.is_empty()
            || !matches!(&expr.kind, ExprKind::Path(_) | ExprKind::Member { .. })
            || !matches!(variant.kind, SumVariantKind::Unit)
        {
            return None;
        }
        if expr.id.is_set() {
            // A qualified unit variant has no arguments from which to infer the instance.
            self.resolved_types_buf.borrow_mut().insert(expr.id, super::ResolvedType::Named {
                name: sum.clone(),
                module: Vec::new(),
                args: targs.iter().map(super::ResolvedType::from_type_ref).collect(),
            });
            self.resolved_variant_ctors_buf.borrow_mut().insert(expr.id, (sum, index));
        }
        Some(Compat::Ok)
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
            if !typeref_mentions_any(field, &params) {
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
        match self.payload_against_instance(td, variant, args, &targs, expr_gs, exp_gs, scope) {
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
                    errors.extend(faults.into_iter().map(|(m, s)| Diagnostic::new(m, s)))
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
        let ExprKind::Call { func, .. } = &expr.kind else { return };
        let (name, span) = match &func.kind {
            ExprKind::Ident(n) => (n, func.span),
            ExprKind::TurboFish { base, .. } => match &base.kind {
                ExprKind::Ident(n) => (n, base.span),
                _ => return,
            },
            _ => return,
        };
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
        self.check_shared_variant_unqualified_in(value, scope, errors, 0);
    }

    fn check_shared_variant_unqualified_in(
        &self,
        value: &Expr,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
        depth: u8,
    ) {
        if depth > 32 {
            return;
        }
        let (name, args) = match &value.kind {
            ExprKind::Ident(name) => (name, None),
            ExprKind::Call { func, args, .. } => match &func.kind {
                ExprKind::Ident(name) => (name, Some(args.as_slice())),
                _ => return,
            },
            ExprKind::ArrayLit(items) => {
                for item in items {
                    match item {
                        ArrayElem::Item(item) | ArrayElem::Spread(item) => {
                            self.check_shared_variant_unqualified_in(item, scope, errors, depth + 1);
                        }
                    }
                }
                return;
            }
            ExprKind::TupleLit(items) => {
                for item in items {
                    self.check_shared_variant_unqualified_in(item, scope, errors, depth + 1);
                }
                return;
            }
            _ => return,
        };
        let shadowed = scope.contains_key(name)
            || scope.contains_key(&super::local_shadow_key(name))
            || self.has_visible_module_value(name, value.span)
            || self.sig.fn_decls.contains_key(name)
            || self.types_get_here(name).is_some();
        if shadowed {
            return;
        }
        let sums = self.visible_variant_sums(name, args, value.span.file_id);
        // #2541, D478 rule 1: a unit variant identifies its owner even
        // when it cannot supply the generic arguments (#1610). Keep the
        // declaration separate from the as-yet unknown instance type.
        if let [owner] = sums.as_slice() {
            if args.is_none() && value.id.is_set() {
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
        errors.push(Diagnostic::new(
            format!(
                "[E_AMBIGUOUS_VARIANT] variant name `{name}` is declared by more than one sum in scope ({}) \
                 and this binding has no declared type to choose by: qualify it as `Type.Variant` -- {} (D478)",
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
