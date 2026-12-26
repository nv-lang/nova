//! D446 lock identity and protected-state declarations.

pub(super) mod contracts;

use std::collections::{HashMap, HashSet};

use crate::ast::{Item, Module, RecordField, TypeAttr, TypeDecl, TypeDeclKind, TypeRef};
use crate::diag::{Diagnostic, FileId, Span};
use crate::protocols::share_check::{self, ShareQuery};

use super::TypeCheckCtx;

struct LockTypes<'a, 'm> {
    types: &'a TypeCheckCtx<'m>,
    sync_file: Option<FileId>,
    stdlib_files: &'a HashMap<FileId, std::path::PathBuf>,
    builtin_mutex: Option<&'static TypeDecl>,
}

impl LockTypes<'_, '_> {
    fn is_mutex<'a>(&'a self, mut ty: &'a TypeRef) -> bool {
        let mut visited = HashSet::new();
        loop {
            let TypeRef::Named { path, generics, span } = ty.strip_readonly() else {
                return false;
            };
            let Some(name) = path.last().filter(|_| generics.is_empty()) else {
                return false;
            };
            let Some(decl) = self.types.types_get_for_file(name, span.file_id) else {
                return false;
            };
            if self.builtin_mutex.is_some_and(|builtin| std::ptr::eq(builtin, decl))
                || (decl.name == "Mutex" && self.sync_file == Some(decl.span.file_id))
            {
                return true;
            }
            if !visited.insert(decl.span) {
                return false;
            }
            match &decl.kind {
                TypeDeclKind::Alias(target) if decl.generics.is_empty() => ty = target,
                _ => return false,
            }
        }
    }
}

struct FieldTypes<'a, 'm> {
    types: &'a TypeCheckCtx<'m>,
    file: FileId,
}

impl ShareQuery for FieldTypes<'_, '_> {
    fn lookup_type(&self, name: &str) -> Option<&TypeDecl> {
        self.types.types_get_for_file(name, self.file)
    }
}

fn protected_fields<'a>(
    owner: &TypeDecl,
    fields: &'a [RecordField],
    query: &LockTypes<'_, '_>,
    errors: &mut Vec<Diagnostic>,
) -> Vec<(&'a RecordField, &'a RecordField)> {
    let locks: Vec<&RecordField> = fields.iter().filter(|f| query.is_mutex(&f.ty)).collect();
    let audited_channel = owner.name == "Chan"
        && query.stdlib_files.get(&owner.span.file_id)
            .is_some_and(|path| path.as_path() == std::path::Path::new("concurrency/nvchan.nv"));
    let stable_lock = locks.iter().any(|lock| lock.readonly && !lock.mutable && !lock.consume);
    let infer = !audited_channel && (stable_lock || owner.attrs.contains(&TypeAttr::Share));
    let field_types = FieldTypes { types: query.types, file: owner.span.file_id };
    let mut pairs = Vec::new();

    for field in fields {
        let lock = if let Some(name) = &field.guarded_by {
            let mut matching = locks.iter().copied().filter(|f| f.name == *name);
            match (matching.next(), matching.next()) {
                (Some(lock), None) if lock.readonly && !lock.mutable && !lock.consume => lock,
                _ => {
                    errors.push(Diagnostic::new(
                        format!(
                            "[E_LOCK_FIELD_ASSOCIATION] `{}.{name}` must be a read-only Mutex field of the same record",
                            owner.name,
                        ),
                        field.span,
                    ));
                    continue;
                }
            }
        } else {
            if !infer || locks.is_empty() || locks.iter().any(|lock| lock.span == field.span) {
                continue;
            }

            // A replaceable field needs protection even when the value it
            // holds is itself safe to share. A read-only field still needs
            // protection if it exposes a graph that may be aliased mutably.
            if field.readonly
                && share_check::is_alias_read_safe(&field_types, &field.ty)
            {
                continue;
            }
            let mut candidates = locks.iter().copied().filter(|f| f.readonly && !f.mutable && !f.consume);
            match (candidates.next(), candidates.next()) {
                (Some(lock), None) => lock,
                _ => {
                    errors.push(Diagnostic::new(
                        format!(
                            "[E_LOCK_FIELD_ASSOCIATION] cannot infer a unique read-only Mutex field for `{}.{field}`",
                            owner.name, field = field.name,
                        ),
                        field.span,
                    ));
                    continue;
                }
            }
        };
        if field.span == lock.span {
            errors.push(Diagnostic::new(
                "[E_LOCK_FIELD_ASSOCIATION] a lock field cannot protect its own access",
                field.span,
            ));
            continue;
        }
        pairs.push((field, lock));
    }
    pairs
}

