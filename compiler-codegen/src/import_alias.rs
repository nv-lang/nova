//! Registry 221.1 #1419: `import m.{f as g}` names `m.f` as `g` in the
//! IMPORTING file only.
//!
//! The import resolver used to rename the declaration itself (`f` became `g`
//! in the merged unit), so `m`'s own calls to `f` and every other importer's
//! `f` pointed at a symbol nobody emitted, and a file with its own `f` could
//! not reach `m.f` through the alias at all (#1234: the checker bound
//! `net_serve(...)` to the file's own facade `serve`).
//!
//! Now the declaration keeps its name. `alpha_rename` -- the one pass that
//! already knows which Idents are locals -- rewrites every free Ident `g` of
//! the importing file to `f` and records the reference here, keyed by span
//! (`Module::import_alias_refs`); the checker (`types/fn_visibility.rs`)
//! resolves a recorded reference to the imported module's `f` and writes the
//! callee channel the emitter already follows.
//!
//! Types are the child module's (#1444, [`type_rewrite`]): a type alias keeps
//! the declaration too, and TYPE positions of the importing file are rewritten
//! there. A re-export with an alias (`export import m.{f as g}`) keeps it as
//! well (#1444): `g` is the facade's public name, so every file importing `g`
//! from the facade gets the same rewrite as a file that wrote the alias.

use crate::ast::{Import, ImportAliasRef, ImportAnchor, Item, Module, PeerFile};
use crate::diag::FileId;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

mod effect_owners;
mod type_rewrite;
pub use type_rewrite::rewrite_type_aliases;

/// Alias -> the import it came from, per importing file.
pub type FileAliases = HashMap<FileId, HashMap<String, ImportAliasRef>>;

/// Which declaration an alias names.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AliasKind {
    /// A type (#1444).
    Type,
    /// A fn or a const (#1419).
    Value,
}

/// Per importing file: alias -> the import it came from. Only selective
/// imports with an `as`, and only aliases of a fn/const (a type's is #1444's).
pub fn file_aliases(module: &Module) -> FileAliases {
    aliases_of_kind(module, AliasKind::Value)
}

/// Per importing file, every alias of `kind`: the file's own `{x as y}`
/// (plain or `export import`), and the names it imports from a facade that
/// re-exported something under an alias (#1444). A re-export's reference
/// records the FACADE's import path, which names the declaring module.
///
/// The kind of `x` is read from the declaration in the module the import
/// names (registry 221.1 №2572). It used to be read from the NAME over the
/// merged unit, so a type `Shape` declared anywhere -- first of all in the
/// importing file itself -- made `import m.{Shape as size}` an alias of a
/// type even where `m.Shape` is a function: the type pass had nothing to
/// rewrite, the value pass dropped the alias, and the call went out as the
/// bare `nova_fn_size` (`LNK2019` on MSVC, `undefined reference` elsewhere).
pub(crate) fn aliases_of_kind(module: &Module, kind: AliasKind) -> FileAliases {
    // Built once per pass: a unit imports many names, and the fallback is
    // consulted only for those no file of the unit declares.
    let types = type_rewrite::type_names(module);
    let by_name = |name: &str| types.contains(name);
    let mut out = FileAliases::new();
    // `None`: a unit without source files, where the name is all there is.
    let own = |importer: Option<&PeerFile>,
               imports: &[Import],
               acc: &mut HashMap<String, ImportAliasRef>| {
        for imp in imports {
            for it in imp.items.iter().flatten() {
                let Some(alias) = &it.alias else { continue };
                if alias != &it.name && names_type(module, importer, imp, &it.name, &by_name) == (kind == AliasKind::Type)
                {
                    acc.insert(
                        alias.clone(),
                        ImportAliasRef { alias: alias.clone(), name: it.name.clone(), path: imp.path.clone(), member_renamed: true },
                    );
                }
            }
        }
    };
    if module.peer_files.is_empty() {
        let mut acc = HashMap::new();
        own(None, &module.imports, &mut acc);
        if !acc.is_empty() {
            out.insert(crate::diag::MAIN_FILE_ID, acc);
        }
        return out;
    }
    // Per facade file: public name -> (declared name, the facade's import).
    let mut reexports: Vec<(&PeerFile, HashMap<&str, (&str, &Import)>)> = Vec::new();
    for pf in &module.peer_files {
        let mut m = HashMap::new();
        for imp in pf.imports.iter().filter(|imp| imp.is_export) {
            for it in imp.items.iter().flatten() {
                if let Some(alias) = &it.alias {
                    if alias != &it.name
                        && names_type(module, Some(pf), imp, &it.name, &by_name) == (kind == AliasKind::Type)
                    {
                        m.insert(alias.as_str(), (it.name.as_str(), imp));
                    }
                }
            }
        }
        if !m.is_empty() {
            reexports.push((pf, m));
        }
    }
    for pf in &module.peer_files {
        let mut acc = HashMap::new();
        own(Some(pf), &pf.imports, &mut acc);
        for imp in &pf.imports {
            for (facade, public) in &reexports {
                if facade.file_id == pf.file_id || !import_names_file(imp, pf, facade) {
                    continue;
                }
                for (pub_name, (decl, decl_imp)) in public {
                    let seen_as = match &imp.items {
                        None => Some(pub_name.to_string()),
                        Some(sel) => sel
                            .iter()
                            .find(|it| it.name == *pub_name)
                            .map(|it| it.alias.clone().unwrap_or_else(|| it.name.clone())),
                    };
                    if let Some(seen_as) = seen_as {
                        acc.insert(
                            seen_as.clone(),
                            ImportAliasRef {
                                alias: seen_as,
                                name: decl.to_string(),
                                path: decl_imp.path.clone(),
                                member_renamed: true,
                            },
                        );
                    }
                }
            }
        }
        if !acc.is_empty() {
            out.insert(pf.file_id, acc);
        }
    }
    out
}

