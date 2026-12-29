//! D355 specialization identity, independent of source coordinates and CU order.

use std::collections::HashMap;

use super::CEmitter;
use crate::ast::{FnDecl, GenericParam, Item, Module, Param, TypeRef};
use crate::diag::{FileId, Span};
use crate::types::ScopedTypeNames;

type DeclaringModule = (String, Vec<String>, Vec<String>);

struct DeclarationNames<'a> {
    modules: HashMap<FileId, DeclaringModule>,
    types: ScopedTypeNames<'a>,
}

impl DeclarationNames<'_> {
    fn owner(&self, span: Span, declaration: &str) -> Result<&DeclaringModule, String> {
        self.modules.get(&span.file_id).ok_or_else(|| {
            format!("Missing declaring module for C specialization identity of `{declaration}` at {span:?}")
        })
    }

    fn ty(&self, ty: &TypeRef, generics: &[GenericParam]) -> String {
        let key = |ty: &TypeRef| self.ty(ty, generics);
        let list = |types: &[TypeRef]| types.iter().map(key).collect::<Vec<_>>();
        let result = |ty: Option<&TypeRef>| ty.map(key).unwrap_or_else(|| "()".into());
        match ty {
            TypeRef::Named {
                path,
                generics: args,
                ..
            } => {
                if let [name] = path.as_slice() {
                    if let Some(index) = generics.iter().position(|g| g.name == *name) {
                        return format!("parameter:{index}");
                    }
                }
                let head = match self.types.bound(ty) {
                    Some(decl) => {
                        format!("{:?}.{}", self.modules.get(&decl.span.file_id), decl.name)
                    }
                    None => path.join("."),
                };
                format!("{head}[{:?}]", list(args))
            }
            TypeRef::Array(elem, _) => format!("slice({})", key(elem)),
            TypeRef::FixedArray(n, elem, _) => format!("array({n},{})", key(elem)),
            TypeRef::Tuple(elems, _) => format!("tuple{:?}", list(elems)),
            TypeRef::Func {
                param_isolation,
                return_isolated,
                params,
                effects,
                return_type,
                extern_abi,
                forbid,
                ..
            } => format!(
                "fn({param_isolation:?},{return_isolated},{extern_abi:?},{:?},{:?},{:?},{})",
                list(params),
                list(effects),
                list(forbid),
                result(return_type.as_deref()),
            ),
            TypeRef::Protocol { methods, .. } => {
                let mut signatures = methods
                    .iter()
                    .map(|m| {
                        let mut scoped = generics.to_vec();
                        scoped.extend(m.generics.iter().cloned());
                        format!(
                            "{:?}",
                            (
                                &m.name,
                                m.is_static,
                                m.receiver_mut,
                                m.receiver_consume,
                                m.return_isolated,
                                self.bounds(&scoped, generics.len()),
                                self.params(&m.params, &scoped),
                                m.effects
                                    .iter()
                                    .map(|ty| self.ty(ty, &scoped))
                                    .collect::<Vec<_>>(),
                                m.return_type.as_ref().map(|ty| self.ty(ty, &scoped)),
                            )
                        )
                    })
                    .collect::<Vec<_>>();
                signatures.sort();
                format!("protocol{signatures:?}")
            }
            TypeRef::Unit(_) => "()".into(),
            TypeRef::Readonly(inner, _) => format!("ro({})", key(inner)),
            TypeRef::Mut(inner, _) => format!("mut({})", key(inner)),
            TypeRef::Uninit(inner, _) => format!("uninit({})", key(inner)),
            TypeRef::Pointer(inner, _) => format!("ptr({})", key(inner)),
            TypeRef::Ref(inner, _) => format!("ref({})", key(inner)),
        }
    }

    fn bounds(&self, generics: &[GenericParam], start: usize) -> Vec<String> {
        generics[start..]
            .iter()
            .map(|g| {
                let mut bounds = g
                    .bounds
                    .iter()
                    .map(|ty| self.ty(ty, generics))
                    .collect::<Vec<_>>();
                bounds.sort();
                format!(
                    "{:?}",
                    (
                        g.origin,
                        g.consume_bound,
                        g.effects_bound,
                        bounds,
                        g.forbid
                            .iter()
                            .map(|ty| self.ty(ty, generics))
                            .collect::<Vec<_>>(),
                        g.default.as_ref().map(|ty| self.ty(ty, generics)),
                    )
                )
            })
            .collect()
    }

    fn params(&self, params: &[Param], generics: &[GenericParam]) -> Vec<String> {
        params
            .iter()
            .map(|p| {
                format!(
                    "{:?}",
                    (
                        p.is_mut,
                        p.consume,
                        p.is_const,
                        p.is_variadic,
                        p.is_static_pack,
                        p.isolation,
                        self.ty(&p.ty, generics),
                    )
                )
            })
            .collect()
    }
}

