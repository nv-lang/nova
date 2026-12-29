//! Lower source-scoped user effects to the names used by flat compiler tables.

use crate::ast::{EffectSourceName, ImportAliasRef, Item, Module, TypeDecl, TypeDeclKind};
use crate::diag::Span;
use crate::types::ScopedTypeNames;
use std::collections::HashMap;
use std::fmt::Write;

pub(super) struct EffectIdentities {
    declarations: HashMap<Span, String>,
    pub(super) source_names: HashMap<String, EffectSourceName>,
}

impl EffectIdentities {
    pub(super) fn new(module: &Module) -> Self {
        let mut declarations = HashMap::new();
        let mut source_names = HashMap::new();
        let peers: HashMap<_, _> = module
            .peer_files
            .iter()
            .map(|peer| (peer.file_id, peer))
            .collect();
        let mut counts = HashMap::new();
        for item in &module.items {
            if let Item::Type(ty) = item {
                *counts.entry(ty.name.as_str()).or_insert(0) += 1;
            }
        }
        for item in &module.items {
            let Item::Type(ty) = item else { continue };
            // Runtime-backed standard effects retain their fixed ABI.
            if !matches!(ty.kind, TypeDeclKind::Effect(_))
                || module.stdlib_files.contains_key(&ty.span.file_id)
            {
                continue;
            }
            let Some(peer) = peers.get(&ty.span.file_id) else {
                continue;
            };
            let manifest = crate::manifest::find_manifest(&peer.path);
            let source = manifest
                .as_ref()
                .and_then(|m| peer.path.strip_prefix(&m.manifest_dir).ok())
                .unwrap_or(&peer.path);
            let package = manifest.as_ref().map_or("", |m| m.package_name.as_str());
            // D134-style framing for the declared module and type. Include
            // the physical source to distinguish equal module spellings.
            // Neither the imports nor their file numbering enters the name.
            let mut identity = String::new();
            for part in std::iter::once(package)
                .chain(peer.module_name.iter().map(String::as_str))
                .chain(std::iter::once(ty.name.as_str()))
            {
                let _ = write!(identity, "{}{part}", part.len());
            }
            for component in source.components() {
                let part = component.as_os_str().to_string_lossy();
                let _ = write!(identity, "{}:{part}", part.len());
            }
            // Bound the C identifier even for long paths and escape all path bytes.
            let hash = identity.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
            let fresh = format!("{}__nova_effect_{hash:016x}", ty.name);
            let label = if counts[ty.name.as_str()] > 1 {
                format!("{} ({})", ty.name, source.display())
            } else {
                ty.name.clone()
            };
            source_names.insert(
                fresh.clone(),
                EffectSourceName {
                    name: ty.name.clone(),
                    diagnostic_label: label,
                },
            );
            declarations.insert(ty.span, fresh);
        }
        Self {
            declarations,
            source_names,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.declarations.is_empty()
    }

    pub(super) fn rename(&self, ty: &mut TypeDecl) {
        if let Some(name) = self.declarations.get(&ty.span) {
            ty.name.clone_from(name);
        }
    }
}

pub(super) struct EffectOwners<'a> {
    pub(super) identities: &'a EffectIdentities,
    pub(super) names: ScopedTypeNames<'a>,
}

impl EffectOwners<'_> {
    /// String-valued effect attributes follow the same declaration lookup as
    /// type positions, before their consumers compare the lowered identities.
    pub(super) fn rewrite_attribute_effect(&self, effect: &mut String, at: Span) {
        if let Some((name, _, _)) = self.resolve(at, std::slice::from_ref(effect)) {
            *effect = name.to_string();
        }
    }

    pub(super) fn resolve(
        &self,
        at: Span,
        path: &[String],
    ) -> Option<(&str, Span, Option<ImportAliasRef>)> {
        let (written, qualifier) = path.split_last()?;
        let owner = self.names.resolve(written, qualifier, at)?;
        let name = self.identities.declarations.get(&owner.span)?;
        // Preserve the written prefix/member for unused-import accounting.
        let reference =
            (!qualifier.is_empty() || owner.span.file_id != at.file_id).then(|| ImportAliasRef {
                alias: qualifier.first().unwrap_or(written).clone(),
                name: written.clone(),
                path: Vec::new(),
                member_renamed: false,
            });
        Some((name.as_str(), owner.span, reference))
    }
}
