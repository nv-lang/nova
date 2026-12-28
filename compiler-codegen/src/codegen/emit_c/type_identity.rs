//! Registry 221.1 No.1030 (stage 2, path P1) -- the identity of a nominal type
//! in the C backend, for the GENERIC half of the D381 mechanism.
//!
//! D381 qualifies a type whose simple name is declared in two or more modules
//! of the compile unit, and its tables keep the simple name as the key. The
//! helpers that mint and resolve that base live here (`qualify_type_base`,
//! `def_type_base`, `ref_type_base`); since No.1030 the base is
//! length-prefixed (`lp_type_base`).
//!
//! A GENERIC template cannot follow the simple-name half: `generic_type_
//! templates` is one row per name, and two templates of one name (a user
//! `Slot[T]` and the private `Slot[K, V]` of `std.collections.hash_map`) need
//! both rows at once. So for such a template the key IS the C base, and the
//! base is minted in one place:
//!
//! * a declaration is registered under the base of its own declaring file
//!   (`generic_decl_key`, the DEF side -- the base D381 gives the struct);
//! * a reference takes the base the referencing file resolves the name to
//!   (`type_key_in`, the REF side -- the file's view of the name, built by
//!   the D381 scan for every colliding name).
//!
//! Every reader of the template tables and every mangling of an instance goes
//! through this module (`generic_template`, `is_generic`,
//! `compute_generic_type_c_name`), so a name that is already a base passes
//! unchanged and a simple name is resolved by the file of the reference. A
//! name that is not colliding is its own key: the tables, the names and the
//! C output are byte-identical for a program without a collision.
//!
//! WHAT THIS IS NOT. The reference side is the file's view, not a record the
//! checker wrote for that reference: inside a monomorphized body the name
//! arrives as a bare string with no node to look a channel up by. The view
//! follows the checker's rule (`types_get_for_file`: the file's own module
//! first, then what the file imports), but it is a second reading of the
//! rule, and a reference lowered with no emission file set cannot be
//! resolved -- such a mangling stops with an internal error instead of
//! minting the bare name (the No.1090 rule: a wrong-but-quiet symbol is
//! worse than a loud stop).

use super::CEmitter;
use crate::ast::{SumVariant, TypeDecl, TypeDeclKind, TypeRef};
use crate::diag::FileId;

impl CEmitter {
    /// The C base of the type `name` declared in `module`: every segment of
    /// the path length-prefixed, the D134 form of `mangle_free_fn`. The
    /// `<seg>_<seg>_<Name>` join D381 used is not injective -- `a_b.c` and
    /// `a.b_c` both read `a_b_c` -- and nothing may parse a base back by
    /// splitting on `_`. A length-prefixed string starts with a digit, which
    /// no Nova identifier does, so a base is never a simple name.
    pub(super) fn lp_type_base(module: &[String], name: &str) -> String {
        let mut s = String::new();
        for seg in module {
            s.push_str(&seg.len().to_string());
            s.push_str(seg);
        }
        s.push_str(&name.len().to_string());
        s.push_str(name);
        s
    }

    /// The identity key of the simple type name `name` as the file `fid`
    /// sees it: the name itself unless it is a colliding one; then the base
    /// of the module that file resolves it to. A colliding name the file has
    /// no view of comes back unchanged, which is not a key of anything (see
    /// `generic_key`).
    pub(super) fn type_key_in(&self, fid: Option<FileId>, name: &str) -> String {
        // Registry 221.1 (plan 279 P35): the third axis -- a `priv(file)`
        // declaration of `name` in the file `fid` itself, against a same-named
        // declaration in a peer file of the same folder-module (M-198). Its C
        // name is the per-file one (`def_type_base`/`ref_type_base` read the
        // same map first), so its template and its fn shape are keyed by it.
        if let Some(mangled) =
            fid.and_then(|fid| self.file_priv_type_c_names.get(&(fid, name.to_string())))
        {
            return mangled.clone();
        }
        if !self.colliding_type_names.contains(name)
            && !self.generic_colliding_names.contains(name)
            && !self.fn_shaped_colliding_names.contains(name)
        {
            return name.to_string();
        }
        // #2234: unique templates keep their simple declaration key even
        // through an import. Only collisions need the alias's module.
        if let Some(m) = self.current_ref_module.borrow().as_deref() {
            return Self::lp_type_base(&m, name);
        }
        let Some(m) = fid.and_then(|fid| self.file_type_module.get(&(fid, name.to_string()))) else {
            return name.to_string();
        };
        Self::lp_type_base(m, name)
    }

