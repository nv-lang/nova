//! D516. Bind an explicit builder to an implementation, never to its result type.
//! In particular the slot index must only see record attributes from D511.

use super::{last, named_path, Info};
use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::parser::impl_spec_base_name;
use crate::types::{check_signature_match_with_subst, impl_substitution, render_type_ref};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub(super) struct Rule {
    pub builder: String,
    pub result: String,
    origin: String,
    span: Span,
}

#[derive(Default)]
pub(super) struct Inheritance {
    pub methods: HashMap<Span, Rule>,
    pub rules: HashMap<(String, String, usize), Rule>,
    pub contract_types: HashSet<String>,
}

fn result_name(ty: &TypeRef, owner: &str) -> String {
    let name = render_type_ref(ty);
    if name == "Self" {
        owner.to_owned()
    } else {
        name
    }
}

impl Rule {
    fn check(
        info: &Info,
        types: &HashMap<&str, &TypeDecl>,
        proto: &TypeDecl,
        method: &EffectMethod,
        attr: &RequirementBuilder,
    ) -> Result<Self, Diagnostic> {
        let b = &attr.name;
        let origin = format!("{}.{}", proto.name, method.name);
        let fail = |code: &str, message: &str| {
            Diagnostic::new(
                format!(
                    "[{code}] `#from_items({b})` on requirement `{origin}`: {message}"
                ),
                attr.span,
            )
        };
        let Some(builder) = types.get(b.as_str()) else {
            return Err(fail("E_FROM_ITEMS_NO_BUILDER", "unknown builder type"));
        };
        if !builder.generics.is_empty() {
            return Err(fail("E_FROM_ITEMS_TARGET", "the builder must be a non-generic type"));
        }
        let members = |name: &str| {
            info.fns
                .iter()
                .filter(|f| f.owner.as_ref() == Some(b) && f.name == name)
                .collect::<Vec<_>>()
        };
        if !matches!(&members("new")[..], [f] if f.is_ctor()
            && f.return_type.as_ref().is_some_and(|ty| result_name(ty, b) == *b))
        {
            return Err(fail(
                "E_FROM_ITEMS_NO_CTOR",
                "expected one static `new(cap int = ...)` returning the builder",
            ));
        }
        if !members("push").iter().any(|f| f.is_push()) {
            return Err(fail(
                "E_FROM_ITEMS_NO_PUSH",
                "expected `mut @push(x T)` with one positional parameter",
            ));
        }
        let finishes = members("finish");
        let finish = match &finishes[..] {
            [f] if f.is_finish() => f.return_type.as_ref(),
            _ => None,
        };
        let (Some(ty), Some(expected)) = (finish, method.return_type.as_ref()) else {
            return Err(fail(
                "E_FROM_ITEMS_NO_FINISH",
                "expected one `consume @finish() -> R` and a declared requirement result",
            ));
        };
        let result = result_name(ty, b);
        let mut dependent: HashSet<_> = proto
            .generics
            .iter()
            .chain(&method.generics)
            .map(|p| p.name.clone())
            .collect();
        dependent.insert("Self".into());
        // D515 owns the hidden result. Keep the signature intact and let
        // BoundCtx verify the concrete finish result even for an unused requirement.
        if expected.gen_result_bound().is_none()
            && !expected.uses_any_type_param(&dependent)
            && render_type_ref(expected) != result
        {
            return Err(fail(
                "E_FROM_ITEMS_NO_FINISH",
                &format!(
                    "expected `consume @finish() -> {}`, found `{result}`",
                    render_type_ref(expected)
                ),
            ));
        }
        Ok(Self {
            builder: b.clone(),
            result,
            origin,
            span: attr.span,
        })
    }
}

/// Follow protocol embeds without changing the owner of the attribute.
fn requirements<'a>(
    types: &HashMap<&str, &'a TypeDecl>,
    proto: &'a TypeDecl,
    seen: &mut HashSet<Span>,
    out: &mut Vec<(&'a TypeDecl, &'a EffectMethod)>,
) {
    if !seen.insert(proto.span) {
        return;
    }
    if let TypeDeclKind::Protocol { methods, embeds } = &proto.kind {
        out.extend(
            methods
                .iter()
                .filter(|m| m.items_builder.is_some())
                .map(|m| (proto, m)),
        );
        for embed in embeds {
            if let Some(parent) = named_path(embed).and_then(last).and_then(|n| types.get(n)) {
                requirements(types, parent, seen, out);
            }
        }
    }
}

impl Inheritance {
    pub fn lookup(&self, proto: &str, name: &str, arity: usize) -> Option<&Rule> {
        self.rules.get(&(
            proto.to_owned(),
            name.trim_start_matches('@').to_owned(),
            arity,
        ))
    }

