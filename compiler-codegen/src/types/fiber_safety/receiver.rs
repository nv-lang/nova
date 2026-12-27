// SPDX-License-Identifier: MIT OR Apache-2.0
//! D446 evidence for the storage used by a resolved receiver call.
//! A callee retains its global tag. A proof applies to a single resolved use,
//! including when the same caller invokes it again on other storage.

use super::{
    field_type_of, is_primitive_name, typeref_named_base, Collector, FnFacts, FnSafety, PassBCtx, Role, SeedCall, Site, Tag,
};
use crate::ast::{
    ArrayElem, AssignOp, CallArg, Expr, ExprId, ExprKind, FnBody, FnDecl, Item, Module, Pattern, ReceiverKind, Stmt, TypeRef,
};
use crate::diag::Span;
use crate::types::lock_isolation::contracts::{std_allocation, std_copy};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub(super) struct Binding<'a> {
    pub(super) name: String,
    pub(super) scope: Span,
    pub(super) init: Option<&'a Expr>,
    pub(super) depth: usize,
}

impl Binding<'_> {
    pub(super) fn shadow(name: &str, scope: Span) -> Self {
        Self { name: name.to_owned(), scope, init: None, depth: 0 }
    }
}

pub(super) const VIEW_READ: &str = "unguarded_view_read";
pub(super) const COPY_VIEW_READ: &str = "copy_view_read";

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum Storage {
    StringBytes,
    FreshRecord(Option<Span>),
    FreshBuffer,
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(super) struct Edge {
    pub(super) target: Span,
    discharged_reason: Option<&'static str>,
    independent_byte_copy: bool,
}

impl Edge {
    pub(super) fn proves_use(self, tag: &FnSafety) -> bool {
        tag.tag == Tag::Unsafe
            && (self.discharged_reason == Some(tag.reason)
                || (self.independent_byte_copy && tag.reason == COPY_VIEW_READ))
    }
}

// One pass, children before parents. A local use gets independent evidence
// from the binding analysis, since seed calls may be visited in reverse order.
#[derive(Default)]
pub(super) struct Results(HashMap<ExprId, Storage>);

impl Results {
    pub(super) fn record(
        &mut self,
        id: ExprId,
        producer: Option<Producer>,
        method: &FnDecl,
        library: &Library,
    ) -> Edge {
        let module = library.module;
        let proof = producer
            .and_then(|source| {
                library.local_storage.get(&source.id).copied()
                    .or_else(|| library.allocated(source).then_some(Storage::FreshBuffer))
                    .or_else(|| self.0.get(&source.id).copied())
            })
            .filter(|kind| match kind {
                Storage::FreshRecord(origin) => slot_setter(method) || origin.is_some_and(|source| {
                    library.push_fields.get(&method.span).is_some_and(|field| {
                        library.fresh_buffers.get(&source).is_some_and(|fields| fields.contains(field))
                    })
                }),
                Storage::FreshBuffer => buffer_update(method, module) || vector_reader(method, module),
                Storage::StringBytes => true,
            });
        let independent_byte_copy = proof == Some(Storage::StringBytes) && std_copy(module, method).is_some();
        if id.is_set() {
            if independent_byte_copy {
                self.0.insert(id, Storage::FreshBuffer);
            } else if library.records.contains(&method.span) {
                self.0.insert(id, Storage::FreshRecord(Some(method.span)));
            } else if string_view(method, module) {
                self.0.insert(id, Storage::StringBytes);
            } else if method.returns_receiver {
                if let Some(kind @ (Storage::FreshRecord(_) | Storage::FreshBuffer)) = proof {
                    // A setter can replace a fresh buffer with an alias.
                    let next = if matches!(kind, Storage::FreshRecord(_)) && slot_setter(method) {
                        Storage::FreshRecord(None)
                    } else {
                        kind
                    };
                    self.0.insert(id, next);
                }
            }
        }
        let discharged_reason = proof.map(|storage| match storage {
            Storage::StringBytes => VIEW_READ,
            Storage::FreshBuffer if !buffer_update(method, module) => VIEW_READ,
            _ => "unguarded_mutation",
        });
        let local_dispatch = producer.filter(|source| source.temporary)
            .and_then(|source| library.resolved.get(&source.id))
            .is_some_and(|factory| library.local_dispatch.contains(&(*factory, method.span)));
        Edge {
            target: method.span,
            independent_byte_copy,
            discharged_reason: if local_dispatch { Some("unguarded_mutation") } else { discharged_reason },
        }
    }
}

// Generic static calls may not have a chosen declaration when the name
// has several overloads. For D216 require a unique match by call arity,
// including defaults, and the same std declaration used by lock isolation.
// Never infer ownership from a pointer-taking overload or a spelling alone.
pub(super) struct Library<'a> {
    module: &'a Module,
    resolved: &'a HashMap<ExprId, Span>,
    allocators: [Option<Span>; 2],
    records: HashSet<Span>,
    fresh_buffers: HashMap<Span, HashSet<String>>,
    push_fields: HashMap<Span, String>,
    local_storage: HashMap<ExprId, Storage>,
    local_dispatch: HashSet<(Span, Span)>,
}