    /// The fn shape behind a newtype/alias-over-fn name (`fn_newtype_sigs`)
    /// as the current reference's file sees it.
    ///
    /// Registry 221.1 (plan 279 P27): that table used to be keyed by the bare
    /// name, so for `type Handler fn(..) -> ..` declared in two modules it
    /// kept one shape -- the last declaration's -- and a call through the
    /// other module's `Handler` was cast to it. Now a name two or more
    /// modules declare (D381's set, No.1030's set, or -- an alias is of no
    /// C-side collision set -- `fn_shaped_colliding_names`) is keyed by its
    /// declaring file, like the template tables, and this is its only
    /// reader. A name of one module is looked up as before, by itself.
    ///
    /// A colliding name the reference's file does not resolve has no shape
    /// here. It is not answered with another module's: the caller goes on
    /// without a shape, as it does for any name that is not a fn newtype.
    ///
    /// Registry 221.1 (plan 279 P35): the C name of a type has a THIRD axis
    /// the module sets above do not carry -- a `priv(file) type` declared
    /// under one name in two peer files of ONE folder-module
    /// (`file_priv_type_c_names`, M-198). P27 keyed the fn shape by module
    /// only, so peer files of one module shared the bare row: the C name was
    /// `Nova_Handler_f0`, the call in it went through the shape of `_f1`.
    /// The shape follows the whole identity now: the per-file name first,
    /// then the module key.
    pub(super) fn fn_newtype_sig(&self, name: &str) -> Option<&TypeRef> {
        let key = self.type_key_in(self.ref_file(), name);
        if key == name && self.is_fn_shape_keyed(name) {
            return None;
        }
        self.fn_newtype_sigs.get(&key)
    }

    /// Is the fn shape of `name` kept by identity (never under the bare
    /// name)? True for a name of the three module collision sets and for a
    /// name some file declares `priv(file)` against a same-named peer.
    pub(super) fn is_fn_shape_keyed(&self, name: &str) -> bool {
        self.colliding_type_names.contains(name)
            || self.generic_colliding_names.contains(name)
            || self.fn_shaped_colliding_names.contains(name)
            || self.file_priv_type_c_names.keys().any(|(_, n)| n == name)
    }

    /// Is `name` a newtype/alias over a fn type, as the current reference's
    /// file sees it (`fn_newtype_sig`).
    pub(super) fn is_fn_newtype_name(&self, name: &str) -> bool {
        self.fn_newtype_sig(name).is_some()
    }

    /// The file a type reference being lowered belongs to: the file the
    /// reference is written in when its position is known (`type_ref_to_c`),
    /// else the item being emitted.
    pub(super) fn ref_file(&self) -> Option<FileId> {
        self.current_ref_file.get().or(self.current_emit_file_id)
    }

    /// The key a generic template `name` declared in the file `fid` is
    /// registered under: the base of its own module for a template that is
    /// colliding, else the simple name.
    pub(super) fn generic_decl_key(&self, name: &str, fid: FileId) -> String {
        self.type_key_in(Some(fid), name)
    }

