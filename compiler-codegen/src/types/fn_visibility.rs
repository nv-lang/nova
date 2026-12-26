//! Registry 221.1 #1097, checker half: WHICH same-named free fn a bare name
//! denotes in a given file, when several modules of the compile unit declare it.
//!
//! `sig.fn_decls` is keyed by bare name across the whole CU. The call path
//! already narrows it twice — `priv(file)` visibility, then the caller's own
//! module shadowing every other module (№534). What it did not do is look at the
//! caller's imports: `import m.beta.{tag}` next to an unrelated, unimported
//! `m.alpha.tag(int)` somewhere in the CU left two type-compatible candidates,
//! the call went unrecorded, and the emitter had to guess by parameter C-types —
//! the same guess that collapsed `alpha.tag` and `beta.tag` into one symbol.
//! `narrow_by_fn_imports` keeps the candidates the caller's FILE imports by this
//! very name; with no such import nothing changes (strangler: only a narrowing).
//!
//! A bare name used as a VALUE (`ro f = tag`) had no callee record at all, so the
//! emitter took the thunk, the signature and the target by name.
//! `record_fn_value_callee` writes the same answer the call path would give into
//! `resolved_callees` under the Ident's own `ExprId`; the emitter reads it
//! (`codegen/emit_c/decl_module_symbol.rs`). Every consumer of that map looks up
//! CALL ids, so an Ident id is invisible to them.

use super::*;

impl<'a> TypeCheckCtx<'a> {
    /// №534's "own module" for a bare-name call, by PHYSICAL identity: the same
    /// file, or the same declared module in the same directory (the co-equal files
    /// of one folder module). D78 rev-4 lets physically distinct modules share one
    /// declaration (`a/neg/kind.nv` and `b/neg/kind.nv` both `module neg.kind`,
    /// `d78_dup_decl_type_axis`) -- by name alone each file's private `classify`
    /// was "own" to the other, the call went unresolved, and #1390 refused it.
    /// With no path on record for either file, the module name decides as before.
    pub(super) fn same_physical_module(&self, caller: crate::diag::FileId, decl: crate::diag::FileId) -> bool {
        if decl == caller {
            return true;
        }
        let modules = self.file_modules.borrow();
        let (Some(cm), Some(dm)) = (modules.get(&caller), modules.get(&decl)) else { return false };
        if cm != dm {
            return false;
        }
        match (self.file_paths.get(&caller), self.file_paths.get(&decl)) {
            (Some(cp), Some(dp)) => cp.parent() == dp.parent(),
            _ => true,
        }
    }

