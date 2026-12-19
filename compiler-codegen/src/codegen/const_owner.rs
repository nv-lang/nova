//! #2569: declaration identity survives the rewrite of two aliases to one spelling.
use super::emit_c::CEmitter;
use crate::ast::{Expr, Item, Module};
use crate::diag::{FileId, Span};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct ConstOwners {
    pub by_file: HashMap<(FileId, String), String>,
    pub types: HashMap<String, String>,
    by_use: HashMap<Span, (String, String)>,
}

impl CEmitter {
    /// Resolve before sorting initializers. Emission order cannot select an owner.
    pub(super) fn index_const_owners(&mut self, module: &Module) {
        let mut exports = HashMap::new();
        for peer in &module.peer_files {
            for item in &peer.items_here {
                if let Item::Const(c) = item {
                    if c.is_export {
                        exports
                            .entry(c.name.as_str())
                            .or_insert_with(Vec::new)
                            .push((peer, self.const_decl_key(c)));
                    }
                }
            }
        }
        let mut locals = HashMap::new();
        for (name, defs) in exports.iter().filter(|(_, defs)| defs.len() > 1) {
            for (owner, key) in defs {
                if let Some(path) = self.emit_file_module.get(&owner.file_id) {
                    locals
                        .entry(path)
                        .or_insert_with(Vec::new)
                        .push((*name, key));
                }
            }
        }
        let mut aliases = HashMap::new();
        for peer in &module.peer_files {
            if let Some(own) = self
                .emit_file_module
                .get(&peer.file_id)
                .and_then(|path| locals.get(path))
            {
                for &(name, key) in own {
                    self.const_owners
                        .by_file
                        .insert((peer.file_id, name.to_owned()), key.clone());
                }
            }
            for import in &peer.imports {
                let Some(items) = &import.items else { continue };
                for item in items {
                    let Some(defs) = exports.get(item.name.as_str()) else {
                        continue;
                    };
                    let mut matches = defs.iter().filter(|(owner, _)| {
                        crate::import_alias::import_names_file(import, peer, owner)
                    });
                    let Some((_, key)) = matches.next() else {
                        continue;
                    };
                    if matches.next().is_some() {
                        continue;
                    }
                    if let Some(alias) = &item.alias {
                        aliases.insert((peer.file_id, alias.as_str()), key);
                    } else if defs.len() > 1 {
                        self.const_owners
                            .by_file
                            .insert((peer.file_id, item.name.clone()), key.clone());
                    }
                }
            }
        }
        for (&at, reference) in &module.import_alias_refs {
            let Some(defs) = exports.get(reference.name.as_str()) else {
                continue;
            };
            // Re-export aliases carry the facade's original path.
            let key = aliases
                .get(&(at.file_id, reference.alias.as_str()))
                .copied()
                .or_else(|| {
                    let mut candidates = defs.iter().filter(|(owner, _)| {
                        owner.module_name.ends_with(&reference.path)
                            || reference.path.ends_with(&owner.module_name)
                    });
                    let (_, key) = candidates.next()?;
                    candidates.next().is_none().then_some(key)
                });
            if let Some(key) = key {
                self.const_owners
                    .by_use
                    .insert(at, (reference.name.clone(), key.clone()));
            }
        }
    }

    pub(super) fn alias_const_key(&self, at: Span, name: &str) -> Option<&str> {
        let (decl, key) = self.const_owners.by_use.get(&at)?;
        (decl == name).then_some(key)
    }

    /// The flat variable table cannot distinguish two aliases of different types.
    pub(super) fn selected_const_type(&self, at: Span, name: &str) -> Option<&String> {
        let key = self.alias_const_key(at, name).or_else(|| {
            if self.is_local_read(name) {
                return None;
            }
            self.const_owners
                .by_file
                .get(&(at.file_id, name.to_owned()))
                .map(String::as_str)
        })?;
        self.const_owners.types.get(key)
    }

    /// Retain the use site until after resolution. Deduplicating bare names
    /// first loses one edge in an expression such as left - right.
    pub(super) fn const_dependencies(&self, file: FileId, value: &Expr) -> Vec<String> {
        let mut reads = Vec::new();
        crate::free_idents::collect_truly_free_idents(value, &mut HashSet::new(), &mut reads);
        let mut deps = HashSet::new();
        for (name, at) in reads {
            let key = at
                .and_then(|span| self.alias_const_key(span, &name))
                .map(str::to_owned)
                .unwrap_or_else(|| self.init_dep_sym(file, &name));
            deps.insert(key);
        }
        deps.into_iter().collect()
    }
}