    /// The identity key `name` is registered under: the key itself when a
    /// template is, else the current reference's file view of the simple name.
    /// `None` when no template is registered under either. Panics for a
    /// generic-colliding name no file resolves: emitting its bare form would
    /// silently name another module's type.
    pub(super) fn generic_key(&self, name: &str) -> Option<String> {
        let key = self.type_key_in(self.ref_file(), name);
        if self.generic_type_templates.contains_key(&key) {
            return Some(key);
        }
        if key == name && self.generic_colliding_names.contains(name) {
            panic!(
                "internal compiler error (registry 221.1 No.1030): the generic type \
                 `{}` is declared in two or more modules of this compile unit and the \
                 reference being emitted carries no file that resolves it; emitting \
                 `{}` would name whichever declaration registered last",
                name, name
            );
        }
        None
    }

    /// `name` as the base a mono instance of it is registered under (the
    /// worklist and `generic_type_instance_info`): the identity key for a
    /// template, `name` itself for anything else.
    pub(super) fn generic_key_str(&self, name: &str) -> String {
        self.generic_key(name).unwrap_or_else(|| name.to_string())
    }

    /// The sum that owns the bare variant name `variant`, as the current
    /// reference's file sees it: the template registered by identity whose
    /// variants carry the name, else the registry's answer by simple name.
    /// A template registered by identity has no row under its simple name, so
    /// a lookup by the variant alone would reach another module's template --
    /// or an instance of one, and mint a constructor nothing defines. The
    /// payload fields of such a template are its erased form (`void*` a field).
    /// With two same-named templates of different names owning the variant,
    /// the alphabetically first name wins.
    pub(super) fn variant_sum_by_name(&self, variant: &str) -> Option<(String, Vec<String>)> {
        let mut names: Vec<&String> = self.generic_colliding_names.iter().collect();
        names.sort();
        names.into_iter().find_map(|name| {
            let key = self.type_key_in(self.ref_file(), name);
            if key == *name {
                return None;
            }
            let TypeDeclKind::Sum(variants) = &self.generic_type_templates.get(&key)?.kind else {
                return None;
            };
            let fields = |v: &SumVariant| match &v.kind {
                crate::ast::SumVariantKind::Unit => Vec::new(),
                crate::ast::SumVariantKind::Tuple(tys) => vec!["void*".to_string(); tys.len()],
                crate::ast::SumVariantKind::Record(fs) => vec!["void*".to_string(); fs.len()],
            };
            variants
                .iter()
                .find(|v| v.name == variant)
                .map(|v| (key.clone(), fields(v)))
        })
        .or_else(|| self.sum_schema_registry.find_variant_compat(variant))
    }

    /// The identity key of a `generic_type_worklist` row: `base` when a
    /// template is registered under it or it is no keyed name at all; else the
    /// keyed identity of `base` whose instance of `type_args_c` is named
    /// `mangled`. Registry 221.1 (plan 279 P35): the usage sites push the bare
    /// name and mint `mangled` by the reference's file; a name with a
    /// per-file identity (`Name_f<file>`, a `priv(file)` generic of two peer
    /// files) is then resolved by that name, since the drain runs in another
    /// file. The row is not dropped: an unresolved one stays as pushed.
    pub(super) fn worklist_key(
        &self,
        base: &str,
        type_args_c: &[crate::types::ResolvedType],
        mangled: &str,
    ) -> String {
        if self.generic_type_templates.contains_key(base) {
            return base.to_string();
        }
        let args: Vec<String> = type_args_c.iter().map(|a| self.arg_c(a)).collect();
        let mut per_file: Vec<String> = self
            .file_priv_type_c_names
            .values()
            .filter(|key| key.starts_with(&format!("{base}_f")))
            .cloned()
            .collect();
        per_file.sort();
        per_file
            .into_iter()
            .find(|key| {
                self.generic_type_templates.contains_key(key.as_str())
                    && Self::mangle_generic_type_c_name(&key, &args) == mangled
            })
            .unwrap_or_else(|| base.to_string())
    }

    /// The template registered under `name`'s identity key.
    pub(super) fn generic_template(&self, name: &str) -> Option<&TypeDecl> {
        self.generic_key(name)
            .and_then(|key| self.generic_type_templates.get(&key))
    }