/// Does `imp`, written in `importer`, name a TYPE `name`? Read from the
/// declarations in the files the import names, through re-exports
/// (`export import p.{T as name}` in a facade: `name` is the facade's public
/// name, the facade's own import says what it is), each path relative to the
/// file that wrote it. A branch is followed once per (file, name): a cycle
/// or a diamond costs its states, not its paths, and a long chain is a chain.
/// Only an import that names no file of the unit falls back to `by_name`; a
/// branch that ends in such an import ends there, so a same-named type
/// declared elsewhere cannot stand in for it.
fn names_type(
    module: &Module,
    importer: Option<&PeerFile>,
    imp: &Import,
    name: &str,
    by_name: &impl Fn(&str) -> bool,
) -> bool {
    let Some(importer) = importer else { return by_name(name) };
    let mut frontier: Vec<(&PeerFile, &str)> =
        files_named(module, importer, imp).map(|pf| (pf, name)).collect();
    if frontier.is_empty() {
        return by_name(name);
    }
    let mut visited: HashSet<(FileId, String)> = HashSet::new();
    while let Some((pf, name)) = frontier.pop() {
        if !visited.insert((pf.file_id, name.to_string())) {
            continue;
        }
        if pf.items_here.iter().any(|it| matches!(it, Item::Type(t) if t.name == name)) {
            return true;
        }
        for up in &pf.imports {
            let Some(declared) = reexported_name(up, name) else { continue };
            frontier.extend(files_named(module, pf, up).map(|q| (q, declared)));
        }
    }
    false
}

/// The files of the unit that `imp`, written in `importer`, names.
fn files_named<'m>(
    module: &'m Module,
    importer: &'m PeerFile,
    imp: &'m Import,
) -> impl Iterator<Item = &'m PeerFile> + 'm {
    module.peer_files.iter().filter(move |pf| import_names_file(imp, importer, pf))
}

/// The name `imp` re-exports as `name` (`None` when it does not): a whole-module
/// `export import` passes every name on as itself, a selective one the listed
/// names under their public ones.
pub(crate) fn reexported_name<'a>(imp: &'a Import, name: &'a str) -> Option<&'a str> {
    if !imp.is_export {
        return None;
    }
    match &imp.items {
        None => Some(name),
        Some(items) => items.iter().find_map(|it| match &it.alias {
            Some(alias) if alias == name => Some(it.name.as_str()),
            None if it.name == name => Some(it.name.as_str()),
            _ => None,
        }),
    }
}

/// Does `imp`, written in `importer`, name the module of file `target`? By the
/// declared module name, by the file system for a relative import, and by the
/// path suffix for a package import (the checker's W6 rule, №705).
pub(crate) fn import_names_file(imp: &Import, importer: &PeerFile, target: &PeerFile) -> bool {
    if imp.path.is_empty() {
        return false;
    }
    if target.module_name == imp.path {
        return true;
    }
    let target_stem: PathBuf = target.path.with_extension("");
    let target_dir: Option<&Path> = target.path.parent();
    match imp.anchor {
        ImportAnchor::Relative { up } => {
            let Some(mut base) = importer.path.parent().map(Path::to_path_buf) else { return false };
            for _ in 0..up {
                if !base.pop() {
                    return false;
                }
            }
            let joined: PathBuf = imp.path.iter().fold(base, |p, s| p.join(s));
            joined == target_stem || target_dir == Some(joined.as_path())
        }
        ImportAnchor::Package => {
            let ends = |p: &Path| {
                let comps: Vec<String> =
                    p.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
                comps.len() >= imp.path.len() && comps[comps.len() - imp.path.len()..] == imp.path[..]
            };
            ends(&target_stem) || target_dir.map_or(false, ends)
        }
    }
}