impl<'a> Library<'a> {
    pub(super) fn new(
        module: &'a Module,
        functions: &HashMap<Span, &FnDecl>,
        resolved: &'a HashMap<ExprId, Span>,
    ) -> Self {
        let mut allocators = [None; 2];
        let mut seen = [false; 2];
        for fd in functions.values() {
            if fd.name != "new"
                || !fd.receiver.as_ref().is_some_and(|r| r.kind == ReceiverKind::Static && r.type_name == "Vec")
            {
                continue;
            }
            let (min, max) = crate::types::static_overload_arity_range(fd);
            for count in 0..=1 {
                if count < min || max.is_some_and(|n| n < count) {
                    continue;
                }
                allocators[count] = if seen[count] { None } else { std_allocation(module, fd) };
                seen[count] = true;
            }
        }
        let records = record_factories(functions, resolved);
        let mut fresh_buffers = HashMap::new();
        let mut push_fields = HashMap::new();
        for fd in functions.values() {
            if records.contains(&fd.span) {
                if let FnBody::Expr(Expr { kind: ExprKind::RecordLit { fields, .. }, .. }) = &fd.body {
                    for field in fields {
                        if matches!(field.value.as_ref().map(|v| &v.kind), Some(ExprKind::ArrayLit(v)) if v.is_empty()) {
                            fresh_buffers.entry(fd.span).or_insert_with(HashSet::new).insert(field.name.clone());
                        }
                    }
                }
            }
            if let Some((site, field)) = direct_push(fd) {
                let target = resolved.get(&site).and_then(|span| functions.get(span));
                if target.is_some_and(|push| buffer_update(push, module)) {
                    push_fields.insert(fd.span, field.to_owned());
                }
            }
        }
        let mut library = Self {
            module, resolved, allocators, records, fresh_buffers, push_fields,
            local_storage: HashMap::new(), local_dispatch: HashSet::new(),
        };
        if functions.values().any(|fd| vector_reader(fd, module)) {
            library.collect_local_storage(functions);
        }
        library
    }

    pub(super) fn prepare_dispatch(
        &mut self,
        checker: &super::super::TypeCheckCtx,
        functions: &HashMap<Span, &FnDecl>,
    ) {
        self.local_dispatch = super::local_dispatch::prove(
            checker, functions, &self.records, self.resolved, self.allocators,
            |fd| buffer_update(fd, self.module),
        );
    }

    pub(super) fn into_dispatch(self) -> HashSet<(Span, Span)> {
        self.local_dispatch
    }

    pub(super) fn use_dispatch(&mut self, dispatch: &HashSet<(Span, Span)>) {
        self.local_dispatch.clone_from(dispatch);
    }