    /// Is `name` a generic type of this unit (by its identity key)? A name
    /// no template resolves to keeps the former answer of the set lookup.
    pub(super) fn is_generic(&self, name: &str) -> bool {
        match self.generic_key(name) {
            Some(key) => self.generic_types.contains(&key),
            None => {
                !self.colliding_type_names.contains(name) && self.generic_types.contains(name)
            }
        }
    }

    /// The mangled C struct base of the instance `base[args]` -- WITHOUT the
    /// trailing `*`. `base` is resolved by identity first (see the module
    /// doc), so two same-named templates of different owners never share an
    /// instance name; for a name that is not colliding this is the former
    /// static function, byte for byte.
    pub(super) fn compute_generic_type_c_name(&self, base: &str, type_args_c: &[String]) -> String {
        Self::mangle_generic_type_c_name(
            &self.generic_key(base).unwrap_or_else(|| base.to_string()),
            type_args_c,
        )
    }

    /// `compute_generic_type_c_name` for a caller that names the template by
    /// its key and has no file context (the `"Vec"` of the array sugar): the
    /// formatting half alone. `HashMap[str, int]` reads
    /// `Nova_HashMap____nova_str__nova_int`.
    pub(super) fn mangle_generic_type_c_name(base: &str, type_args_c: &[String]) -> String {
        if type_args_c.is_empty() {
            return format!("Nova_{}", base);
        }
        let args: String = type_args_c
            .iter()
            .map(|c_ty| Self::sanitize_c_for_ident(c_ty))
            .collect::<Vec<_>>()
            .join("__");
        format!("Nova_{}____{}", base, args)
    }

    /// U.4.6: the `Named` ABI dispatch of `resolved_type_to_c`, mirroring `type_ref_to_c`'s
    /// `Named` arm driven by `ResolvedType` fields. `full` = `module ++ [name]` joined by
    /// `_` (the `path.join("_")` equivalent, U.5.5(a) made `module` lossless).
    /// [M-sync-crossmodule-samename-type-collision] (D381) — module-qualified
    /// C base for a colliding user type; `name` unchanged for every other type
    /// (byte-identical). `module` must be the DEFINING module path.
    /// [M-198-f4c-1-privfile-type-not-discriminated]: true when EITHER type-
    /// collision map is non-empty (D381 cross-module `colliding_type_names`,
    /// or this fixture's same-module per-file `file_priv_type_c_names`). Every
    /// `current_emit_file_id`-setting gate below used to check only
    /// `colliding_type_names` — a CU with ONLY a same-module priv(file) type
    /// collision (no cross-module collision) never set `current_emit_file_id`
    /// during forward-decl / type-def / mono-body emission, so `ref_type_base`
    /// (which reads `current_emit_file_id`) never saw a chance to resolve the
    /// per-file name — bare `Nova_<Name>` kept leaking into signatures. Both
    /// maps are empty for the overwhelming common case → byte-identical.
    pub(super) fn any_type_file_collision(&self) -> bool {
        !self.colliding_type_names.is_empty()
            || !self.generic_colliding_names.is_empty()
            || !self.fn_shaped_colliding_names.is_empty()
            || !self.file_priv_type_c_names.is_empty()
    }

    /// The checker sees all loaded modules. An identically named type in
    /// an unused module can qualify a substitution even though only one
    /// declaration reaches the C unit. Use the actual declaration key.
    pub(super) fn has_single_nominal_definition(&self, name: &str) -> bool {
        !self.colliding_type_names.contains(name)
            && (self.declared_heap_records.contains(name)
                || self.record_schemas.contains_key(name)
                || self.sum_schemas.contains_key(name)
                || self.value_record_fields.contains_key(name))
    }