#[derive(Clone, Copy)]
pub(super) enum FieldRole {
    Lock,
    State { lock: Span, single_slot: bool },
}

#[derive(Clone, Copy)]
pub(super) struct Projection {
    pub field: Span,
    pub access: Span,
    pub readonly: bool,
    pub builtin_vec: bool,
    pub role: Option<FieldRole>,
}

#[derive(Clone)]
pub(super) struct SlotContract {
    pub method: Option<Span>,
    pub params: Vec<crate::ast::ParamIsolation>,
    pub named_params: Option<Vec<crate::ast::Param>>,
    pub arity: usize,
    pub result_isolated: bool,
}

impl SlotContract {
    pub(super) fn from_method(method: &crate::ast::EffectMethod) -> Self {
        Self {
            method: method.default_body.is_none().then_some(method.span),
            params: crate::ast::ParamIsolation::for_signature(&method.params),
            named_params: Some(method.params.clone()),
            arity: method.params.len(),
            result_isolated: method.return_isolated,
        }
    }

    pub(super) fn has_isolation(&self) -> bool {
        self.result_isolated || crate::ast::ParamIsolation::has_declared_contract(&self.params)
    }

    pub(super) fn consumes_argument(&self) -> bool {
        self.params.iter().any(|mode| matches!(mode,
            crate::ast::ParamIsolation::Consume | crate::ast::ParamIsolation::Transfer))
    }

    pub(super) fn transfer_argument_indices(&self, args: &[crate::ast::CallArg]) -> Option<Vec<usize>> {
        use crate::argbind::ArgBinding;
        use crate::ast::{CallArg, ParamIsolation};
        let bindings = if let Some(params) = &self.named_params {
            crate::argbind::bind_call_args(params, args).ok()?
        } else {
            if args.len() != self.arity || args.iter().any(|arg| !matches!(arg, CallArg::Item(_))) {
                return None;
            }
            (0..args.len()).map(ArgBinding::Positional).collect()
        };
        let mut positions = Vec::new();
        for (index, binding) in bindings.into_iter().enumerate() {
            let mode = ParamIsolation::at(&self.params, index);
            if matches!(mode, ParamIsolation::Transfer | ParamIsolation::Consume) {
                match binding {
                    ArgBinding::Positional(i) | ArgBinding::Named(i) => positions.push(i),
                    ArgBinding::Default | ArgBinding::Variadic(_) | ArgBinding::StaticPack(_) => return None,
                }
            }
        }
        Some(positions)
    }
}

pub(super) type Associations = HashMap<Span, FieldRole>;

pub(super) fn check_associations(
    module: &Module,
    types: &TypeCheckCtx<'_>,
    errors: &mut Vec<Diagnostic>,
) -> Associations {
    let builtin_mutex = crate::codegen::external_registry::builtin_sig_modules().iter()
        .filter(|m| m.name == ["runtime", "sync"])
        .flat_map(|m| m.items.iter())
        .find_map(|item| match item {
            Item::Type(td) if td.name == "Mutex" => Some(td),
            _ => None,
        });
    let query = LockTypes {
        types,
        sync_file: module.runtime_sync_file,
        stdlib_files: &module.stdlib_files,
        builtin_mutex,
    };

    let mut associations = Associations::new();
    let mut insert = |owner: &TypeDecl, fields: &[RecordField]| {
        let fields = protected_fields(owner, fields, &query, errors);
        let mut protected_count = HashMap::<Span, usize>::new();
        for (_, lock) in &fields {
            *protected_count.entry(lock.span).or_default() += 1;
        }
        for (field, lock) in fields {
            associations.insert(lock.span, FieldRole::Lock);
            associations.insert(field.span, FieldRole::State {
                lock: lock.span,
                single_slot: owner.allocation == crate::ast::AllocKind::Heap
                    && protected_count[&lock.span] == 1,
            });
        }
    };
    for item in &module.items {
        let Item::Type(owner) = item else { continue };
        match &owner.kind {
            TypeDeclKind::Record(fields) => insert(owner, fields),
            TypeDeclKind::Sum(variants) => {
                for variant in variants {
                    if let crate::ast::SumVariantKind::Record(fields) = &variant.kind {
                        insert(owner, fields);
                    }
                }
            }
            _ => {}
        }
    }
    associations
}
