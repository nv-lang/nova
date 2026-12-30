//! Source-scoped type lookup over the import resolver's file identities.

use super::*;
use crate::diag::FileId;

pub(crate) struct ScopedTypeNames<'a> {
    module: &'a Module,
    files: HashMap<FileId, &'a PeerFile>,
    declarations: HashMap<FileId, HashMap<&'a str, &'a TypeDecl>>,
}

impl<'a> ScopedTypeNames<'a> {
    pub(super) fn module(&self) -> &'a Module {
        self.module
    }

    pub(super) fn new(module: &'a Module) -> Self {
        Self::with_declarations(
            module,
            module.items.iter().filter_map(|item| {
                if let Item::Type(decl) = item {
                    Some(decl)
                } else {
                    None
                }
            }),
        )
    }

    pub(crate) fn with_declarations(
        module: &'a Module,
        types: impl Iterator<Item = &'a TypeDecl>,
    ) -> Self {
        let mut declarations = HashMap::<_, HashMap<_, _>>::new();
        for decl in types {
            declarations
                .entry(decl.span.file_id)
                .or_default()
                .insert(decl.name.as_str(), decl);
        }
        Self {
            module,
            files: module
                .peer_files
                .iter()
                .map(|file| (file.file_id, file))
                .collect(),
            declarations,
        }
    }

    fn imports(&self, file: FileId) -> &'a [Import] {
        self.files.get(&file).map_or_else(
            || {
                if file == self.module.span.file_id {
                    self.module.imports.as_slice()
                } else {
                    &[]
                }
            },
            |peer| peer.imports.as_slice(),
        )
    }

    fn same_physical_module(&self, caller: FileId, decl: FileId) -> bool {
        self.files
            .get(&caller)
            .zip(self.files.get(&decl))
            .is_some_and(|(caller, decl)| {
                caller.module_name == decl.module_name && caller.path.parent() == decl.path.parent()
            })
    }

    pub(crate) fn bound(&self, bound: &TypeRef) -> Option<&'a TypeDecl> {
        let TypeRef::Named { path, span, .. } = bound else {
            return None;
        };
        let (name, qualifier) = path.split_last()?;
        let name = self.written_name(name, *span);
        self.resolve(name, qualifier, *span).or_else(|| {
            if qualifier.len() > 1 {
                let imports = self
                    .imports(span.file_id)
                    .iter()
                    .filter(|import| import.path == qualifier)
                    .map(|import| (import.span, name));
                if let Some(decl) = self.resolve_exports(imports.collect()) {
                    return Some(decl);
                }
            }
            self.prelude_type(name, qualifier, *span)
        })
    }

    pub(super) fn type_set(&self, bound: &TypeRef) -> Option<&'a TypeDecl> {
        if let Some(decl) = self.bound(bound) {
            return matches!(decl.kind, TypeDeclKind::TypeSet(_)).then_some(decl);
        }
        let TypeRef::Named { path, span, .. } = bound else { return None };
        let [name] = path.as_slice() else { return None };
        // Prelude sets such as SignedInts are implicit bounds even when
        // their declaration is not exported by the prelude module.
        self.prelude_matching(name, &[], *span, |decl| matches!(decl.kind, TypeDeclKind::TypeSet(_)))
    }

    pub(super) fn set_receiver(&self, method: &FnDecl) -> Option<&'a TypeDecl> {
        let receiver = method.receiver.as_ref()?;
        let generic = method.generics.iter().find(|g| g.name == receiver.type_name)?;
        generic.bounds.iter().find_map(|bound| self.type_set(bound))
    }

    /// The prelude's exported declarations are available to language-level
    /// consumers even when the rolling facade does not re-export their names.
    pub(super) fn prelude_type(
        &self,
        name: &str,
        qualifier: &[String],
        at: Span,
    ) -> Option<&'a TypeDecl> {
        self.prelude_matching(name, qualifier, at, |decl| decl.is_export)
    }

    fn prelude_matching(
        &self, name: &str, qualifier: &[String], at: Span,
        accepts: impl Fn(&TypeDecl) -> bool,
    ) -> Option<&'a TypeDecl> {
        if qualifier.is_empty()
            && self.imports(at.file_id).iter().any(|import| {
                import
                    .items
                    .iter()
                    .flatten()
                    .any(|item| item.alias.as_deref().unwrap_or(&item.name) == name)
            })
        {
            // A failed explicit binding must not capture a prelude homonym.
            return None;
        }
        let candidates = self
            .module
            .stdlib_files
            .iter()
            .filter_map(|(file, relative)| {
                let peer = self.files.get(file)?;
                let matches = if qualifier.is_empty() {
                    relative.starts_with("prelude")
                } else {
                    qualifier.first().is_some_and(|segment| segment == "std")
                        && (peer.module_name == qualifier
                            || peer.module_name.as_slice() == &qualifier[1..])
                };
                let decl = *self.declarations.get(file)?.get(name)?;
                (matches && !decl.file_private && accepts(decl)).then_some(decl)
            });
        unique_decl(candidates)
    }

    pub(super) fn missing_segment<'b>(&self, path: &'b [String], at: Span) -> &'b str {
        let (name, qualifier) = path.split_last().expect("named type has a path");
        match qualifier {
            [] => name,
            [head]
                if self.imports(at.file_id).iter().any(|import| {
                    import.items.is_none()
                        && import.alias.as_ref().or_else(|| import.path.last()) == Some(head)
                        && self.module.resolved_import_files.contains_key(&import.span)
                }) =>
            {
                name
            }
            [head, ..] if head == "std" && !self.module.stdlib_files.is_empty() => qualifier[1..]
                .iter()
                .enumerate()
                .find(|(index, _)| {
                    !self
                        .module
                        .stdlib_files
                        .keys()
                        .filter_map(|file| self.files.get(file))
                        .any(|file| {
                            file.module_name.starts_with(&qualifier[..index + 2])
                                || file.module_name.starts_with(&qualifier[1..index + 2])
                        })
                })
                .map_or(name.as_str(), |(_, segment)| segment.as_str()),
            [head, ..] => head,
        }
    }

    /// The alias pass keeps declaration names in the AST. Import lookup
    /// starts with the public spelling, including for renamed re-exports.
    pub(super) fn written_name<'b>(&'b self, name: &'b str, at: Span) -> &'b str {
        self.module
            .import_alias_refs
            .get(&at)
            .filter(|reference| reference.member_renamed && reference.name == name)
            .map_or(name, |reference| reference.alias.as_str())
    }

    /// D289: a bare import binds a namespace prefix, and only a selective
    /// import binds a bare member. Follow the resolver's actual file edges,
    /// including each facade's own export edges and public spellings.
    pub(crate) fn resolve(
        &self,
        name: &str,
        qualifier: &[String],
        at: Span,
    ) -> Option<&'a TypeDecl> {
        if qualifier.is_empty() {
            if let Some(owner) = self.module.resolved_effect_refs.get(&at) {
                if let Some(decl) = self
                    .declarations
                    .get(&owner.file_id)
                    .and_then(|types| types.get(name))
                {
                    if decl.span == *owner {
                        return Some(*decl);
                    }
                }
            }
        }
        let imports = self.imports(at.file_id);
        let mut frontier = Vec::new();
        match qualifier {
            [] => {
                if let Some(decl) = self
                    .declarations
                    .get(&at.file_id)
                    .and_then(|types| types.get(name))
                {
                    return Some(*decl);
                }
                let peers = self.declarations.iter().filter_map(|(&file, types)| {
                    let decl = types.get(name)?;
                    (!decl.file_private && self.same_physical_module(at.file_id, file))
                        .then_some(*decl)
                });
                if let Some(decl) = unique_decl(peers) {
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
                    import.items.is_none()
                        && import.alias.as_ref().or_else(|| import.path.last()) == Some(prefix)
                });
                let source = matching.next()?;
                let files = self.module.resolved_import_files.get(&source.span)?;
                if matching
                    .any(|other| self.module.resolved_import_files.get(&other.span) != Some(files))
                {
                    return None;
                }
                frontier.push((source.span, name));
            }
            _ => return None,
        }

        self.resolve_exports(frontier)
    }

    fn resolve_exports<'b>(&'b self, mut frontier: Vec<(Span, &'b str)>) -> Option<&'a TypeDecl> {
        let mut visited = HashSet::new();
        let mut candidates = Vec::new();
        while let Some((source, name)) = frontier.pop() {
            for file in self
                .module
                .resolved_import_files
                .get(&source)
                .into_iter()
                .flatten()
            {
                if !visited.insert((*file, name)) {
                    continue;
                }
                if let Some(decl) = self
                    .declarations
                    .get(file)
                    .and_then(|types| types.get(name))
                {
                    if decl.is_export && !decl.file_private {
                        candidates.push(*decl);
                    }
                }
                for import in self.imports(*file) {
                    if let Some(original) = crate::import_alias::reexported_name(import, name) {
                        frontier.push((import.span, original));
                    }
                }
            }
        }
        unique_decl(candidates.into_iter())
    }
}

fn unique_decl<'a>(mut candidates: impl Iterator<Item = &'a TypeDecl>) -> Option<&'a TypeDecl> {
    let first = candidates.next()?;
    candidates
        .all(|decl| decl.span == first.span)
        .then_some(first)
}