    pub(super) fn qualify_type_base(&self, name: &str, module: &[String]) -> String {
        if self.colliding_type_names.contains(name) && !module.is_empty() {
            Self::lp_type_base(module, name)
        } else {
            name.to_string()
        }
    }

    /// DEFINITION-side base: a TypeDecl's C base, qualified by its own defining
    /// module (via `file_id`) when the simple name collides. Non-colliding →
    /// bare `name` (byte-identical). Used by every type-DEFINITION emitter so
    /// the struct/tag/ctor/schema key of a colliding type is unique per module.
    pub(super) fn def_type_base(&self, name: &str, file_id: crate::diag::FileId) -> String {
        // [M-198-f4c-1-privfile-type-not-discriminated]: same-module, per-FILE
        // collision (checked first — narrower than the cross-module D381 check
        // below, and `colliding_type_names` never includes these same-module
        // names since D381's own collision pass only compares DISTINCT
        // modules).
        if let Some(mangled) = self.file_priv_type_c_names.get(&(file_id, name.to_string())) {
            return mangled.clone();
        }
        if !self.colliding_type_names.contains(name) {
            return name.to_string();
        }
        match self.emit_file_module.get(&file_id) {
            Some(m) if !m.is_empty() => self.qualify_type_base(name, m),
            _ => name.to_string(),
        }
    }

    /// REFERENCE-side base: resolve a (possibly bare) colliding type reference to
    /// its qualified C base using the CURRENT emission file's view. Falls back to
    /// the syntactic `module` (or bare `name`) when the collision cannot be
    /// resolved (non-colliding names always return bare `name`, byte-identical).
    pub(super) fn ref_type_base(&self, name: &str, syntactic_module: &[String]) -> String {
        // [M-198-f4c-1-privfile-type-not-discriminated]: same-module, per-FILE
        // collision -- checked first: a reference to a `priv(file) type` can
        // only legally occur in its own declaring file (the resolver enforces
        // it), so the reference's file is the declaring one whenever it is set.
        let fid = self.ref_file();
        if let Some(mangled) =
            fid.and_then(|fid| self.file_priv_type_c_names.get(&(fid, name.to_string())))
        {
            return mangled.clone();
        }
        // Registry 221.1 (plan 279 P35): a reference rewritten from an import
        // alias -- the module of that import (`type_ref_to_c` sets it).
        if let Some(m) = self.current_ref_module.borrow().as_deref() {
            return self.qualify_type_base(name, &m);
        }
        if !self.colliding_type_names.contains(name) {
            return name.to_string();
        }
        // Prefer the current file's resolution (handles bare same/cross-module
        // references); this is unambiguous within a file (checker invariant).
        if let Some(m) = fid.and_then(|fid| self.file_type_module.get(&(fid, name.to_string()))) {
            return self.qualify_type_base(name, m);
        }
        // Fall back to any syntactic qualifier the reference carried.
        if !syntactic_module.is_empty() {
            return self.qualify_type_base(name, syntactic_module);
        }
        name.to_string()
    }

    /// Match the full declaration first. As in resolve_module_paths_inner,
    /// only a package root can consume one leading segment. A suffix alone
    /// does not establish that the receiver belongs to that package.
    pub(super) fn qualified_generic_key(&self, module: &[String], name: &str) -> Option<String> {
        if let [prefix] = module {
            if let Some(paths) = self.ref_file()
                .and_then(|file| self.generic_import_namespaces.get(&file))
                .and_then(|imports| imports.get(prefix))
            {
                let mut keys = paths.iter().filter_map(|path| self.generic_key_for_module(path, name));
                let key = keys.next()?;
                return keys.all(|other| other == key).then_some(key);
            }
        }
        self.generic_key_for_module(module, name)
    }