impl CEmitter {
    pub(super) fn has_open_receiver(f: &FnDecl) -> bool {
        f.receiver.as_ref().is_some_and(|recv| {
            recv.tuple_arity().is_some()
                || recv.slice_depth() > 0
                || f.generics.iter().any(|g| g.name == recv.type_name)
        })
    }

    pub(super) fn collect_method_decl_symbols(&mut self, module: &Module) -> Result<(), String> {
        let modules = module
            .peer_files
            .iter()
            .map(|peer| {
                let (package, directory) =
                    if let Some(source) = module.stdlib_files.get(&peer.file_id) {
                        // The distribution ships these paths relative to the std
                        // source root, without a manifest. Include the canonical
                        // src component used by the checkout's package identity.
                        let directory = std::path::Path::new("src")
                            .join(source.parent().unwrap_or_else(|| std::path::Path::new("")));
                        ("std".to_string(), Some(directory))
                    } else {
                        let manifest = crate::manifest::find_manifest(&peer.path);
                        let directory = manifest
                            .as_ref()
                            .and_then(|m| peer.path.parent()?.strip_prefix(&m.manifest_dir).ok())
                            .map(std::path::Path::to_path_buf);
                        (
                            manifest.map(|m| m.package_name).unwrap_or_default(),
                            directory,
                        )
                    };
                let directory = directory
                    .as_ref()
                    .map(|path| {
                        path.iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                (peer.file_id, (package, peer.module_name.clone(), directory))
            })
            .chain(
                std::iter::once((
                    module.span.file_id,
                    (String::new(), module.name.clone(), Vec::new()),
                ))
                .filter(|_| module.peer_files.is_empty()),
            )
            .collect();
        let items = module
            .peer_files
            .iter()
            .flat_map(|peer| &peer.items_here)
            .chain(module.items.iter());
        let names = DeclarationNames {
            modules,
            types: ScopedTypeNames::with_declarations(
                module,
                items.clone().filter_map(|item| {
                    if let Item::Type(ty) = item {
                        Some(ty)
                    } else {
                        None
                    }
                }),
            ),
        };
        // Resolved nominal types also contribute a declaring module to the
        // signature. Validate their provenance before formatting any keys.
        for item in items.clone() {
            if let Item::Type(ty) = item {
                names.owner(ty.span, &ty.name)?;
            }
        }
        let mut digests = HashMap::new();
        for item in items {
            let Item::Fn(f) = item else { continue };
            let Some(recv) = &f.receiver else { continue };
            if (f.generics.is_empty() && recv.tuple_arity().is_none())
                || self.method_decl_symbols.contains_key(&f.span)
            {
                continue;
            }
            let generics = &f.generics;
            let receiver = names.ty(
                &recv.receiver_ty.clone().unwrap_or_else(|| TypeRef::Named {
                    path: vec![recv.type_name.clone()],
                    generics: recv.generics.clone(),
                    span: recv.span,
                }),
                generics,
            );
            // Preserve the established encoding for owned declarations.
            let owner = Some(names.owner(f.span, &f.name)?);
            let signature = format!(
                "{:?}",
                (
                    owner,
                    &f.name,
                    (&recv.kind, recv.mutable, recv.consume, receiver),
                    names.bounds(generics, 0),
                    names.params(&f.params, generics),
                    f.effects
                        .iter()
                        .map(|ty| names.ty(ty, generics))
                        .collect::<Vec<_>>(),
                    f.return_type.as_ref().map(|ty| names.ty(ty, generics)),
                    f.return_isolated,
                    f.return_is_const,
                )
            );
            let digest = crate::verify::cache::fnv1a_hash(&signature);
            if digests
                .get(&digest)
                .is_some_and(|previous| previous != &signature)
            {
                return Err(format!(
                    "C specialization identity collision for method `{}`",
                    f.name
                ));
            }
            digests.insert(digest, signature);
            self.method_decl_symbols.insert(f.span, digest);
        }
        Ok(())
    }

    pub(super) fn qualify_method_instance(&self, base: String, f: &FnDecl) -> String {
        match self.method_decl_symbols.get(&f.span) {
            Some(digest) => format!("{base}__ov{digest:016x}"),
            None => base,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::PeerFile;

    #[test]
    fn d355_specialization_rejects_missing_owner_in_merged_items() {
        crate::testing::on_compiler_stack(|| {
            let mut module = crate::parser::parse("module entry\nfn gen[T] @probe() -> int => 1\n")
                .expect("parse the method");
            module.peer_files.push(PeerFile {
                path: "unrelated.nv".into(),
                file_id: 1,
                imports: Vec::new(),
                items_here: Vec::new(),
                inactive_functions: Default::default(),
                imported_item_names: Default::default(),
                is_entry_module: false,
                module_name: vec!["unrelated".to_owned()],
            });
            let error = CEmitter::new()
                .collect_method_decl_symbols(&module)
                .unwrap_err();
            assert!(
                error.contains("Missing declaring module") && error.contains("`probe`"),
                "{error}"
            );
        });
    }
}
