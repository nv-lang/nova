//! Registry 221.1 #971: a type name in an ANNOTATION must be visible from here.
//!
//! [INV-PROPERTY: neg/p971_undeclared_type_return_neg, neg/p971_undeclared_type_param_neg]
//! Before this check `walk_typeref` ended its `TypeRef::Named` arm with
//! "unknown name -- not our business (name-resolution)" and returned: any name
//! that was not in the arity table became an opaque nominal type, and every
//! check in that position went quiet -- `fn takes(v Vecc[int]) -> int => 1`
//! accepted `takes(42)` and printed `1`. Plan 173 F.5 had already closed the
//! same excuse for the record literal (`[E_UNKNOWN_TYPE]`); this is the same
//! door in the annotation positions (parameter, return, field, local, generic
//! argument, `extern` signature, alias, bound), reached through every form of
//! `TypeRef` because `walk_typeref` recurses through all twelve.
//!
//! The visibility test is the record literal's, plus what an annotation can
//! name and a literal cannot: a primitive, a well-known protocol alias in a
//! bound (`[T Ord]`), and a type variable that a BOUND introduces -- D355 §1,
//! `fn[I Next[T]] I @fold`: "`T₁,…,Tₙ` are inferred from the bound, no need to
//! declare them", and `02-types.md` forbids declaring them explicitly
//! (`E_UNUSED_PREFIX_TYPEVAR`). Without the last one the draft of 2026-09-06
//! measured 6512 false refusals out of 6539 on `std/src`.

use super::*;

/// Effects available by bare name in a row (D2/D26/D62, D50).
/// D26 keeps Trace ambient, and D50/D172 removed Blocking.
pub(crate) const BUILTIN_EFFECT_NAMES: &[&str] = &[
    "Fail", "Io", "Net", "Db", "Fs", "Time", "Random", "Log", "Ask", "Alloc", "Detach",
];

/// The ONE list of primitive type names (#971 step zero). Before it there were
/// four copies that disagreed: `is_primitive_type_name` (15), the arity table
/// seed in `TypeCheckCtx::build` (15), `is_primitive_scalar_type_name` (14, no
/// `uint`) and the bound check's local list (17, with `any`/`never`).
///
/// `any` and `never` are deliberately NOT here: they are the referential top
/// and bottom types (`arity_exempt`), not primitives, and every site that
/// accepts them names them itself -- the bound check in
/// `check_generic_bound_declarations` keeps them explicitly.
pub(crate) const PRIMITIVE_TYPE_NAMES: &[&str] = &[
    "int", "i8", "i16", "i32", "i64",
    "u8", "u16", "u32", "u64", "uint",
    "f32", "f64", "bool", "char", "str",
];

/// Well-known std protocol aliases (D237 renames and their partners). They are
/// accepted as bound names without a declaration in the CU; before #971 this
/// list lived as a local of `check_generic_bound_declarations` only.
pub(crate) const STDLIB_PROTOCOL_ALIASES: &[&str] = &[
    "Ord", "Eq", "ToStr", "TryFrom", "TryInto",
    "Hash", "Display", "Equal", "Compare", "Clone", "Debug",
    "Iterable", "From", "Into",
];

/// Language types with no `.nv` declaration anywhere: the channel capability
/// halves of D91 (`06-concurrency.md`, "capability-split на `ChanWriter[T]` /
/// `ChanReader[T]`"), which `Channel[T].new(cap)` returns. `Channel` itself is
/// an `external type` in std and resolves like any declared type.
const LANGUAGE_INTRINSIC_TYPES: &[&str] = &["ChanReader", "ChanWriter"];

fn unique_effect_row_decl<'a>(mut candidates: impl Iterator<Item = &'a TypeDecl>) -> Option<&'a TypeDecl> {
    let first = candidates.next()?;
    candidates.all(|decl| decl.span == first.span).then_some(first)
}

