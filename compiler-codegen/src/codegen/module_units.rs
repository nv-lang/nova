// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{hash_map::DefaultHasher, BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::hash::{Hash, Hasher};

use crate::ast::Module;
use crate::diag::FileId;

pub struct ProgramModules {
    pub common_h: String,
    pub modules: BTreeMap<String, String>,
}

pub(super) struct ModuleUnits {
    entry: String,
    owners: HashMap<FileId, String>,
    modules: BTreeMap<String, String>,
    private_symbols: HashSet<String>,
    instances: BTreeMap<String, (String, String)>,
}

impl ModuleUnits {
    pub(super) fn new(module: &Module) -> Self {
        let entry_key = module.peer_files.iter().find(|peer| peer.is_entry_module)
            .map(|peer| crate::imports::canonical_module_key(std::slice::from_ref(&peer.path)))
            .unwrap_or_default();
        let entry_name = module.name.join(".");
        let mut names = BTreeMap::from([(entry_key.clone(), entry_name)]);
        let mut owners = HashMap::new();
        for peer in &module.peer_files {
            let key = if peer.is_entry_module {
                entry_key.clone()
            } else {
                crate::imports::canonical_module_key(std::slice::from_ref(&peer.path))
            };
            names.entry(key.clone()).or_insert_with(|| peer.module_name.join("."));
            owners.insert(peer.file_id, key);
        }

        // D29 declarations can coincide for distinct paths. Use the same
        // physical identity as import resolution to keep those units apart.
        let mut counts = HashMap::new();
        for name in names.values() {
            *counts.entry(name.clone()).or_insert(0) += 1;
        }
        for (key, name) in &mut names {
            if counts[name] > 1 {
                let mut digest = DefaultHasher::new();
                key.hash(&mut digest);
                let _ = write!(name, "~{:016x}", digest.finish());
            }
        }
        let entry = names[&entry_key].clone();
        let owners = owners.into_iter().map(|(file, key)| (file, names[&key].clone())).collect();
        let modules = names.into_values().map(|name| (name, String::new())).collect();
        Self { entry, owners, modules, private_symbols: HashSet::new(), instances: BTreeMap::new() }
    }

    pub(super) fn push(&mut self, file: FileId, body: &str) {
        let owner = self.owners.get(&file).unwrap_or(&self.entry);
        self.modules.get_mut(owner).expect("module buffer initialized").push_str(body);
    }

    pub(super) fn mark_private(&mut self, symbol: String) {
        self.private_symbols.insert(symbol);
    }

    pub(super) fn insert_instance(
        &mut self,
        name: &str,
        signature: String,
        body: String,
    ) -> Result<(), String> {
        if self.instances.insert(name.to_owned(), (signature, body)).is_some() {
            return Err(format!("Duplicate C definition for generic instance {name}"));
        }
        Ok(())
    }

    pub(super) fn finish(mut self, support: &str, cu_name: &str) -> Result<ProgramModules, String> {
        let instance_names: HashSet<_> = self.instances.keys().map(String::as_str).collect();
        // The runtime header stores argv in TU-local state. Keep generated
        // readers in the entry TU with nova_os_set_args, which is called by main.
        let mut support_with_args = support.to_owned();
        support_with_args.push_str(
            "\nnova_int nova_program_os_arg_count(void) { return os_arg_count(); }\n\
             nova_str nova_program_os_arg_at(nova_int i) { return os_arg_at(i); }\n",
        );
        let (common_h, support, private_decls) = super::split_tu::split_program_support(
            &support_with_args, cu_name, &instance_names, &self.private_symbols,
        )?;
        let include = format!("#include \"{cu_name}_common.h\"\n");
        self.modules.get_mut(&self.entry).expect("entry module buffer initialized")
            .push_str(support.strip_prefix(&include).unwrap_or(&support));

        // Index concrete C symbol references, including uses through function pointers.
        // Each module receives prototypes and the transitive closure of its instances.
        let references = |text: &str| {
            super::split_tu::c_words(text)
                .filter_map(|word| instance_names.get(word).copied())
                .collect::<BTreeSet<_>>()
        };
        let dependencies: HashMap<_, _> = self.instances.iter()
            .map(|(name, (_, body))| (name.as_str(), references(body)))
            .collect();
        for (module, body) in &mut self.modules {
            let mut used = references(body);
            let mut pending: Vec<_> = used.iter().copied().collect();
            while let Some(name) = pending.pop() {
                for &dependency in &dependencies[name] {
                    if used.insert(dependency) {
                        pending.push(dependency);
                    }
                }
            }

            let mut unit = include.clone();
            if module != &self.entry {
                unit.push_str(
                    "#define os_arg_count nova_program_os_arg_count\n\
                     #define os_arg_at nova_program_os_arg_at\n",
                );
            }
            for name in &used {
                let (signature, _) = &self.instances[*name];
                let _ = writeln!(unit, "static {signature};");
            }
            let private_used: BTreeSet<_> = std::iter::once(body.as_str())
                .chain(used.iter().map(|name| self.instances[*name].1.as_str()))
                .flat_map(super::split_tu::c_words)
                .filter_map(|word| private_decls.get_key_value(word))
                .map(|(name, _)| name)
                .collect();
            for name in private_used {
                unit.push_str(&private_decls[name]);
            }
            unit.push_str(body);
            for name in used {
                unit.push_str(&self.instances[name].1);
            }
            *body = unit;
        }
        Ok(ProgramModules { common_h, modules: self.modules })
    }
}