    /// Candidates the caller's file imports by `name` (`import path.{name}`),
    /// matched by declaring module or by the declaring file's path (relative
    /// imports). Returns `cands` unchanged when no candidate is imported so.
    pub(super) fn narrow_by_fn_imports<'b>(
        &self,
        caller: crate::diag::FileId,
        name: &str,
        cands: Vec<&'b FnDecl>,
    ) -> Vec<&'b FnDecl> {
        if cands.len() < 2 {
            return cands;
        }
        let Some(imports) = self.file_fn_imports.get(&caller) else { return cands };
        let modules = self.file_modules.borrow();
        let imported = |c: &FnDecl| {
            imports.iter().any(|(path, item)| {
                item == name
                    && (modules.get(&c.span.file_id).map_or(false, |m| m == path)
                        || self
                            .file_paths
                            .get(&c.span.file_id)
                            .map_or(false, |p| Self::path_matches_import(p, path)))
            })
        };
        let narrowed: Vec<&'b FnDecl> = cands.iter().copied().filter(|c| imported(c)).collect();
        if narrowed.is_empty() { cands } else { narrowed }
    }

    /// #1419/#1234: a bare name that `alpha_rename` rewrote from an import alias
    /// (`import m.{f as g}` ... `g(..)`, now `f(..)` at `at`) denotes `m`'s `f`
    /// and nothing else -- not the caller's own module's `f`, which №534 would
    /// otherwise prefer. `None` when `at` is no alias reference, or when no
    /// candidate comes from the imported module (the pre-alias path decides).
    pub(super) fn alias_import_target<'b>(&self, at: Span, cands: &[&'b FnDecl]) -> Option<Vec<&'b FnDecl>> {
        let r = self.import_alias_refs.get(&at)?;
        let modules = self.file_modules.borrow();
        let hit: Vec<&'b FnDecl> = cands
            .iter()
            .copied()
            .filter(|c| {
                modules.get(&c.span.file_id).map_or(false, |m| m == &r.path)
                    || self.file_paths.get(&c.span.file_id).map_or(false, |p| Self::path_matches_import(p, &r.path))
            })
            .collect();
        if hit.is_empty() { None } else { Some(hit) }
    }

    /// Registry 221.1 row 2659: is `e` a function VALUE beyond doubt, for the
    /// door that refuses one at a position that is not a function type?
    ///
    /// `assignable` reads a `Func` as the permissive `Any` category, so
    /// `take(meta)` for `take(x int)` passed the check and the parameter
    /// received a closure pointer as an `int`. The door may not simply trust
    /// the inferred `Func`: a bare name missing from the checker's scope is
    /// typed by `sig.fn_decls` across the whole compile unit (№101: a std
    /// local `offset` met an unrelated `fn offset` of a conformance file). A
    /// bare name therefore counts when it is a local the checker typed, or
    /// when the single candidate is declared in this very file, or imported
    /// by this file by that very name. Not a sibling file of the same module:
    /// the conformance folder is one module of thousands of files, and a
    /// record field `name` bound by a pattern met `fn name` of a neighbour
    /// (d221, №2659). Everything else with a `Func` type is a declared
    /// result — a call, a field, a method value — and needs no guess.
    pub(super) fn is_certain_fn_value(
        &self,
        e: &Expr,
        found: &TypeRef,
        scope: &HashMap<String, TypeRef>,
    ) -> bool {
        if !matches!(found.strip_modifiers(), TypeRef::Func { .. }) {
            return false;
        }
        match &e.kind {
            ExprKind::ClosureFull(_)
            | ExprKind::Lambda { .. }
            | ExprKind::ClosureLight { .. } => true,
            ExprKind::Ident(name) => {
                if scope.contains_key(name) {
                    return true;
                }
                let Some(decls) = self.sig.bare_fn_decls(name, e.span) else { return false };
                let [fd] = decls.as_slice() else { return false };
                if fd.receiver.is_some() || !fd.generics.is_empty() {
                    return false;
                }
                let caller = e.span.file_id;
                fd.span.file_id == caller
                    || (!fd.file_private && self.imported_by_name_here(caller, name, fd))
            }
            _ => true,
        }
    }

    /// Registry 221.1 row 2659: a method read as a VALUE off a receiver
    /// (`c.get` where `get` is a method of `c`'s type and no field of it) —
    /// `infer_expr_type` gives it no type, and it is a function all the same.
    /// `Some` with what the diagnostic names as the found type.
    pub(super) fn method_value_without_type(
        &self,
        e: &Expr,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<String> {
        let ExprKind::Member { obj, name } = &e.kind else { return None };
        if name.starts_with('@') {
            return None;
        }
        let obj_ty = self.infer_expr_type(obj, scope)?;
        let base = Self::typeref_named_base(&obj_ty)?;
        let methods = self.sig.method_table.get(base)?;
        let overloads = methods.get(name.as_str())?;
        overloads
            .iter()
            .any(|f| self.sig.method_visible_at(f, e.span))
            .then(|| format!("a method value {}.{}", typeref_display(&obj_ty), name))
    }

    /// Is `fd` among the functions `caller` imports by the very `name`
    /// (matched as in `narrow_by_fn_imports`)?
    pub(super) fn imported_by_name_here(&self, caller: crate::diag::FileId, name: &str, fd: &FnDecl) -> bool {
        let Some(imports) = self.file_fn_imports.get(&caller) else { return false };
        let modules = self.file_modules.borrow();
        imports.iter().any(|(path, item)| {
            item == name
                && (modules.get(&fd.span.file_id).is_some_and(|m| m == path)
                    || self
                        .file_paths
                        .get(&fd.span.file_id)
                        .is_some_and(|p| Self::path_matches_import(p, path)))
        })
    }

    /// For a bare Ident naming a free fn with several declarations: the one it
    /// denotes in its file (file-private visibility, own module, then imports),
    /// recorded as `resolved_callees[ident.id]` when exactly one remains.
    pub(super) fn record_fn_value_callee(&self, e: &Expr, scope: &HashMap<String, TypeRef>) {
        let ExprKind::Ident(name) = &e.kind else { return };
        if scope.contains_key(name) {
            return;
        }
        let Some(decls) = self.sig.fn_decls.get(name) else { return };
        let caller = e.span.file_id;
        let visible: Vec<&FnDecl> = decls
            .iter()
            .copied()
            .filter(|f| f.receiver.is_none() && f.generics.is_empty())
            .filter(|f| !f.file_private || f.span.file_id == caller)
            .collect();
        if visible.len() < 2 {
            if !self.lock_associations.is_empty() {
                if let [only] = visible.as_slice() {
                    self.resolved_callees.borrow_mut().insert(e.id, only.span);
                }
            }
            return;
        }
        let own: Vec<&FnDecl> =
            visible.iter().copied().filter(|c| self.same_physical_module(caller, c.span.file_id)).collect();
        let pick = if let Some(t) = self.alias_import_target(e.span, &visible) {
            t
        } else if own.is_empty() {
            self.narrow_by_fn_imports(caller, name, visible)
        } else {
            own
        };
        if let [only] = pick.as_slice() {
            self.resolved_callees.borrow_mut().insert(e.id, only.span);
        }
    }
}
