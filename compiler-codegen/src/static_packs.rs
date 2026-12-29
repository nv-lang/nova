//! D529 instantiation before ordinary module checking and native codegen.

use std::collections::{HashMap, HashSet};

use crate::ast::{ExprId, FnBody, FnDecl, ImportAliasRef, Item, Module, TypeRef};
use crate::diag::{Diagnostic, FileId, Span};
use crate::types::{StaticPackCall, StaticPackSignature};

fn template(item: &Item) -> Option<&FnDecl> {
    let Item::Fn(f) = item else { return None };
    f.params.last().is_some_and(|param| param.is_static_pack).then_some(f)
}

/// Keep source identities in the cache key. Equal callable types alone do
/// not imply equal attributes, and two nominal types can share their spelling.
fn instance_key(call: &StaticPackCall, signature: &StaticPackSignature) -> String {
    fn sorted(bindings: &HashMap<String, TypeRef>) -> Vec<(&String, &TypeRef)> {
        let mut entries: Vec<_> = bindings.iter().collect();
        entries.sort_by(|(left, _), (right, _)| left.cmp(right));
        entries
    }

    let positional = call.positions.iter().map(|pos| {
        (&pos.ty, &pos.declaration, sorted(&pos.bindings))
    }).collect::<Vec<_>>();
    format!("{:?}:{:?}:{:?}", call.callee, sorted(&signature.bindings), positional)
}

/// Instantiate every reachable call, then remove the generic templates from
/// the runtime module. Discovery repeats because a specialized body can
/// itself call a static function.
pub(crate) fn lower_module(
    module: &mut Module,
) -> Result<Option<HashMap<ExprId, crate::types::ResolvedType>>, Vec<Diagnostic>> {
    let templates: HashMap<_, _> = module.items.iter().filter_map(template)
        .map(|decl| (decl.span, decl.clone())).collect();
    if templates.is_empty() {
        return Ok(None);
    }

    let file_modules: HashMap<_, _> = module.peer_files.iter()
        .map(|peer| (peer.file_id, peer.module_name.clone())).collect();
    let mut parameter_origins = HashMap::new();
    let mut instances = HashMap::<String, String>::new();
    let mut next_origin = templates.values().map(|decl| decl.span.end).max().unwrap_or_default();
    for _ in 0..128 {
        let calls = crate::types::resolve_static_pack_calls(module, &parameter_origins)?;
        if calls.is_empty() {
            module.items.retain(|item| template(item).is_none());
            for peer in &mut module.peer_files {
                peer.items_here.retain(|item| template(item).is_none());
            }
            return Ok(Some(crate::number_exprs::number_exprs(module)));
        }

        let mut calls: Vec<_> = calls.into_iter().collect();
        calls.sort_unstable_by_key(|(id, _)| id.0);
        let mut rewrites = HashMap::new();
        let mut visibility = HashMap::<FileId, HashSet<String>>::new();
        let mut declarations = Vec::new();
        for (id, mut call) in calls {
            let Some(template) = templates.get(&call.callee) else {
                return Err(vec![Diagnostic::new("static pack has no available template (D529)", call.at)]);
            };
            let Some(signature) = call.signature.take() else {
                let at = call.positions.iter().find(|pos| pos.ty.is_none())
                    // With all types known, a required row projection can
                    // still fail on a position without a callable row.
                    .or_else(|| call.positions.iter().find(|pos| pos.effects.is_none()))
                    .map_or(call.at, |pos| pos.argument_span);
                return Err(vec![Diagnostic::new(
                    "cannot determine a concrete static pack specialization (D529)", at,
                ).with_note_at("static pack declared here", call.callee)]);
            };
            let key = instance_key(&call, &signature);
            let name = match instances.get(&key) {
                Some(name) => name.clone(),
                None => {
                    let Some(body) = call.body.take().filter(|body| !matches!(body, FnBody::External)) else {
                        return Err(vec![Diagnostic::new("static pack requires a Nova body (D529)", call.callee)]);
                    };
                    let name = format!("__nova_pack_{}_{}", template.name, instances.len());
                    let mut decl = template.clone();
                    next_origin += 1;
                    decl.span = Span::with_file(template.span.start, next_origin, template.span.file_id);
                    decl.name = name.clone();
                    decl.params = signature.params;
                    let fixed = decl.params.len() - call.positions.len();
                    let origins: HashMap<_, _> = decl.params[fixed..].iter().zip(&call.positions)
                        .filter_map(|(param, pos)| {
                            Some((param.name.clone(), pos.declaration.as_ref()?.span))
                        }).collect();
                    if !origins.is_empty() {
                        module.static_pack_params.insert(decl.span, origins);
                    }
                    parameter_origins.insert(decl.span, decl.params[fixed..].iter().zip(&call.positions)
                        .filter_map(|(param, pos)| Some((param.name.clone(), pos.declaration.clone()?)))
                        .collect());
                    decl.effects = signature.effects;
                    decl.return_type = signature.return_type;
                    decl.generics.clear();
                    decl.attr_uses.clear();
                    decl.body = body;
                    decl.file_private = false;
                    decl.is_export = false;
                    instances.insert(key, name.clone());
                    declarations.push(decl);
                    name
                }
            };
            // The import still supplied the call even though its executable
            // callee now has a compiler-generated name.
            if let Some(origin) = file_modules.get(&call.callee.file_id) {
                if file_modules.get(&call.at.file_id) != Some(origin) {
                    let reference = module.import_alias_refs.entry(call.at).or_insert_with(|| ImportAliasRef {
                        alias: call.written_name, name: name.clone(), path: origin.clone(), member_renamed: true,
                    });
                    reference.name = name.clone();
                }
            }
            visibility.entry(call.at.file_id).or_default().insert(name.clone());
            rewrites.insert(id, name);
        }

        crate::number_exprs::write_static_pack_callees(module, &rewrites);
        for peer in &mut module.peer_files {
            if let Some(names) = visibility.get(&peer.file_id) {
                peer.imported_item_names.extend(names.iter().cloned());
            }
            peer.items_here.extend(declarations.iter()
                .filter(|f| f.span.file_id == peer.file_id).cloned().map(Item::Fn));
        }
        module.items.extend(declarations.into_iter().map(Item::Fn));
        crate::number_exprs::number_exprs(module);
    }

    Err(vec![Diagnostic::new(
        "static pack instantiation did not converge (D529)", module.span,
    )])
}

#[cfg(test)]
mod tests {
    use super::lower_module;

    #[test]
    fn d529_opaque_pack_argument_owns_specialization_diagnostic() {
        let cases = [
            include_str!("../../spec_tests/conformance/neg/neg_d529_opaque_pack_forward.nv"),
            include_str!("../../spec_tests/conformance/neg/neg_d529_opaque_pack_reverse.nv"),
        ];
        for strict in [false, true] {
            for source in cases {
                let mut module = crate::parser::parse(source).expect("opaque pack fixture parses");
                crate::alpha_rename::alpha_rename(&mut module);
                crate::number_exprs::number_exprs(&mut module);
                let errors = crate::strict_effects::with_test_strict_effects(strict, || {
                    lower_module(&mut module)
                }).expect_err("opaque pack cannot be specialized");
                let [error] = errors.as_slice() else { panic!("expected one D529 diagnostic: {errors:?}") };
                assert_eq!(error.message, "cannot determine a concrete static pack specialization (D529)");
                assert_eq!(&source[error.span.start..error.span.end], "opaque");
                assert_eq!(Some(error.span.start), source.find("opaque, // nova:expect"));
            }
        }
    }
}
