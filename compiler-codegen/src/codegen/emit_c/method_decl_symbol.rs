//! D355 specialization identity, independent of source coordinates and CU order.

use std::collections::HashMap;

use super::CEmitter;
use crate::ast::{FnDecl, GenericParam, Item, Module, Param, TypeRef};
use crate::diag::FileId;
use crate::types::ScopedTypeNames;

struct DeclarationNames<'a> {
    modules: HashMap<FileId, (String, Vec<String>, Vec<String>)>,
    types: ScopedTypeNames<'a>,
}

impl DeclarationNames<'_> {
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
                let manifest = crate::manifest::find_manifest(&peer.path);
                let package = if module.stdlib_files.contains_key(&peer.file_id) {
                    "std".to_string()
                } else {
                    manifest
                        .as_ref()
                        .map(|m| m.package_name.clone())
                        .unwrap_or_default()
                };
                let directory = manifest
                    .as_ref()
                    .and_then(|m| peer.path.parent()?.strip_prefix(&m.manifest_dir).ok())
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
            let owner = names.modules.get(&f.span.file_id);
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