    pub fn collect(module: &Module, info: &Info, errors: &mut Vec<Diagnostic>) -> Self {
        let mut bindings = Self::default();
        if !module.items.iter().any(|item| {
            matches!(item, Item::Type(t)
            if matches!(&t.kind, TypeDeclKind::Protocol { methods, .. }
                if methods.iter().any(|m| m.items_builder.is_some())))
        }) {
            return bindings;
        }
        let types: HashMap<_, _> = module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Type(t) => Some((t.name.as_str(), t)),
                _ => None,
            })
            .collect();
        let mut checked = HashMap::new();
        for item in &module.items {
            let Item::Type(proto) = item else { continue };
            let TypeDeclKind::Protocol { methods, .. } = &proto.kind else {
                continue;
            };
            for m in methods {
                let Some(attr) = &m.items_builder else {
                    continue;
                };
                match Rule::check(info, &types, proto, m, attr) {
                    Err(e) => errors.push(e),
                    Ok(rule) => {
                        bindings.contract_types.insert(rule.builder.clone());
                        bindings.contract_types.insert(rule.result.clone());
                        checked.insert(m.span, rule);
                    }
                }
            }
        }
        let mut by_protocol = HashMap::new();
        for proto in types.values() {
            if !matches!(proto.kind, TypeDeclKind::Protocol { .. }) {
                continue;
            }
            let mut list = Vec::new();
            requirements(&types, proto, &mut HashSet::new(), &mut list);
            for (_, m) in &list {
                if let Some(rule) = checked.get(&m.span) {
                    bindings.rules.insert(
                        (proto.name.clone(), m.name.clone(), m.params.len()),
                        rule.clone(),
                    );
                }
            }
            if !list.is_empty() {
                by_protocol.insert(proto.name.as_str(), list);
            }
        }
        for item in &module.items {
            let Item::Fn(f) = item else { continue };
            let Some(recv) = &f.receiver else { continue };
            let on_type = types
                .get(recv.type_name.as_str())
                .into_iter()
                .flat_map(|t| &t.impl_protocols);
            for spec in f.impl_protocols.iter().chain(on_type) {
                let Some(list) = by_protocol.get(impl_spec_base_name(spec)) else {
                    continue;
                };
                for &(owner, method) in list {
                    let Some(rule) = checked.get(&method.span) else {
                        continue;
                    };
                    if method.name != f.name.trim_start_matches('@')
                        || method.is_static != (recv.kind == ReceiverKind::Static)
                        || method.receiver_mut != recv.mutable
                        || method.receiver_consume != recv.consume
                        || check_signature_match_with_subst(
                            f,
                            method,
                            &impl_substitution(spec, owner),
                        )
                        .is_some()
                    {
                        continue;
                    }
                    let extra = crate::types::effect_row_missing(&f.effects, &method.effects);
                    if !extra.is_empty() {
                        errors.push(
                            Diagnostic::new(
                                format!(
                            "[E_IMPL_SIGNATURE_MISMATCH] `{}.{}` requires effects outside `{}`: {}",
                            recv.type_name, f.name, rule.origin, extra.join(", ")),
                                f.span,
                            )
                            .with_note_at(&rule.origin, rule.span),
                        );
                        continue;
                    }
                    if let Some(ret) = &f.return_type {
                        let expected = result_name(ret, &recv.type_name);
                        if ret.gen_result_bound().is_none() && expected != rule.result {
                            errors.push(Diagnostic::new(format!(
                                "[E_FROM_ITEMS_NO_FINISH] `{}.finish()` returns `{}`, expected `{expected}`",
                                rule.builder, rule.result), f.span).with_note_at(&rule.origin, rule.span));
                            continue;
                        }
                    }
                    if let Some(prev) = bindings.methods.get(&f.span) {
                        if prev.builder != rule.builder {
                            errors.push(Diagnostic::new(format!(
                                "[E_FROM_ITEMS_DUP] conflicting builders for `{}.{}`: `{}` and `{}`",
                                recv.type_name, f.name, prev.builder, rule.builder), f.span)
                                .with_note_at(&prev.origin, prev.span).with_note_at(&rule.origin, rule.span));
                        }
                    } else {
                        bindings.methods.insert(f.span, rule.clone());
                    }
                }
            }
        }
        bindings
    }
}

/// The protocol registry also reads the pre-merge copy held by each peer.
/// Copy the lowered body before numbering so each view gets distinct ids.
pub(super) fn sync_defaults(module: &mut Module) {
    let mut defaults = HashMap::new();
    for item in &module.items {
        let Item::Type(t) = item else { continue };
        if let TypeDeclKind::Protocol { methods, .. } = &t.kind {
            for m in methods {
                if let (Some(attr), Some(body)) = (&m.items_builder, &m.default_body) {
                    if !attr.expression_default {
                        defaults.insert(m.span, body);
                    }
                }
            }
        }
    }
    if defaults.is_empty() {
        return;
    }
    for peer in &mut module.peer_files {
        for item in &mut peer.items_here {
            let Item::Type(t) = item else { continue };
            if let TypeDeclKind::Protocol { methods, .. } = &mut t.kind {
                for m in methods {
                    if let Some(body) = defaults.get(&m.span) {
                        m.default_body = Some((*body).clone());
                    }
                }
            }
        }
    }
}