    fn generic_key_for_module(&self, module: &[String], name: &str) -> Option<String> {
        let exact = Self::lp_type_base(module, name);
        if self.generic_type_templates.contains_key(&exact) {
            return Some(exact);
        }
        let (package, relative) = module.split_first()?;
        if relative.is_empty() {
            return None;
        }
        let key = Self::lp_type_base(relative, name);
        let decl = self.generic_type_templates.get(&key)?;
        let is_std = self.generic_std_files.contains(&decl.span.file_id);
        if is_std || package == "std" {
            return (is_std && package == "std").then_some(key);
        }
        let path = self.peer_paths_by_id.get(&decl.span.file_id)?;
        let manifest = crate::manifest::find_manifest(path)?;
        (manifest.package_name == *package).then_some(key)
    }

    /// A generic field used as a receiver belongs to the record's
    /// declaration context. Only requalify a name written on the field
    /// itself. A substituted type parameter belongs to its argument.
    pub(super) fn generic_field_key(
        &self,
        obj: &crate::ast::Expr,
        field: &str,
        name: &str,
    ) -> Option<String> {
        let owner = self.infer_expr_c_type(obj);
        let instance = Self::debt_strip_value_prefix_or_nova_trim_start(&owner);
        let instances = self.generic_type_instance_info.borrow();
        let (base, _) = instances.get(&format!("Nova_{instance}"))?;
        let template = self.generic_type_templates.get(base)?;
        let TypeDeclKind::Record(fields) = &template.kind else { return None };
        let ty = &fields.iter().find(|f| f.name == field)?.ty;
        let TypeRef::Named { path, .. } = ty else { return None };
        if path.len() != 1 || path[0] != name {
            return None;
        }
        let key = self.generic_decl_key(name, ty.span().file_id);
        self.generic_type_templates.contains_key(&key).then_some(key)
    }