    fn collect_local_storage(&mut self, functions: &HashMap<Span, &FnDecl>) {
        for item in &self.module.items {
            let collector = match item {
                Item::Fn(fd) => {
                    let mut collector = Collector::new(Some(fd));
                    collector.storage_bindings = Some(Vec::new());
                    match &fd.body {
                        FnBody::Block(b) => collector.block(b, 0),
                        FnBody::Expr(e) => collector.expr(e, Role::Return, 0),
                        FnBody::External => continue,
                    }
                    collector
                }
                Item::Test(td) => {
                    let mut collector = Collector::new(None);
                    collector.storage_bindings = Some(Vec::new());
                    collector.block(&td.body, 0);
                    collector
                }
                _ => continue,
            };
            let bindings = collector.storage_bindings.as_deref().unwrap_or_default();
            // Pattern and select bindings without a recorded lexical extent
            // keep their spelling conservative until they have an extent.
            let unscoped: HashSet<_> = collector.frame.decls.iter()
                .filter(|decl| !decl.is_param && decl.init.is_none())
                .map(|decl| decl.name.as_str())
                .collect();
            let mut names = HashMap::<&str, Vec<usize>>::new();
            for (id, binding) in bindings.iter().enumerate() {
                if !unscoped.contains(binding.name.as_str()) {
                    names.entry(&binding.name).or_default().push(id);
                }
            }
            let mut by_use = HashMap::new();
            let mut uses = vec![Vec::new(); bindings.len()];
            for usage in &collector.frame.uses {
                let Some(ids) = names.get(usage.name.as_str()) else { continue };
                let Some(id) = ids.iter().copied()
                    .filter(|id| encloses(bindings[*id].scope, usage.span))
                    .max_by_key(|id| bindings[*id].scope.start)
                else { continue };
                if usage.id.is_set() {
                    by_use.insert(usage.id, id);
                }
                uses[id].push(usage);
            }
            for site in &collector.sites {
                let Site::Call { func, .. } = site else { continue };
                let ExprKind::Member { obj, .. } = &func.unwrap_turbofish().kind else { continue };
                if !obj.id.is_set() || !matches!(obj.kind, ExprKind::Ident(_)) { continue; }
                let Some(&id) = by_use.get(&obj.id) else { continue };
                let binding = &bindings[id];
                let Some(source) = binding.init.and_then(call_producer) else { continue };
                if !uses[id].iter().all(|u| u.role == Role::Receiver && u.depth == binding.depth) {
                    continue;
                }
                if self.allocated(source) {
                    // A second use can expose a writable buffer.
                    if uses[id].len() == 1 {
                        self.local_storage.insert(obj.id, Storage::FreshBuffer);
                    }
                } else if self.resolved.get(&source.id).and_then(|span| functions.get(span))
                    .is_some_and(|fd| string_view(fd, self.module))
                {
                    self.local_storage.insert(obj.id, Storage::StringBytes);
                }
            }
        }
    }