impl<'a> TypeCheckCtx<'a> {
    /// #971: `name` (the last path segment of a `TypeRef::Named`) is a type a
    /// reader can see from the current file. Called where the arity table has
    /// no entry -- the place that used to return in silence.
    pub(super) fn annotation_type_name_visible(&self, name: &str, gs: &GenericScope) -> bool {
        name == "Self"
            || gs.contains_key(name)
            || arity_exempt(name)
            || PRIMITIVE_TYPE_NAMES.contains(&name)
            || STDLIB_PROTOCOL_ALIASES.contains(&name)
            || LANGUAGE_INTRINSIC_TYPES.contains(&name)
            || self.types_get_here_contains(name)
            || self.variant_name_visible_here(name)
    }

    /// D355 §1: a name used as an ARGUMENT of a bound (`T` in `fn[I Next[T]]`,
    /// `E` in `Vec[T consume Cleanup[E]]`) and not otherwise visible is a type
    /// variable the bound introduces. Put it into `gs` so the annotation check
    /// sees it as what it is. A name that IS visible (`int`, a declared type)
    /// stays a type -- this only adds what would otherwise be unknown.
    pub(super) fn add_bound_introduced_vars(
        &self,
        generics: &[GenericParam],
        gs: &mut GenericScope,
    ) {
        for g in generics {
            for b in &g.bounds {
                let TypeRef::Named { generics: args, span, .. } = b else { continue };
                let mut names: HashSet<String> = HashSet::new();
                for a in args {
                    Self::collect_named_idents(a, &mut names);
                }
                let mut names: Vec<String> = names.into_iter().collect();
                names.sort();
                for n in names {
                    if self.arity_get_here(&n).is_some() || self.annotation_type_name_visible(&n, gs) {
                        continue;
                    }
                    let mut param = GenericParam::unbounded(n.clone(), *span);
                    param.origin = GenericOrigin::InferredBound;
                    gs.insert(n, param);
                }
            }
        }
    }

    /// D61/D493: reject entries whose resolved kind is a value type.
    /// Unknown or deferred heads are left to name resolution. Aliases are
    /// unfolded only to prove a non-effect kind, never to rewrite a row.
    fn known_non_effect(&self, ty: &TypeRef, gs: &GenericScope, depth: usize) -> bool {
        let TypeRef::Named { path, generics, span } = ty else { return true };
        let Some((name, qualifier)) = path.split_last() else { return false };
        let name = self.written_effect_name(name, *span);
        if qualifier.is_empty() {
            if let Some(param) = gs.get(name) {
                return !is_row_var(param) && param.origin != GenericOrigin::InferredBound;
            }
            if crate::strict_effects::MARKER_EFFECTS.contains(&name) || matches!(name, "Fail" | "Detach") {
                return false;
            }
            if name == "Effect"
                || PRIMITIVE_TYPE_NAMES.contains(&name)
                || LANGUAGE_INTRINSIC_TYPES.contains(&name)
                || matches!(name, "any" | "never" | "Never")
            {
                return true;
            }
        }

        let Some(decl) = self.visible_row_type_decl(name, qualifier, *span) else { return false };
        match &decl.kind {
            TypeDeclKind::Effect(_) => false,
            TypeDeclKind::Alias(target) => {
                if depth == 8 || decl.generics.len() != generics.len() {
                    return false;
                }
                let subst = decl.generics.iter().zip(generics)
                    .map(|(param, arg)| (param.name.clone(), arg.clone()))
                    .collect();
                self.known_non_effect(&subst_typeref(target, &subst), gs, depth + 1)
            }
            _ => true,
        }
    }

    /// The alias pass keeps declaration names in the AST. Import lookup
    /// starts with the public spelling, including for renamed re-exports.
    fn written_effect_name<'b>(&'b self, name: &'b str, at: Span) -> &'b str {
        self.import_alias_refs.get(&at)
            .filter(|reference| reference.member_renamed && reference.name == name)
            .map_or(name, |reference| reference.alias.as_str())
    }