    /// Keep a method's receiver in the same namespace as its generic
    /// template throughout registration and emission (#2094). The caller
    /// may be in a different module, or have no emission file yet.
    pub(super) fn method_decl<'a>(
        &self,
        f: &'a crate::ast::FnDecl,
    ) -> std::borrow::Cow<'a, crate::ast::FnDecl> {
        let mut decl = std::borrow::Cow::Borrowed(f);
        if let Some(recv) = &f.receiver {
            if self.generic_colliding_names.contains(&recv.type_name) {
                let key = self.generic_decl_key(&recv.type_name, f.span.file_id);
                decl.to_mut().receiver.as_mut().unwrap().type_name = key;
            }
        }
        decl
    }

    /// Instance dispatch normally drops Nova_. Keep it for a D381
    /// length-prefixed base so the C identifier starts with a letter.
    pub(super) fn method_symbol_base(instance: &str) -> std::borrow::Cow<'_, str> {
        if instance.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            format!("Nova_{instance}").into()
        } else {
            instance.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CEmitter;

    fn segs(base: &str) -> Vec<String> {
        // The reader of a length-prefixed path: a number, then that many bytes.
        let (mut i, mut out) = (0usize, Vec::new());
        while i < base.len() {
            let mut j = i;
            while base.as_bytes()[j].is_ascii_digit() {
                j += 1;
            }
            let n: usize = base[i..j].parse().unwrap();
            out.push(base[j..j + n].to_string());
            i = j + n;
        }
        out
    }

    #[test]
    fn lp_type_base_keeps_segment_boundaries() {
        // The `_` join D381 used read both as `a_b_c`.
        let ab_c = CEmitter::lp_type_base(&["a_b".to_string()], "c");
        let a_bc = CEmitter::lp_type_base(&["a".to_string()], "b_c");
        assert_eq!(ab_c, "3a_b1c");
        assert_eq!(a_bc, "1a3b_c");
        assert_ne!(ab_c, a_bc);
        assert_eq!(segs(&ab_c), ["a_b", "c"]);
        assert_eq!(segs(&a_bc), ["a", "b_c"]);
        // Starts with a digit: never a simple name.
        assert!(ab_c.starts_with(|c: char| c.is_ascii_digit()));
    }

    #[test]
    fn type_key_is_the_name_unless_colliding() {
        let e = CEmitter::new();
        assert_eq!(e.type_key_in(Some(1), "Slot"), "Slot");
        let mut e = e;
        e.generic_colliding_names.insert("Slot".to_string());
        // No view for the file: the name comes back, which is no key of anything.
        assert_eq!(e.type_key_in(Some(1), "Slot"), "Slot");
        e.file_type_module
            .insert((1, "Slot".to_string()), vec!["collections".to_string()]);
        assert_eq!(e.type_key_in(Some(1), "Slot"), "11collections4Slot");
        assert_eq!(e.type_key_in(Some(2), "Slot"), "Slot");
    }

    #[test]
    fn qualified_substitution_follows_the_nominal_definition_in_the_c_unit() {
        let mut e = CEmitter::new();
        e.declared_heap_records.insert("Cell".to_owned());
        let owner = vec!["store".to_owned()];
        assert_eq!(e.resolved_named_to_c("Cell", &owner, &[]).unwrap(), "Nova_Cell*");
        e.colliding_type_names.insert("Cell".to_owned());
        let distinct = format!("Nova_{}*", e.qualify_type_base("Cell", &owner));
        assert_eq!(e.resolved_named_to_c("Cell", &owner, &[]).unwrap(), distinct);
        assert_ne!(distinct, "Nova_Cell*");
    }

    #[test]
    fn generic_key_stops_rather_than_names_another_modules_template() {
        let mut e = CEmitter::new();
        e.generic_colliding_names.insert("Slot".to_string());
        // Not colliding: a name no template carries is simply not a key.
        assert_eq!(e.generic_key("Box"), None);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            e.generic_key("Slot")
        }))
        .is_err());
    }

    /// Registry 221.1 (plan 279 P27): the fn shape of a newtype over a fn
    /// type that two modules declare is read by the file of the reference --
    /// module A's shape in A, module B's in B -- and never a bare row.
    #[test]
    fn fn_newtype_shape_is_read_by_the_reference_file() {
        use super::TypeRef;
        use crate::diag::Span;
        let shape = |ret: Option<Box<TypeRef>>| TypeRef::Func {
            param_isolation: Vec::new(),
            return_isolated: false,
            params: Vec::new(),
            effects: Vec::new(),
            return_type: ret,
            extern_abi: None,
            forbid: Vec::new(),
            span: Span::dummy(),
        };
        let mut e = CEmitter::new();
        e.generic_colliding_names.insert("Handler".to_string());
        e.file_type_module
            .insert((1, "Handler".to_string()), vec!["a".to_string()]);
        e.file_type_module
            .insert((2, "Handler".to_string()), vec!["b".to_string()]);
        let key = |m: &str| CEmitter::lp_type_base(&[m.to_string()], "Handler");
        let returns = |sig: Option<&TypeRef>| {
            matches!(sig, Some(TypeRef::Func { return_type: Some(_), .. }))
        };
        // Module A returns a value, module B returns nothing.
        e.fn_newtype_sigs
            .insert(key("a"), shape(Some(Box::new(TypeRef::Unit(Span::dummy())))));
        e.fn_newtype_sigs.insert(key("b"), shape(None));
        e.current_ref_file.set(Some(1));
        assert!(returns(e.fn_newtype_sig("Handler")));
        e.current_ref_file.set(Some(2));
        assert!(!returns(e.fn_newtype_sig("Handler")));
        // A file that resolves the name to neither module gets no shape at all.
        e.current_ref_file.set(Some(3));
        assert!(e.fn_newtype_sig("Handler").is_none());
        assert!(!e.is_fn_newtype_name("Handler"));
        // Nor does a bare row left under the name answer for a colliding one.
        e.fn_newtype_sigs.insert("Handler".to_string(), shape(None));
        e.current_ref_file.set(Some(1));
        assert!(returns(e.fn_newtype_sig("Handler")));
        e.current_ref_file.set(Some(3));
        assert!(e.fn_newtype_sig("Handler").is_none());
        // A name of one module is read by itself, as before.
        e.fn_newtype_sigs.insert("Solo".to_string(), shape(None));
        assert!(e.is_fn_newtype_name("Solo"));
    }

    /// Registry 221.1 (plan 279 P35): a `priv(file)` type of two peer files
    /// is keyed by its per-file C name -- the fn shape behind it, and the
    /// template of a generic one; a third file gets no shape of it at all.
    #[test]
    fn a_priv_file_type_of_two_peer_files_is_keyed_by_its_file() {
        use super::TypeRef;
        use crate::diag::Span;
        use crate::types::ResolvedType;
        let shape = |ret: Option<Box<TypeRef>>| TypeRef::Func {
            param_isolation: Vec::new(),
            return_isolated: false,
            params: Vec::new(),
            effects: Vec::new(),
            return_type: ret,
            extern_abi: None,
            forbid: Vec::new(),
            span: Span::dummy(),
        };
        let returns = |sig: Option<&TypeRef>| {
            matches!(sig, Some(TypeRef::Func { return_type: Some(_), .. }))
        };
        let mut e = CEmitter::new();
        // The name is of ONE module: none of the three module sets holds it.
        e.file_priv_type_c_names
            .insert((1, "Peer".to_string()), "Peer_f1".to_string());
        e.file_priv_type_c_names
            .insert((2, "Peer".to_string()), "Peer_f2".to_string());
        e.fn_newtype_sigs
            .insert("Peer_f1".to_string(), shape(Some(Box::new(TypeRef::Unit(Span::dummy())))));
        e.fn_newtype_sigs.insert("Peer_f2".to_string(), shape(None));
        assert!(e.is_fn_shape_keyed("Peer"));
        e.current_ref_file.set(Some(1));
        assert!(returns(e.fn_newtype_sig("Peer")));
        assert_eq!(e.type_key_in(Some(1), "Peer"), "Peer_f1");
        e.current_ref_file.set(Some(2));
        assert!(!returns(e.fn_newtype_sig("Peer")));
        // A file that declares the name under no private form gets no shape.
        e.current_ref_file.set(Some(3));
        assert!(e.fn_newtype_sig("Peer").is_none());
        // Nor does a bare row left under the name answer for it.
        e.fn_newtype_sigs.insert("Peer".to_string(), shape(None));
        assert!(e.fn_newtype_sig("Peer").is_none());

        // A generic of that name: a worklist row pushed under the bare name
        // while its instance name was minted by the owning file.
        let template = |name: &str| crate::ast::TypeDecl {
            name: name.to_string(),
            kind: crate::ast::TypeDeclKind::Record(vec![]),
            allocation: crate::ast::AllocKind::Heap,
            ..Default::default()
        };
        e.generic_type_templates.insert("Peer_f1".to_string(), template("Peer"));
        e.generic_type_templates.insert("Peer_f2".to_string(), template("Peer"));
        let args = [ResolvedType::Scalar { width: 64, signed: true, wide_default: true }];
        let arg_cs = [e.arg_c(&args[0])];
        let in_f1 = CEmitter::mangle_generic_type_c_name("Peer_f1", &arg_cs);
        let in_f2 = CEmitter::mangle_generic_type_c_name("Peer_f2", &arg_cs);
        assert_ne!(in_f1, in_f2);
        assert_eq!(e.worklist_key("Peer", &args, &in_f1), "Peer_f1");
        assert_eq!(e.worklist_key("Peer", &args, &in_f2), "Peer_f2");
        // A row whose name names no identity stays as pushed.
        assert_eq!(e.worklist_key("Peer", &args, "Nova_Peer____x"), "Peer");
        // A base that is a key itself, or no keyed name, is returned as is.
        assert_eq!(e.worklist_key("Peer_f1", &args, "whatever"), "Peer_f1");
        assert_eq!(e.worklist_key("Box", &args, "Nova_Box____x"), "Box");
    }
}