    fn allocated(&self, source: Producer) -> bool {
        let Some(count) = source.allocation_arity else { return false };
        self.allocators[count].is_some_and(|span| self.resolved.get(&source.id).is_none_or(|target| *target == span))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Producer {
    id: ExprId,
    allocation_arity: Option<usize>,
    temporary: bool,
}

impl Producer {
    pub(super) fn is_temporary(self) -> bool {
        self.temporary
    }
}

pub(super) fn producer(func: &Expr) -> Option<Producer> {
    let ExprKind::Member { obj, .. } = &func.unwrap_turbofish().kind else { return None };
    match &obj.kind {
        ExprKind::Ident(_) if obj.id.is_set() => Some(Producer { id: obj.id, allocation_arity: None, temporary: false }),
        _ => call_producer(obj),
    }
}

fn encloses(outer: Span, inner: Span) -> bool {
    outer.file_id == inner.file_id && outer.start <= inner.start && inner.end <= outer.end
}

fn call_producer(expr: &Expr) -> Option<Producer> {
    let ExprKind::Call { func, args, trailing } = &expr.kind else { return None };
    if !expr.id.is_set() {
        return None;
    }
    let capacity_call = trailing.is_none()
        && args.len() <= 1
        && !matches!(args.first(), Some(CallArg::Spread(_)))
        && matches!(&func.kind, ExprKind::Member { name, .. } if name == "new")
        && super::static_receiver_type_method(func).is_some_and(|(owner, _)| owner == "Vec");
    Some(Producer { id: expr.id, allocation_arity: capacity_call.then_some(args.len()), temporary: true })
}

// These operations only write slots of the vector's own buffer. A copy
// of string bytes is independent because its element type is primitive.
// Do not carry this proof through callbacks or writes through elements.
fn buffer_update(fd: &FnDecl, module: &Module) -> bool {
    fd.receiver.as_ref().is_some_and(|r| r.kind == ReceiverKind::Instance && r.mutable && r.type_name == "Vec")
        && matches!(fd.name.as_str(), "resize" | "push" | "insert" | "clear")
        && module.stdlib_files.get(&fd.span.file_id).is_some_and(|p| p == Path::new("collections/vec/mutate.nv"))
}

// The seed visitor collects a call before its receiver. Prove the uses
// backwards but leave diagnostic order and fallback resolution unchanged.
pub(super) fn proven_uses(
    calls: &[SeedCall],
    resolved: &HashMap<ExprId, Span>,
    tags: &HashMap<Span, FnSafety>,
    functions: &HashMap<Span, &FnDecl>,
    library: &Library,
) -> HashSet<ExprId> {
    let mut results = Results::default();
    let mut proven = HashSet::new();
    for call in calls.iter().rev() {
        let Some(method) = resolved.get(&call.id).and_then(|s| functions.get(s)) else {
            continue;
        };
        let edge = results.record(call.id, call.receiver_call, method, library);
        if tags.get(&edge.target).is_some_and(|tag| edge.proves_use(tag)) {
            proven.insert(call.id);
        }
    }
    proven
}

// A consume method can read its own slots even through mutable accessor
// signatures. Require that every projected value flows only into assembly
// of the result. A pointer read from an owned slot may point to shared data.
pub(super) fn forwards_owned_slots(
    fd: &FnDecl,
    resolved: &HashMap<ExprId, Span>,
    functions: &HashMap<Span, &FnDecl>,
) -> bool {
    if !fd.receiver.as_ref().is_some_and(|r| r.consume) {
        return false;
    }
    let FnBody::Block(body) = &fd.body else { return false };
    let mut slots = HashSet::new();
    for stmt in &body.stmts {
        let Stmt::Let(d) = stmt else { return false };
        let Pattern::Ident { name, .. } = &d.pattern else { return false };
        let ExprKind::Call { func, args, trailing: None } = &d.value.kind else { return false };
        if d.mutable || d.ty.is_some() || !args.is_empty()
            || !matches!(&func.kind, ExprKind::Member { obj, .. } if matches!(obj.kind, ExprKind::SelfAccess))
            || !resolved.get(&d.value.id).and_then(|span| functions.get(span)).is_some_and(|fd| slot_projection(fd))
            || !slots.insert(name.as_str())
        {
            return false;
        }
    }

    let Some(result) = &body.trailing else { return false };
    let ExprKind::Call { args, trailing: None, .. } = &result.kind else { return false };
    let Some(pack) = resolved.get(&result.id).and_then(|span| functions.get(span)) else { return false };
    if pack.receiver.as_ref().is_some_and(|r| r.kind != ReceiverKind::Static)
        || args.len() != pack.params.len()
        || !pack.params.iter().all(|p| readonly_projection_input(&p.ty))
        || !args.iter().all(|arg| !arg.is_spread()
            && matches!(&arg.expr().kind, ExprKind::Ident(name) if slots.contains(name.as_str())))
    {
        return false;
    }

    let assembled = match &pack.body {
        FnBody::Expr(expr) => expr,
        FnBody::Block(block) if block.stmts.is_empty() => {
            let Some(expr) = &block.trailing else { return false };
            expr
        }
        _ => return false,
    };
    let ExprKind::RecordLit { fields, .. } = &assembled.kind else { return false };
    fields.iter().all(|field| {
        let source = match &field.value {
            None => field.name.as_str(),
            Some(Expr { kind: ExprKind::Ident(name), .. }) => name.as_str(),
            _ => return false,
        };
        !field.is_spread && pack.params.iter().any(|p| p.name == source)
    })
}

// A record with a writable pointer can export the very access the
// projection proof is meant to confine. Only forward scalar data and
// read-only pointers to primitive elements through this proof.
fn readonly_projection_input(ty: &TypeRef) -> bool {
    let element = match ty {
        TypeRef::Pointer(inner, _) => inner.as_ref(),
        other => other,
    };
    matches!(element, TypeRef::Named { path, generics, .. }
        if path.len() == 1 && generics.is_empty() && is_primitive_name(&path[0]))
}

// A direct projection only accesses a receiver slot, even if the
// signature takes a mutable receiver and the result is a raw pointer.
pub(super) fn slot_projection(fd: &FnDecl) -> bool {
    fd.params.is_empty()
        && matches!(&fd.body, FnBody::Expr(Expr { kind: ExprKind::Member { obj, .. }, .. })
            if matches!(obj.kind, ExprKind::SelfAccess))
}

fn own_member(expr: &Expr, field: &str) -> bool {
    matches!(&expr.kind, ExprKind::Member { obj, name }
        if name == field && matches!(obj.kind, ExprKind::SelfAccess))
}

// D429: require the actual standard conversion and its projection of
// the immutable string's own storage. A readonly result or a conversion
// attribute alone does not establish that the storage has no writer.
fn string_view(fd: &FnDecl, module: &Module) -> bool {
    if !fd.coerce_attr
        || !fd.params.is_empty()
        || !fd
            .receiver
            .as_ref()
            .is_some_and(|r| r.kind == ReceiverKind::Instance && !r.mutable && !r.consume && r.type_name == "str")
        || !module.stdlib_files.get(&fd.span.file_id).is_some_and(|p| p.parent() == Some(Path::new("runtime/string")))
    {
        return false;
    }
    let Some(TypeRef::Readonly(out, _)) = &fd.return_type else { return false };
    if out.slice_inner().and_then(typeref_named_base) != Some("u8") {
        return false;
    }
    let FnBody::Expr(expr) = &fd.body else { return false };
    let ExprKind::Block(block) = &expr.kind else { return false };
    let Some(ExprKind::Call { func, args, trailing: None }) = block.trailing.as_ref().map(|t| &t.kind) else {
        return false;
    };
    let ExprKind::Member { obj, name } = &func.kind else { return false };
    let [CallArg::Item(ptr), CallArg::Item(len)] = args.as_slice() else { return false };
    block.is_unsafe
        && block.stmts.is_empty()
        && name == "new"
        && matches!(&obj.kind, ExprKind::Path(path) if path.as_slice() == ["__array", "u8"])
        && own_member(ptr, "ptr")
        && matches!(&len.kind, ExprKind::Call { func, args, trailing: None }
            if args.is_empty() && own_member(func, "byte_len"))
}

// The loader only records files under the resolved standard library root.
// A user type called Vec or an extension outside its module is not evidence.
pub(super) fn vector_reader(fd: &FnDecl, module: &Module) -> bool {
    fd.receiver
        .as_ref()
        .is_some_and(|r| r.kind == ReceiverKind::Instance && !r.mutable && !r.consume && r.type_name == "Vec")
        && module.stdlib_files.get(&fd.span.file_id).is_some_and(|p| p.parent() == Some(Path::new("collections/vec")))
}

// D216: a direct load from the vector's own typed pointer. The caller
// already checked that this operation is not a declared method.
pub(super) fn view_load(obj: &Expr, name: &str, ctx: &PassBCtx) -> bool {
    if !ctx.vector_reader || !matches!(name, "read" | "read_at") {
        return false;
    }
    let ExprKind::Member { obj: base, name: field } = &obj.kind else { return false };
    let Some(owner) = ctx.type_decls.get("Vec") else { return false };
    matches!(base.kind, ExprKind::SelfAccess)
        && ctx
            .library
            .module
            .stdlib_files
            .get(&owner.span.file_id)
            .is_some_and(|p| p.parent() == Some(Path::new("collections/vec")))
        && field_type_of(owner, field).is_some_and(|ty| matches!(ty.strip_modifiers(), TypeRef::Pointer(..)))
}

pub(super) fn unguarded_reason(facts: &FnFacts) -> &'static str {
    if !facts.cross_module_callee
        && !facts.field_call_unresolved
        && facts.local_callees.is_empty()
        && facts.touches.iter().all(|t| t.view_load)
    {
        VIEW_READ
    } else {
        "unguarded_mutation"
    }
}

pub(super) fn copy_reads_only(fd: &FnDecl, facts: &FnFacts, module: &Module) -> bool {
    !facts.cross_module_callee
        && !facts.field_call_unresolved
        && !facts.touches.is_empty()
        && facts.touches.iter().all(|touch| touch.view_load)
        && std_copy(module, fd).is_some()
}

// Prove the operations in addition to the receiver loads. Candidate callees
// have no local violation, but all their dependencies must also be checked.
// The copy itself still has its original unsafe tag during this walk.
pub(super) fn copy_dependencies_safe(
    copy: Span,
    graph: &HashMap<Span, HashSet<Edge>>,
    candidates: &HashMap<Span, &'static str>,
    fixed: &HashMap<Span, FnSafety>,
) -> bool {
    let mut pending = vec![copy];
    let mut checked = HashSet::new();
    while let Some(caller) = pending.pop() {
        if !checked.insert(caller) {
            continue;
        }
        let Some(edges) = graph.get(&caller) else { return false; };
        for edge in edges {
            if let Some(tag) = fixed.get(&edge.target) {
                if tag.tag != Tag::Safe && !edge.proves_use(tag) {
                    return false;
                }
            } else if candidates.contains_key(&edge.target) {
                pending.push(edge.target);
            } else {
                return false;
            }
        }
    }
    true
}

// A return hidden inside a field initializer or an argument can bypass
// the apparent result of an expression body. Only follow straight-line
// construction. Side effects of the calls are judged by the usual edges.
fn straight_line(e: &Expr) -> bool {
    use ExprKind::*;
    match &e.kind {
        Ident(_) | Path(_) | SelfAccess | IntLit(_) | FloatLit(_) | StrLit(_) | HexBlobLit(_) | BoolLit(_)
        | UnitLit | CharLit(_) | NullPtrLit => true,
        Member { obj, .. } | TurboFish { base: obj, .. } | Unary { operand: obj, .. } | As(obj, _) => {
            straight_line(obj)
        }
        Binary { left, right, .. } => straight_line(left) && straight_line(right),
        RecordLit { fields, .. } => fields.iter().all(|f| !f.is_spread && f.value.as_ref().is_none_or(straight_line)),
        TupleLit(items) => items.iter().all(straight_line),
        ArrayLit(items) => items.iter().all(|v| matches!(v, ArrayElem::Item(item) if straight_line(item))),
        Call { func, args, trailing: None } => straight_line(func) && args.iter().all(|a| straight_line(a.expr())),
        _ => false,
    }
}

// A direct call forwarding another factory's entire result preserves its
// fresh outer record. Use only resolved free or static calls. Propagate
// backwards from literals so an unresolved target or cycle proves nothing.
fn record_factories(functions: &HashMap<Span, &FnDecl>, resolved: &HashMap<ExprId, Span>) -> HashSet<Span> {
    let mut users = HashMap::<Span, Vec<Span>>::new();
    let mut pending = Vec::new();
    for fd in functions.values() {
        let FnBody::Expr(e) = &fd.body else { continue };
        match &e.kind {
            ExprKind::RecordLit { .. } if straight_line(e) => pending.push(fd.span),
            ExprKind::Call { .. } if e.id.is_set() => {
                let Some(target) = resolved.get(&e.id).and_then(|id| functions.get(id)) else { continue };
                if target.receiver.as_ref().is_none_or(|r| r.kind == ReceiverKind::Static) && straight_line(e) {
                    users.entry(target.span).or_default().push(fd.span);
                }
            }
            _ => {}
        }
    }
    let mut records = HashSet::new();
    while let Some(span) = pending.pop() {
        if records.insert(span) {
            if let Some(callers) = users.remove(&span) {
                pending.extend(callers);
            }
        }
    }
    records
}

// A fresh record owns its top-level slots even when a field refers to
// existing state. Only replacing a slot with an argument is discharged.
// Calls, compound updates, reads and writes through a field still need
// the ordinary safety proof. The factory and arguments are judged separately.
fn slot_setter(method: &FnDecl) -> bool {
    let Some(recv) = &method.receiver else { return false };
    if !recv.mutable || recv.kind != ReceiverKind::Instance {
        return false;
    }
    let FnBody::Block(block) = &method.body else { return false };
    if block.trailing.is_some() || block.stmts.is_empty() {
        return false;
    }
    block.stmts.iter().all(|stmt| {
        let Stmt::Assign { target, op: AssignOp::Assign, value, .. } = stmt else { return false };
        matches!(&target.kind, ExprKind::Member { obj, .. } if matches!(obj.kind, ExprKind::SelfAccess))
            && matches!(&value.kind, ExprKind::Ident(n) if method.params.iter().any(|p| p.name == *n))
    })
}

// Only a single resolved vector operation on a direct field can inherit
// evidence for the fresh buffer. No user callbacks or nested projections.
fn direct_push(fd: &FnDecl) -> Option<(ExprId, &str)> {
    let recv = fd.receiver.as_ref()?;
    if !recv.mutable || recv.kind != ReceiverKind::Instance {
        return None;
    }
    let FnBody::Block(block) = &fd.body else { return None };
    let e = match (block.stmts.as_slice(), block.trailing.as_deref()) {
        ([Stmt::Expr(e)], None) | ([], Some(e)) => e,
        _ => return None,
    };
    let ExprKind::Call { func, args, trailing: None } = &e.kind else { return None };
    let ExprKind::Member { obj, name } = &func.kind else { return None };
    if name != "push" || args.len() != 1
        || !matches!(&args[0], CallArg::Item(v) if matches!(&v.kind, ExprKind::Ident(n) if fd.params.iter().any(|p| p.name == *n)))
    {
        return None;
    }
    let ExprKind::Member { obj: base, name: field } = &obj.kind else { return None };
    matches!(base.kind, ExprKind::SelfAccess).then_some((e.id, field))
}