    /// A named receiver without an argument list uses the parameters of
    /// its own declaration. Explicit carrier brackets already supply the
    /// method's bindings, possibly under different names.
    pub(super) fn add_bare_receiver_params(&self, receiver: &Receiver, scope: &mut GenericScope) {
        if receiver.receiver_ty.is_some() || !receiver.generics.is_empty()
            || scope.contains_key(&receiver.type_name)
        {
            return;
        }
        let name = self.written_effect_name(&receiver.type_name, receiver.span);
        if let Some(decl) = self.visible_row_type_decl(name, &[], receiver.span) {
            for param in &decl.generics {
                scope.entry(param.name.clone()).or_insert_with(|| param.clone());
            }
        }
    }

    /// D289: a bare import binds a namespace prefix, and only a selective
    /// import binds a bare member. Follow the resolver's actual file edges,
    /// including each facade's own export edges and public spellings.
    fn visible_row_type_decl(&self, name: &str, qualifier: &[String], at: Span) -> Option<&'a TypeDecl> {
        let imports = self.effect_row_imports.get(&at.file_id).copied().unwrap_or_default();
        let mut frontier = Vec::new();
        match qualifier {
            [] => {
                if let Some(decl) = self.file_local_types.get(&at.file_id).and_then(|types| types.get(name)) {
                    return Some(*decl);
                }
                let peers = self.file_local_types.iter().filter_map(|(&file, types)| {
                    let decl = types.get(name)?;
                    (!decl.file_private && self.same_physical_module(at.file_id, file)).then_some(*decl)
                });
                if let Some(decl) = unique_effect_row_decl(peers) {
                    return Some(decl);
                }
                for import in imports {
                    for item in import.items.iter().flatten() {
                        if item.alias.as_deref().unwrap_or(&item.name) == name {
                            frontier.push((import.span, item.name.as_str()));
                        }
                    }
                }
            }
            [prefix] => {
                let mut matching = imports.iter().filter(|import| {
                    import.items.is_none() && import.alias.as_ref().or_else(|| import.path.last()) == Some(prefix)
                });
                let source = matching.next()?;
                let files = self.resolved_import_files.get(&source.span)?;
                if matching.any(|other| self.resolved_import_files.get(&other.span) != Some(files)) {
                    return None;
                }
                frontier.push((source.span, name));
            }
            _ => return None,
        }