/// The file a top-level item was declared in.
pub fn item_file(item: &Item) -> FileId {
    match item {
        Item::Fn(f) => f.span.file_id,
        Item::Test(t) => t.span.file_id,
        Item::Bench(b) => b.span.file_id,
        Item::Const(c) => c.span.file_id,
        Item::Type(t) => t.span.file_id,
        Item::Let(l) => l.span.file_id,
        Item::Lemma(l) => l.span.file_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{ImportItem, TypeDecl, TypeDeclKind};
    use crate::diag::Span;

    /// A file of the unit. `module` is its declared name: an import whose path
    /// is that name names it (`import_names_file`, the first rule).
    fn file(id: FileId, module: &[&str], types: &[&str], imports: Vec<Import>) -> PeerFile {
        PeerFile {
            path: PathBuf::from(module.join(".")),
            file_id: id,
            imports,
            inactive_functions: Default::default(),
            items_here: types
                .iter()
                .map(|t| {
                    Item::Type(TypeDecl { name: t.to_string(), kind: TypeDeclKind::Record(Vec::new()), ..Default::default() })
                })
                .collect(),
            imported_item_names: Default::default(),
            is_entry_module: id == 0,
            module_name: module.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// `export import {module}.{{{declared} as {public}}}` (`{public}` = `{declared}` when omitted).
    fn reexport(module: &[&str], declared: &str, public: &str) -> Import {
        Import {
            path: module.iter().map(|s| s.to_string()).collect(),
            items: Some(vec![ImportItem {
                name: declared.to_string(),
                alias: (public != declared).then(|| public.to_string()),
                span: Span::dummy(),
            }]),
            alias: None,
            is_export: true,
            span: Span::dummy(),
            doc_attrs: Vec::new(),
            anchor: ImportAnchor::Package,
        }
    }

    /// The entry file imports `module` selectively (`{name} as alias`).
    fn unit(entry_imports: Vec<Import>, peers: Vec<PeerFile>) -> Module {
        let entry = file(0, &["entry"], &[], entry_imports);
        Module {
            name: vec!["entry".into()],
            imports: entry.imports.clone(),
            items: Vec::new().into(),
            inactive_functions: Default::default(),
            attrs: Vec::new(),
            doc_attrs: Vec::new(),
            span: Span::dummy(),
            peer_files: std::iter::once(entry).chain(peers).collect(),
            doc: None,
            rebind_shadows: Default::default(),
            consume_reuse_spans: Default::default(),
            consume_match_scrutinees: Default::default(),
            wide_int_spans: Default::default(),
            prelude_missing: None,
            runtime_sync_file: None,
            stdlib_files: Default::default(),
            import_alias_refs: Default::default(),
            static_pack_params: Default::default(),
            resolved_import_files: Default::default(),
            resolved_effect_refs: Default::default(),
            effect_member_refs: Default::default(),
            effect_source_names: Default::default(),
        }
    }

    fn entry_import(module: &[&str], name: &str) -> Import {
        Import { is_export: false, ..reexport(module, name, name) }
    }

    /// Is the type/fn/const alias `{name} as size` of the entry file an alias of a TYPE?
    fn entry_names_type(module: &Module, name: &str) -> bool {
        let types = type_rewrite::type_names(module);
        let by_name = |n: &str| types.contains(n);
        let entry = &module.peer_files[0];
        let imp = &entry.imports[0];
        names_type(module, Some(entry), imp, name, &by_name)
    }

    const ALWAYS: fn(&str) -> bool = |_| true;
    const NEVER: fn(&str) -> bool = |_| false;

    #[test]
    fn names_type_reads_the_declared_kind() {
        // The entry file's own `type Shape` must not make `m.Shape` (a fn) a type.
        let mut m = unit(vec![entry_import(&["m"], "Shape")], vec![file(1, &["m"], &[], vec![])]);
        m.items.push(Item::Type(TypeDecl { name: "Shape".into(), ..Default::default() }));
        assert!(!entry_names_type(&m, "Shape"));
        let m = unit(vec![entry_import(&["m"], "Shape")], vec![file(1, &["m"], &["Shape"], vec![])]);
        assert!(entry_names_type(&m, "Shape"));
    }

    #[test]
    fn names_type_unresolved_import_falls_back_to_the_name() {
        let m = unit(vec![entry_import(&["nowhere"], "T")], vec![]);
        assert!(names_type(&m, Some(&m.peer_files[0]), &m.peer_files[0].imports[0], "T", &ALWAYS));
        assert!(!names_type(&m, Some(&m.peer_files[0]), &m.peer_files[0].imports[0], "T", &NEVER));
        assert!(!names_type(&m, None, &m.peer_files[0].imports[0], "T", &NEVER));
    }

    #[test]
    fn names_type_side_branch_does_not_fall_back_to_the_name() {
        // The facade re-exports `T` from a module no file of the unit names, and
        // a THIRD file declares a type `T` of its own: that one is not it.
        let facade = file(1, &["facade"], &[], vec![reexport(&["nowhere"], "T", "T")]);
        let other = file(2, &["other"], &["T"], vec![]);
        let mut m = unit(vec![entry_import(&["facade"], "T")], vec![facade, other]);
        // The merged unit knows that type, as `type_names` reads it.
        m.items.push(Item::Type(TypeDecl { name: "T".into(), ..Default::default() }));
        assert!(!entry_names_type(&m, "T"));
    }

    #[test]
    fn names_type_cycle() {
        // `a` re-exports `T` from `b`, `b` from `a`; nobody declares `T`.
        let a = file(1, &["a"], &[], vec![reexport(&["b"], "T", "T")]);
        let b = file(2, &["b"], &[], vec![reexport(&["a"], "T", "T")]);
        let m = unit(vec![entry_import(&["a"], "T")], vec![a, b]);
        assert!(!entry_names_type(&m, "T"));
        // ... and the same cycle with the type at its head.
        let a = file(1, &["a"], &["T"], vec![reexport(&["b"], "T", "T")]);
        let b = file(2, &["b"], &[], vec![reexport(&["a"], "T", "T")]);
        let m = unit(vec![entry_import(&["a"], "T")], vec![a, b]);
        assert!(entry_names_type(&m, "T"));
    }

    #[test]
    fn names_type_diamond() {
        // Two facades re-export the same `src.T`; one path is enough, and the
        // state behind both (`src`, `T`) is visited once.
        let f1 = file(1, &["f1"], &[], vec![reexport(&["src"], "T", "T")]);
        let f2 = file(2, &["f2"], &[], vec![reexport(&["src"], "T", "T")]);
        let src = file(3, &["src"], &["T"], vec![]);
        let m = unit(vec![entry_import(&["f1"], "T"), entry_import(&["f2"], "T")], vec![f1, f2, src]);
        for imp in &m.peer_files[0].imports {
            assert!(names_type(&m, Some(&m.peer_files[0]), imp, "T", &NEVER));
        }
    }

    #[test]
    fn names_type_long_chain() {
        // `m0.T0` is `m1.T1` is ... is `m40.T40`, declared there: longer
        // than any chain the import syntax carries today.
        const N: usize = 40;
        let chain: Vec<PeerFile> = (0..N)
            .map(|i| {
                let next = format!("m{}", i + 1);
                file(i as FileId + 1, &[&format!("m{i}")], &[], vec![reexport(&[&next], &format!("T{}", i + 1), &format!("T{i}"))])
            })
            .collect();
        let last = N as FileId + 1;
        let src = file(last, &[&format!("m{N}")], &[&format!("T{N}")], vec![]);
        let m = unit(vec![entry_import(&["m0"], "T0")], chain.clone().into_iter().chain([src]).collect());
        assert!(entry_names_type(&m, "T0"));
        // The same chain down to a fn (no type anywhere), with a type of the
        // ENTRY name declared elsewhere: still not a type.
        let end = file(last, &[&format!("m{N}")], &[], vec![]);
        let other = file(last + 1, &["other"], &["T0"], vec![]);
        let m = unit(vec![entry_import(&["m0"], "T0")], chain.into_iter().chain([end, other]).collect());
        assert!(!entry_names_type(&m, "T0"));
    }

    #[test]
    fn names_type_branching_layers_cost_states_not_paths() {
        // 40 layers, every file re-exporting from BOTH files of the next layer,
        // and no type at the bottom: every state is visited, 2^40 paths.
        const LAYERS: usize = 40;
        let mut peers: Vec<PeerFile> = Vec::new();
        for layer in 0..LAYERS {
            for side in 0..2 {
                let id = (layer * 2 + side) as FileId + 1;
                let me = format!("l{layer}s{side}");
                let imports = (0..2)
                    .map(|next| reexport(&[&format!("l{}s{next}", layer + 1)], "T", "T"))
                    .collect();
                peers.push(file(id, &[&me], &[], imports));
            }
        }
        let m = unit(vec![entry_import(&["l0s0"], "T")], peers);
        let started = std::time::Instant::now();
        assert!(!entry_names_type(&m, "T"));
        assert!(started.elapsed().as_secs() < 5, "a lattice is walked by state");
    }
}