        let mut visited = HashSet::new();
        let mut candidates = Vec::new();
        while let Some((source, name)) = frontier.pop() {
            for file in self.resolved_import_files.get(&source).into_iter().flatten() {
                if !visited.insert((*file, name)) {
                    continue;
                }
                if let Some(decl) = self.file_local_types.get(file).and_then(|types| types.get(name)) {
                    if decl.is_export && !decl.file_private {
                        candidates.push(*decl);
                    }
                }
                for import in self.effect_row_imports.get(file).copied().unwrap_or_default() {
                    if let Some(original) = crate::import_alias::reexported_name(import, name) {
                        frontier.push((import.span, original));
                    }
                }
            }
        }
        unique_effect_row_decl(candidates.into_iter())
    }

    pub(super) fn check_effect_row_argument(
        &self,
        row: &TypeRef,
        gs: &GenericScope,
        errors: &mut Vec<Diagnostic>,
    ) {
        let members = match row {
            TypeRef::Unit(_) => return,
            TypeRef::Tuple(members, _) => members.as_slice(),
            member => std::slice::from_ref(member),
        };
        for member in members {
            if self.known_non_effect(member, gs, 0) {
                errors.push(Diagnostic::new(
                    format!(
                        "[E_EFFECT_ROW_NON_EFFECT] `{}` cannot be an effect-row member (D61, D493). \
                         Use an effect name or an effect-row parameter here.",
                        render_type_ref(member),
                    ),
                    member.span(),
                ));
            } else if let TypeRef::Named { path, generics, span } = member {
                let Some((name, qualifier)) = path.split_last() else { continue };
                let name = self.written_effect_name(name, *span);
                if qualifier.is_empty() && gs.contains_key(name) {
                    continue;
                }
                if self.visible_row_type_decl(name, qualifier, *span).is_some() {
                    continue;
                }
                if qualifier.is_empty()
                    && (BUILTIN_EFFECT_NAMES.contains(&name)
                        || crate::strict_effects::MARKER_EFFECTS.contains(&name))
                {
                    if matches!(name, "Ask" | "Alloc") && generics.len() != 1 {
                        let info = ArityInfo { count: 1, decl_span: None };
                        errors.push(arity_diag(name, &info, generics.len(), *span));
                    }
                } else {
                    errors.push(Diagnostic::new(
                        format!(
                            "[E_EFFECT_ROW_UNKNOWN_EFFECT] `{}` is not a visible effect or effect-row parameter (D61, D493). \
                             Check the spelling or import the effect.",
                            qualifier.iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join("."),
                        ),
                        *span,
                    ));
                }
            }
        }
    }

    pub(super) fn check_explicit_effect_args(
        &self,
        callee: &FnDecl,
        explicit: Option<&[TypeRef]>,
        gs: &GenericScope,
        errors: &mut Vec<Diagnostic>,
    ) {
        if let Some(args) = explicit {
            for (param, arg) in callee.explicit_generics().iter().zip(args) {
                if is_row_var(param) {
                    self.check_effect_row_argument(arg, gs, errors);
                }
            }
        }
    }

    pub(super) fn walk_effect_ref(
        &self,
        e: &TypeRef,
        gs: &GenericScope,
        errors: &mut Vec<Diagnostic>,
    ) {
        self.check_effect_row_argument(e, gs, errors);
        self.walk_effect_ref_payloads(e, gs, errors);
    }

    /// Check payload annotations, including `str` in `Fail[str]`. In the
    /// early turbofish walk, overload selection has not fixed the row slots.
    pub(super) fn walk_effect_ref_payloads(
        &self,
        e: &TypeRef,
        gs: &GenericScope,
        errors: &mut Vec<Diagnostic>,
    ) {
        if let TypeRef::Tuple(members, _) = e {
            for m in members {
                self.walk_effect_ref_payloads(m, gs, errors);
            }
            return;
        }
        if let TypeRef::Named { path, generics, .. } = e {
            if let Some(head) = path.last() {
                if self.arity_get_here(head).is_none() && !self.annotation_type_name_visible(head, gs) {
                    for g in generics {
                        self.walk_typeref(g, gs, errors);
                    }
                    return;
                }
            }
        }
        self.walk_typeref(e, gs, errors);
    }

    /// The diagnostic. The sentence is true for both a misspelling and a real
    /// type that is declared elsewhere but not imported here (registry row:
    /// "undeclared" would be a lie for the second one), and it says both.
    pub(super) fn unknown_annotation_type_diag(name: &str, span: Span) -> Diagnostic {
        // Plan 133: a REMOVED primitive is unknown too, but its reason is known
        // and was the emitter's sentence before #971 (`resolved_type_to_c`);
        // the checker now says it first, in the same words.
        if name == "usize" || name == "isize" {
            return Diagnostic::new(
                format!("[E_UNKNOWN_TYPE] type `{name}` is removed — use `int` (Plan 133)"),
                span,
            );
        }
        Diagnostic::new(
            format!(
                "[E_UNKNOWN_TYPE] unknown type `{name}`: no type of this name is in scope \
                 here -- it is neither declared in this module nor imported (a misspelling, \
                 or a type from a module this file does not import). An unknown name used to \
                 become an opaque type and switched off every check in its position (#971).",
            ),
            span,
        )
    }
}
