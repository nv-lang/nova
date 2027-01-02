//! Propagate the origin and retention of values through resolved calls.

use std::collections::{HashMap, HashSet};
use super::{FieldRole, Projection, SlotContract};
use crate::types::{consume_join2, VarState};

use crate::ast::{
    ArrayElem, BinOp, Block, CallArg, ClosureBody, ElseBranch, Expr, ExprId, ExprKind, FnBody,
    FnDecl, InterpStrPart, Item, MapElem, MatchArmBody, Module, ParamIsolation, Pattern,
    SelectOp, Stmt, Trailing,
};
use crate::diag::{Diagnostic, Span};
use crate::types::{ResolvedType, TypeCheckCtx};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Origin {
    ExpiredView,
    Receiver,
    Param(usize),
    Fresh(ExprId),
    View { epoch: ExprId, field: Span },
    RequiredView(ExprId),
    Unknown,
}

type Origins = HashSet<Origin>;
#[derive(Clone, PartialEq, Eq, Hash)]
struct Place {
    root: Origin,
    path: Vec<Span>,
}

impl Place {
    fn project(mut self, field: Span) -> Self {
        self.path.push(field);
        self
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Bindings {
    // Assignment to an in-out slot reaches the caller even when its value
    // has no aliases (e.g. int). Shadowing creates a new, local slot.
    input_slots: HashMap<String, usize>,
    values: HashMap<String, Origins>,
    places: HashMap<String, Place>,
    held: HashMap<Place, ExprId>,
    guards: HashMap<String, Place>,
    moves: HashMap<String, VarState>,
    guard_results: HashMap<ExprId, (Place, ExprId)>,
}

impl std::ops::Deref for Bindings {
    type Target = HashMap<String, Origins>;
    fn deref(&self) -> &Self::Target { &self.values }
}

impl std::ops::DerefMut for Bindings {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.values }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ProtectedPlace {
    lock: Place,
    field: Span,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Summary {
    // Inputs written through the body or a resolved callee. Unlike retention,
    // a write to an in-out scalar is visible even though reading it is a copy.
    written: Origins,
    retained: Origins,
    returned: Origins,
    opaque: bool,
    required_locks: HashSet<Place>,
    required_views: HashMap<ExprId, HashSet<ProtectedPlace>>,
    unknown_lock_requirement: bool,
    released_locks: HashSet<Place>,
    reacquired_locks: HashSet<Place>,
    unverified_guard_roots: HashSet<Place>,
    unverified_guard_scope: bool,
}

#[derive(Clone, Copy)]
enum ContainerAccess {
    View,
    HashIter,
    VecContains,
    Write,
    HashView,
    HashWrite,
}

struct Program<'a, 'm> {
    callees: &'a HashMap<ExprId, Span>,
    types: &'a HashMap<ExprId, ResolvedType>,
    declarations: HashMap<Span, &'a FnDecl>,
    with_lock: HashSet<Span>,
    acquire: HashSet<Span>,
    release: HashSet<Span>,
    unlock: HashSet<Span>,
    waits: HashMap<Span, bool>,
    atomic_operations: HashSet<Span>,
    projections: &'a HashMap<ExprId, Projection>,
    initializers: &'a HashMap<ExprId, Vec<bool>>,
    unit_variants: &'a HashSet<ExprId>,
    concrete_records: &'a HashMap<ExprId, Span>,
    iteration_elements: &'a HashMap<ExprId, ResolvedType>,
    slots: &'a HashMap<ExprId, SlotContract>,
    slot_implementations: &'a HashMap<Span, HashSet<Span>>,
    std_copies: HashSet<Span>,
    std_allocations: HashSet<Span>,
    std_container_access: HashMap<Span, ContainerAccess>,
    declarations_by_name: &'a TypeCheckCtx<'m>,
}

struct Body<'a, 'm, 'p> {
    program: &'p Program<'a, 'm>,
    summaries: &'p HashMap<Span, Summary>,
    inputs: Origins,
    writable_params: HashSet<String>,
    transferable_inputs: Origins,
    summary: Summary,
    allow_caller_lock: bool,
    transfer_errors: Vec<Span>,
    guard_errors: Vec<Span>,
    view_errors: Vec<Span>,
    store_errors: Vec<Span>,
    moved_errors: Vec<Span>,
    transfer_calls: HashMap<ExprId, HashSet<usize>>,
    synchronous_callbacks: HashMap<ExprId, Span>,
}

impl Body<'_, '_, '_> {
    fn write_place(&mut self, target: &Expr, locals: &Bindings) {
        use ExprKind::*;
        match &target.kind {
            Ident(name) => {
                if let Some(&index) = locals.input_slots.get(name) {
                    self.summary.written.insert(Origin::Param(index));
                }
            }
            SelfAccess => { self.summary.written.insert(Origin::Receiver); }
            Member { obj, .. } | Index { obj, .. } => self.write_through(obj, locals),
            RefArg(inner) => self.write_place(inner, locals),
            _ => {}
        }
    }

    fn write_through(&mut self, object: &Expr, locals: &Bindings) {
        match &object.kind {
            ExprKind::Ident(name) => {
                self.write_place(object, locals);
                if let Some(origins) = locals.get(name) {
                    self.summary.written.extend(origins.intersection(&self.inputs));
                }
            }
            _ => self.write_place(object, locals),
        }
    }

    fn bind(&self, pattern: &Pattern, value: &Origins, locals: &mut Bindings) {
        let mut names = HashSet::new();
        crate::free_idents::collect_pattern_bindings(pattern, &mut names);
        for name in names {
            locals.input_slots.remove(&name);
            locals.moves.insert(name.clone(), VarState::Live);
            locals.insert(name, value.clone());
        }
    }

    fn unknown(&mut self) -> Origins {
        self.summary.opaque = true;
        self.summary.retained.extend(&self.inputs);
        std::iter::once(Origin::Unknown).chain(self.inputs.iter().copied()).collect()
    }

    fn unverified_flow(&mut self, span: Span, locals: &Bindings) -> Origins {
        let has_protected_access = self.program.projections.values().any(|field| {
            matches!(field.role, Some(FieldRole::State { .. }))
                && field.access.file_id == span.file_id
                && field.access.start >= span.start
                && field.access.end <= span.end
        });
        if has_protected_access {
            self.summary.unknown_lock_requirement = true;
            self.guard_errors.push(span);
        }
        let mut origins = self.unknown();
        origins.extend(locals.values().flatten());
        self.store(origins.clone(), span);
        origins
    }

    fn block(&mut self, block: &Block, locals: &mut Bindings) -> Origins {
        self.block_result(block, locals, true)
    }

    fn block_result(&mut self, block: &Block, locals: &mut Bindings, result_used: bool) -> Origins {
        if block.is_unsafe {
            return self.unverified_flow(block.span, locals);
        }
        let mut inner = locals.clone();
        let initial_guards = inner.guards.clone();
        let mut shadowed = HashSet::new();
        let mut deferred = Vec::new();
        let mut reaches_tail = true;
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let(d) => {
                    let origins = self.expr(&d.value, &mut inner);
                    crate::free_idents::collect_pattern_bindings(&d.pattern, &mut shadowed);
                    self.bind(&d.pattern, &origins, &mut inner);
                    if let Pattern::Ident { name, .. } = &d.pattern {
                        // D32 copies the value wrapper. Its field slots have a new
                        // identity, while the copied payload keeps its origins.
                        let copy = self.copies_protected_record(&d.value);
                        let place = (if copy { None } else { self.place(&d.value, &inner) })
                            .or_else(|| if d.value.id.is_set() {
                                // The binding denotes a single evaluated value even
                                // when its source is a replaceable projection.
                                // This identity does not equate it with that source.
                                Some(Place { root: Origin::Fresh(d.value.id), path: Vec::new() })
                            } else {
                                None
                            });
                        inner.places.remove(name);
                        if let Some(place) = place {
                            inner.places.insert(name.clone(), place);
                        }
                        if d.consume {
                            if let Some((place, epoch)) = inner.guard_results.remove(&d.value.id) {
                                inner.held.insert(place.clone(), epoch);
                                inner.guards.insert(name.clone(), place);
                            } else if let Some(place) = self.acquired_place(&d.value, &inner) {
                                inner.held.insert(place.clone(), d.value.id);
                                inner.guards.insert(name.clone(), place);
                            } else if let ExprKind::Ident(source) = &d.value.kind {
                                if let Some(lock) = inner.guards.remove(source) {
                                    inner.guards.insert(name.clone(), lock);
                                }
                            }
                        }
                    }
                }
                Stmt::Expr(e) => { self.expr(e, &mut inner); }
                Stmt::Assign { target, op, value, .. } => {
                    self.write_place(target, &inner);
                    let origins = self.expr(value, &mut inner);
                    if let ExprKind::Ident(name) = &target.kind {
                        if *op == crate::ast::AssignOp::Assign {
                            inner.moves.insert(name.clone(), VarState::Live);
                        } else {
                            self.check_move(name, target.span, &inner);
                        }
                        inner.places.remove(name);
                        if self.writable_params.contains(name) {
                            self.summary.retained.extend(&origins);
                        }
                        if let Some(binding) = inner.get_mut(name) {
                            binding.extend(origins);
                            continue;
                        }
                    }
                    self.expr(target, &mut inner);
                    if let Some(Projection { field, role: Some(FieldRole::State { lock, single_slot }), .. }) =
                        self.program.projections.get(&target.id).copied()
                    {
                        let source = match &value.kind {
                            ExprKind::Ident(name) => Some(name.as_str()),
                            _ => None,
                        };
                        if self.install_state(&origins, source, value.span, &mut inner)
                            && single_slot && *op == crate::ast::AssignOp::Assign && target.id.is_set()
                        {
                            if let ExprKind::Member { obj, .. } = &target.kind {
                                if let Some(epoch) = self.place(obj, &inner)
                                    .and_then(|owner| inner.held.get(&owner.project(lock)).copied())
                                {
                                    let old = Origin::View { epoch, field };
                                    if !self.summary.retained.contains(&old) {
                                        for binding in inner.values_mut() {
                                            if binding.remove(&old) {
                                                binding.insert(Origin::Fresh(target.id));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        self.store(origins, value.span);
                    }
                }
                Stmt::Return { value: Some(e), .. } | Stmt::Break { value: Some(e), .. } => {
                    let origins = self.expr(e, &mut inner);
                    if Self::contains_local_view(&origins) {
                        self.view_errors.push(e.span);
                    }
                    self.summary.returned.extend(origins);
                    reaches_tail = false;
                    break;
                }
                Stmt::ConsumeReceiver(_) => {}
                Stmt::Return { value: None, .. } | Stmt::Break { .. } | Stmt::Continue(_) => {
                    reaches_tail = false;
                    break;
                }
                Stmt::Throw { value, .. } => {
                    let origins = self.expr(value, &mut inner);
                    self.store(origins, value.span);
                    reaches_tail = false;
                    break;
                }
                Stmt::Defer { body, .. } => deferred.push(body),
                Stmt::ConsumeScope { binding, init, body, result, .. } => {
                    let origins = self.expr(init, &mut inner);
                    let mut scope = inner.clone();
                    scope.values.insert(binding.clone(), origins);
                    let lock = self.acquired_place(init, &inner).or_else(|| {
                        let ExprKind::Ident(source) = &init.kind else { return None };
                        scope.guards.remove(source)
                    });
                    if let Some(lock) = &lock {
                        scope.held.entry(lock.clone()).or_insert(init.id);
                        scope.guards.insert(binding.clone(), lock.clone());
                    }
                    let value = self.block(body, &mut scope);
                    if let Some(lock) = &lock {
                        scope.held.remove(lock);
                    }
                    if let Some(tail) = &body.trailing {
                        self.check_view(&value, tail.span, &scope);
                    }
                    Self::merge(&mut inner, &scope);
                    if let Some(target) = result {
                        inner.values.insert(target.name.clone(), value);
                    }
                }
                Stmt::TupleAssign { lhs, rhs, .. } => {
                    let values: Vec<_> = rhs.iter().map(|value| self.expr(value, &mut inner)).collect();
                    for target in lhs { self.write_place(target, &inner); }
                    if values.len() == lhs.len() {
                        for (target, origins) in lhs.iter().zip(values) {
                            if let ExprKind::Ident(name) = &target.kind {
                                inner.places.remove(name);
                                if self.writable_params.contains(name) {
                                    self.store(origins.clone(), target.span);
                                }
                                if let Some(binding) = inner.get_mut(name) {
                                    binding.extend(origins);
                                    continue;
                                }
                            }
                            self.expr(target, &mut inner);
                            self.store(origins, target.span);
                        }
                    } else {
                        self.unverified_flow(block.span, &inner);
                    }
                }
                Stmt::Const(decl) => {
                    self.unverified_flow(decl.span, &inner);
                }
                Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => {
                    self.expr(expr, &mut inner);
                }
                Stmt::Apply { .. } | Stmt::Calc { .. } | Stmt::Reveal { .. } => {}
            }
        }
        let tail = block.trailing.as_ref().filter(|_| reaches_tail);
        let value = tail.map(|expr| self.expr(expr, &mut inner)).unwrap_or_default();
        for cleanup in deferred.into_iter().rev() {
            self.expr(cleanup, &mut inner);
        }
        for (name, value) in &mut locals.values {
            if !shadowed.contains(name) {
                if let Some(inferred) = inner.get(name) {
                    value.extend(inferred);
                }
            }
        }
        for (name, lock) in &inner.guards {
            if initial_guards.get(name) != Some(lock) {
                inner.held.remove(lock);
            }
        }
        locals.held.retain(|place, epoch| {
            if let Some(after) = inner.held.get(place) {
                *epoch = *after;
                true
            } else {
                false
            }
        });
        locals.guards.retain(|name, place| inner.guards.get(name) == Some(place));
        locals.places.retain(|name, place| inner.places.get(name) == Some(place));
        for (name, state) in &mut locals.moves {
            if !shadowed.contains(name) {
                if let Some(inner_state) = inner.moves.get(name) {
                    *state = inner_state.clone();
                }
            }
        }
        if result_used {
            if let Some(tail) = tail {
                self.check_view(&value, tail.span, locals);
            }
            value
        } else {
            Origins::new()
        }
    }

    fn copies_protected_record(&self, expr: &Expr) -> bool {
        let Some(ResolvedType::Named { name, .. }) = self.program.types.get(&expr.id) else {
            return false;
        };
        let Some(decl) = self.program.declarations_by_name.types_get_for_file(name, expr.span.file_id) else {
            return false;
        };
        if decl.allocation != crate::ast::AllocKind::Value {
            return false;
        }
        let crate::ast::TypeDeclKind::Record(fields) = &decl.kind else { return false };
        fields.iter().any(|field| {
            matches!(
                self.program.declarations_by_name.lock_associations.get(&field.span),
                Some(FieldRole::State { .. })
            )
        })
    }

    fn place(&self, expr: &Expr, locals: &Bindings) -> Option<Place> {
        match &expr.kind {
            ExprKind::Ident(name) => locals.places.get(name).cloned(),
            ExprKind::SelfAccess => Some(Place { root: Origin::Receiver, path: Vec::new() }),
            ExprKind::Member { obj, .. } => {
                let projection = self.program.projections.get(&expr.id)?;
                projection.readonly.then_some(())?;
                Some(self.place(obj, locals)?.project(projection.field))
            }
            _ => None,
        }
    }

    fn acquired_place(&self, expr: &Expr, locals: &Bindings) -> Option<Place> {
        let span = self.program.callees.get(&expr.id)?;
        if !self.program.acquire.contains(span) {
            return None;
        }
        let ExprKind::Call { func, .. } = &expr.kind else { return None };
        let ExprKind::Member { obj, .. } = &func.kind else { return None };
        self.place(obj, locals)
    }

    fn require_lock(&mut self, place: Option<Place>, site: Span, locals: &Bindings) -> Option<ExprId> {
        if let Some(place) = place {
            if let Some(epoch) = locals.held.get(&place) {
                return Some(*epoch);
            }
            if self.allow_caller_lock
                && !self.summary.released_locks.contains(&place)
                && matches!(place.root, Origin::Receiver | Origin::Param(_))
            {
                let mut fields = HashSet::new();
                if place.path.iter().all(|field| fields.insert(*field)) {
                    self.summary.required_locks.insert(place);
                    return None;
                }
                self.summary.unknown_lock_requirement = true;
            }
        }
        self.guard_errors.push(site);
        None
    }

    fn contains_local_view(origins: &Origins) -> bool {
        origins.iter().any(|origin| matches!(origin, Origin::View { .. } | Origin::ExpiredView))
    }

    fn contains_view(origins: &Origins) -> bool {
        origins.iter().any(|origin| matches!(origin, Origin::View { .. } | Origin::RequiredView(_) | Origin::ExpiredView))
    }

    fn expire_views(&self, lock: &Place, locals: &mut Bindings) -> Option<ExprId> {
        let previous = locals.held.get(lock).copied();
        for value in locals.values_mut() {
            let size = value.len();
            value.retain(|origin| match origin {
                Origin::View { epoch, .. } => Some(*epoch) != previous,
                Origin::RequiredView(view) => !self.summary.required_views.get(view)
                    .is_some_and(|places| places.iter().any(|place| &place.lock == lock)),
                _ => true,
            });
            if value.len() != size {
                value.insert(Origin::ExpiredView);
            }
        }
        previous
    }

    fn reacquire(&mut self, lock: Place, epoch: ExprId, locals: &mut Bindings) {
        let previous = self.expire_views(&lock, locals);
        if previous.is_some() {
            locals.held.insert(lock.clone(), epoch);
        }
        if matches!(lock.root, Origin::Receiver | Origin::Param(_))
            && lock.path.iter().collect::<HashSet<_>>().len() == lock.path.len()
        {
            self.summary.reacquired_locks.insert(lock);
        }
    }

    fn projected_view(
        &mut self,
        lock: Option<Place>,
        field: Span,
        expression: &Expr,
        locals: &Bindings,
    ) -> Origins {
        if let Some(epoch) = self.require_lock(lock.clone(), expression.span, locals) {
            return Origins::from([Origin::View { epoch, field }]);
        }
        if let Some(lock) = lock {
            if self.summary.required_locks.contains(&lock) && expression.id.is_set() {
                self.summary.required_views.entry(expression.id).or_default()
                    .insert(ProtectedPlace { lock, field });
                return Origins::from([Origin::RequiredView(expression.id)]);
            }
        }
        Origins::from([Origin::Unknown])
    }

    fn check_view(&mut self, value: &Origins, site: Span, locals: &Bindings) {
        if value.iter().any(|origin| match origin {
            Origin::View { epoch, .. } => !locals.held.values().any(|live| live == epoch),
            Origin::ExpiredView => true,
            _ => false,
        }) {
            self.view_errors.push(site);
        }
    }

    fn store(&mut self, value: Origins, site: Span) {
        if Self::contains_view(&value) {
            self.view_errors.push(site);
        }
        self.summary.retained.extend(value);
    }

    fn check_move(&mut self, name: &str, span: Span, locals: &Bindings) {
        if matches!(locals.moves.get(name), Some(VarState::Consumed(_) | VarState::MaybeConsumed(_))) {
            self.moved_errors.push(span);
        }
    }

    fn independently_readable(&self, ty: &ResolvedType, at: Span, ancestry: &mut HashSet<Span>) -> bool {
        match ty {
            ResolvedType::Scalar { .. } | ResolvedType::Float { .. }
            | ResolvedType::Bool | ResolvedType::Unit | ResolvedType::Never | ResolvedType::Str => true,
            ResolvedType::Tuple(items) => items.iter().all(|item| self.independently_readable(item, at, ancestry)),
            ResolvedType::Readonly(inner) => self.independently_readable(inner, at, ancestry),
            ResolvedType::Named { name, args, module } if args.is_empty() && module.is_empty() => {
                let Some(decl) = self.program.declarations_by_name.types_get_for_file(name, at.file_id) else {
                    return false;
                };
                if !ancestry.insert(decl.span) {
                    return false;
                }
                let readable = match &decl.kind {
                    crate::ast::TypeDeclKind::Newtype(inner) => self.independently_readable(
                        &ResolvedType::from_type_ref(inner), decl.span, ancestry,
                    ),
                    crate::ast::TypeDeclKind::NamedTuple(fields) if !decl.consume => {
                        fields.iter().all(|field| self.independently_readable(
                            &ResolvedType::from_type_ref(&field.ty), field.span, ancestry,
                        ))
                    }
                    crate::ast::TypeDeclKind::Record(fields)
                        if decl.allocation == crate::ast::AllocKind::Value && !decl.consume =>
                    {
                        fields.iter().all(|field| !field.consume
                            && self.independently_readable(
                                &ResolvedType::from_type_ref(&field.ty), field.span, ancestry,
                            ))
                    }
                    _ => false,
                };
                ancestry.remove(&decl.span);
                readable
            }
            _ => false,
        }
    }

    // Vec.contains compares elements with T's equality. Only built-in
    // equality is known to retain neither operand. A user-defined equal
    // must still go through the ordinary call analysis.
    fn primitive_vec_equality(&self, receiver: &Expr) -> bool {
        let Some(ResolvedType::Named { name, args, .. }) =
            self.program.types.get(&receiver.id).map(ResolvedType::peel_view)
        else { return false };
        if name != "Vec" { return false; }
        let [element] = args.as_slice() else { return false };
        match element.peel_view() {
            ResolvedType::Scalar { .. } | ResolvedType::Float { .. }
            | ResolvedType::Bool | ResolvedType::Str => true,
            ResolvedType::Named { name, args, module } =>
                name == "char" && args.is_empty() && module.is_empty(),
            _ => false,
        }
    }

    fn primitive_hash_key(&self, value: &Expr) -> bool {
        matches!(
            self.program.types.get(&value.id).map(ResolvedType::peel_view),
            Some(ResolvedType::Str | ResolvedType::Scalar { .. } | ResolvedType::Bool)
        ) || matches!(value.kind, ExprKind::StrLit(_) | ExprKind::IntLit(_) | ExprKind::BoolLit(_))
    }

    fn std_copy_result(&self, site: &Expr, target: Span) -> bool {
        if !self.program.std_copies.contains(&target) {
            return false;
        }
        let Some(ResolvedType::Named { name, args, .. }) = self.program.types.get(&site.id) else {
            return false;
        };
        matches!((name.as_str(), args.len()), ("Vec", 1) | ("HashMap", 2) | ("Set", 1))
            && args.iter().all(|arg| self.independently_readable(arg, site.span, &mut HashSet::new()))
    }

    fn unit_sum_declaration(&self, operand: &Expr) -> Option<Span> {
        let ResolvedType::Named { name, args, module } =
            self.program.types.get(&operand.id)?.peel_view()
        else {
            return None;
        };
        if !args.is_empty() || !module.is_empty() {
            return None;
        }
        let ctx = self.program.declarations_by_name;
        // A bare resolved name can lose its import identity. Also, the
        // emitter can select @equal or @compare without a callee entry.
        if ctx.colliding_type_names.contains(name)
            || ctx.method_overloads(name, "equal").is_some()
            || ctx.method_overloads(name, "compare").is_some()
        {
            return None;
        }
        let decl = ctx.types_get_for_file(name, operand.span.file_id)?;
        match &decl.kind {
            crate::ast::TypeDeclKind::Sum(variants)
                if variants.iter().all(|variant| matches!(variant.kind, crate::ast::SumVariantKind::Unit)) =>
            {
                Some(decl.span)
            }
            _ => None,
        }
    }

    fn expr(&mut self, expr: &Expr, locals: &mut Bindings) -> Origins {
        if self.program.unit_variants.contains(&expr.id) {
            return Origins::new();
        }
        let value = match &expr.kind {
            ExprKind::Ident(name) => {
                self.check_move(name, expr.span, locals);
                locals.get(name).cloned().unwrap_or_else(|| Origins::from([Origin::Unknown]))
            }
            ExprKind::SelfAccess => Origins::from([Origin::Receiver]),
            ExprKind::Member { obj, .. } => {
                let mut result = self.expr(obj, locals);
                if let Some(Projection { field, role: Some(FieldRole::State { lock, .. }), .. }) =
                    self.program.projections.get(&expr.id).copied()
                {
                    let place = self.place(obj, locals).map(|p| p.project(lock));
                    result = self.projected_view(place, field, expr, locals);
                }
                result
            }
            ExprKind::Index { obj, index } => {
                let mut value = self.expr(obj, locals);
                value.extend(self.expr(index, locals));
                if !self.program.projections.get(&obj.id).is_some_and(|projection| projection.builtin_vec) {
                    self.summary.retained.extend(&value);
                }
                value
            }
            ExprKind::Try(inner) | ExprKind::Bang(inner) => {
                let origins = self.expr(inner, locals);
                self.store(origins.clone(), expr.span);
                origins
            }
            ExprKind::As(inner, ty) => {
                let origins = self.expr(inner, locals);
                let target = ResolvedType::from_type_ref(ty);
                if matches!(target, ResolvedType::Scalar { .. } | ResolvedType::Float { .. })
                    && origins.is_empty()
                {
                    Origins::new()
                } else {
                    self.unknown()
                }
            }
            ExprKind::RefArg(_)
            | ExprKind::Unary { op: crate::ast::UnOp::AddrOf | crate::ast::UnOp::RawAddrOf, .. } => self.unknown(),
            ExprKind::Unary { operand, .. } => self.expr(operand, locals),
            ExprKind::TupleLit(values) => values.iter().flat_map(|v| self.expr(v, locals)).collect(),
            ExprKind::ArrayLit(values) => values.iter().flat_map(|v| match v {
                ArrayElem::Item(e) | ArrayElem::Spread(e) => self.expr(e, locals),
            }).collect(),
            ExprKind::RecordLit { fields, .. } => {
                let mut record = Origins::new();
                for (index, field) in fields.iter().enumerate() {
                    let origins = if let Some(value) = &field.value {
                        self.expr(value, locals)
                    } else {
                        locals.get(&field.name).cloned().unwrap_or_else(|| Origins::from([Origin::Unknown]))
                    };
                    if self.program.initializers.get(&expr.id)
                        .and_then(|protected| protected.get(index)) == Some(&true)
                    {
                        let source = match &field.value {
                            Some(Expr { kind: ExprKind::Ident(name), .. }) => Some(name.as_str()),
                            None if !field.is_spread => Some(field.name.as_str()),
                            _ => None,
                        };
                        self.install_state(&origins, source, field.span, locals);
                    }
                    record.extend(origins);
                }
                record
            }
            ExprKind::MapLit { elems, .. } => elems.iter().flat_map(|elem| match elem {
                MapElem::Pair(key, value) => {
                    let mut origins = self.expr(key, locals);
                    origins.extend(self.expr(value, locals));
                    origins
                }
                MapElem::Spread(map) => self.expr(map, locals),
            }).collect(),
            ExprKind::Call { func, args, trailing } => {
                self.call(expr, func, args, trailing.as_ref(), locals)
            }
            ExprKind::If { cond, then, else_, .. } => {
                self.expr(cond, locals);
                let mut then_state = locals.clone();
                let mut value = self.block(then, &mut then_state);
                let mut else_state = locals.clone();
                value.extend(match else_ {
                    Some(ElseBranch::Block(block)) => self.block(block, &mut else_state),
                    Some(ElseBranch::If(expr)) => self.expr(expr, &mut else_state),
                    None => Origins::new(),
                });
                Self::merge(&mut then_state, &else_state);
                *locals = then_state;
                value
            }
            ExprKind::IfLet { pattern, scrutinee, guard, then, else_, .. } => {
                let input = self.expr(scrutinee, locals);
                let mut branch = locals.clone();
                self.bind(pattern, &input, &mut branch);
                if let Some(guard) = guard { self.expr(guard, &mut branch); }
                let mut value = self.block(then, &mut branch);
                Self::merge(locals, &branch);
                value.extend(match else_ {
                    Some(ElseBranch::Block(block)) => self.block(block, locals),
                    Some(ElseBranch::If(expr)) => self.expr(expr, locals),
                    None => Origins::new(),
                });
                value
            }
            ExprKind::Match { scrutinee, arms } => {
                let input = self.expr(scrutinee, locals);
                let mut value = Origins::new();
                for arm in arms {
                    let mut branch = locals.clone();
                    self.bind(&arm.pattern, &input, &mut branch);
                    if let Some(guard) = &arm.guard { self.expr(guard, &mut branch); }
                    value.extend(match &arm.body {
                        MatchArmBody::Expr(expr) => self.expr(expr, &mut branch),
                        MatchArmBody::Block(block) => self.block(block, &mut branch),
                    });
                    Self::merge(locals, &branch);
                }
                value
            }
            ExprKind::For { pattern, iter, body, .. } => {
                let iterator = self.expr(iter, locals);
                // The verified HashMap iterator holds the map, but each
                // scalar pair it yields is copied. The iterator itself
                // still requires the live guard while advancing.
                let hash_iter = self.program.callees.get(&iter.id)
                    .and_then(|span| self.program.std_container_access.get(span))
                    .is_some_and(|access| matches!(access, ContainerAccess::HashIter));
                let copied_element = hash_iter && self.program.iteration_elements.get(&expr.id).is_some_and(|ty| {
                    self.independently_readable(ty, iter.span, &mut HashSet::new())
                });
                let no_aliases = Origins::new();
                let element = if copied_element { &no_aliases } else { &iterator };
                self.loop_block(Some((pattern, element)), None, None, Some((&iterator, iter.span)), body, locals);
                Origins::new()
            }
            ExprKind::While { cond, body, .. } => {
                self.loop_block(None, Some(cond), None, None, body, locals);
                Origins::new()
            }
            ExprKind::WhileLet { pattern, scrutinee, guard, body, .. } => {
                self.loop_block(Some((pattern, &Origins::new())), Some(scrutinee), guard.as_deref(), None, body, locals);
                Origins::new()
            }
            ExprKind::Loop { body, .. } => {
                self.loop_block(None, None, None, None, body, locals);
                Origins::new()
            }
            ExprKind::Spawn(body) => {
                let mut child = locals.clone();
                child.held.clear();
                child.guards.clear();
                let previous = std::mem::replace(&mut self.allow_caller_lock, false);
                let result = self.expr(body, &mut child);
                self.allow_caller_lock = previous;
                self.store(result, body.span);
                Origins::from([Origin::Unknown])
            }
            ExprKind::ParallelFor { pattern, iter, body, .. } => {
                let value = self.expr(iter, locals);
                self.store(value.clone(), iter.span);
                let mut child = locals.clone();
                child.held.clear();
                child.guards.clear();
                let previous = std::mem::replace(&mut self.allow_caller_lock, false);
                self.loop_block(Some((pattern, &value)), None, None, None, body, &mut child);
                self.allow_caller_lock = previous;
                Origins::from([Origin::Unknown])
            }
            ExprKind::Detach(block) | ExprKind::Blocking(block) => {
                let mut child = locals.clone();
                child.held.clear();
                child.guards.clear();
                let previous = std::mem::replace(&mut self.allow_caller_lock, false);
                let result = self.block(block, &mut child);
                self.allow_caller_lock = previous;
                self.store(result, block.span);
                Origins::from([Origin::Unknown])
            }
            ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
                if let Some(cancel) = cancel { self.expr(cancel, locals); }
                if let Some(deadline) = deadline { self.expr(&deadline.expr, locals); }
                if let Some(handler) = on_timeout { self.expr(handler, locals); }
                self.block(body, locals)
            }
            ExprKind::Select { arms } => {
                let mut result = Origins::new();
                let initial = locals.clone();
                for arm in arms {
                    let mut branch = initial.clone();
                    match &arm.op {
                        SelectOp::Recv { binding, chan, .. } => {
                            let channel = self.expr(chan, &mut branch);
                            self.store(channel, chan.span);
                            if let Some(binding) = binding {
                                branch.values.insert(binding.clone(), Origins::from([Origin::Unknown]));
                            }
                        }
                        SelectOp::Send { chan, value } => {
                            let channel = self.expr(chan, &mut branch);
                            self.store(channel, chan.span);
                            let value_origins = self.expr(value, &mut branch);
                            self.store(value_origins, value.span);
                        }
                        SelectOp::Default => {}
                    }
                    if let Some(guard) = &arm.guard {
                        self.expr(guard, &mut branch);
                    }
                    result.extend(self.block(&arm.body, &mut branch));
                    Self::merge(locals, &branch);
                }
                result
            }
            ExprKind::With { bindings, body } => {
                for binding in bindings {
                    let handler = self.expr(&binding.handler, locals);
                    self.store(handler, binding.span);
                }
                self.block(body, locals)
            }
            ExprKind::InterpolatedStr { parts } => {
                for part in parts {
                    if let InterpStrPart::Expr { expr, .. } = part {
                        let origins = self.expr(expr, locals);
                        self.store(origins, expr.span);
                    }
                }
                Origins::new()
            }
            ExprKind::Block(block) | ExprKind::Forbid { body: block, .. }
            | ExprKind::Realtime { body: block, .. } => self.block(block, locals),
            ExprKind::Binary { op: BinOp::And | BinOp::Or, left, right } => {
                self.expr(left, locals);
                let mut evaluated = locals.clone();
                self.expr(right, &mut evaluated);
                Self::merge(locals, &evaluated);
                Origins::new()
            }
            ExprKind::Binary { op, left, right } => {
                let mut value = self.expr(left, locals);
                value.extend(self.expr(right, locals));
                // Equality of a payload-free sum compares the tag only.
                if matches!(op, BinOp::Eq | BinOp::Neq)
                    && !self.program.callees.contains_key(&expr.id)
                    && self.unit_sum_declaration(left)
                        .is_some_and(|decl| self.unit_sum_declaration(right) == Some(decl))
                {
                    Origins::new()
                } else {
                    // Other operators may call code that retains their operands.
                    self.summary.retained.extend(&value);
                    value
                }
            }
            ExprKind::Coalesce(left, right) => {
                let mut value = self.expr(left, locals);
                value.extend(self.expr(right, locals));
                value
            }
            ExprKind::Is(inner, _) => {
                self.expr(inner, locals);
                Origins::new()
            }
            ExprKind::Throw(e) => {
                let origins = self.expr(e, locals);
                self.store(origins, e.span);
                Origins::new()
            }
            ExprKind::IntLit(_) | ExprKind::FloatLit(_) | ExprKind::StrLit(_) | ExprKind::HexBlobLit(_)
            | ExprKind::BoolLit(_) | ExprKind::UnitLit | ExprKind::CharLit(_) | ExprKind::NullPtrLit => Origins::new(),
            _ => self.unverified_flow(expr.span, locals),
        };
        let mut value = value;
        if matches!(expr.kind, ExprKind::ArrayLit(_) | ExprKind::MapLit { .. } | ExprKind::RecordLit { .. }) {
            value.insert(if expr.id.is_set() { Origin::Fresh(expr.id) } else { Origin::Unknown });
        }
        match self.program.types.get(&expr.id) {
            Some(ty) if self.independently_readable(ty, expr.span, &mut HashSet::new()) => Origins::new(),
            _ => {
                self.check_view(&value, expr.span, locals);
                value
            }
        }
    }

    fn loop_block(
        &mut self,
        element: Option<(&Pattern, &Origins)>,
        condition: Option<&Expr>,
        guard: Option<&Expr>,
        iterator: Option<(&Origins, Span)>,
        block: &Block,
        locals: &mut Bindings,
    ) {
        loop {
            let mut next = locals.clone();
            if let Some((origins, span)) = iterator {
                self.check_view(origins, span, &next);
            }
            let condition_value = condition.map(|condition| self.expr(condition, &mut next));
            if let Some((pattern, origins)) = element {
                self.bind(pattern, condition_value.as_ref().unwrap_or(origins), &mut next);
            }
            if let Some(guard) = guard {
                self.expr(guard, &mut next);
            }
            self.block_result(block, &mut next, false);
            let mut joined = locals.clone();
            Self::merge(&mut joined, &next);
            if &joined == locals {
                break;
            }
            *locals = joined;
        }
    }

    fn install_state(
        &mut self,
        origins: &Origins,
        source: Option<&str>,
        span: Span,
        locals: &mut Bindings,
    ) -> bool {
        let owned_input = source.filter(|_| {
            !origins.is_empty() && origins.iter().all(|origin| self.transferable_inputs.contains(origin))
        });
        if !self.is_disconnected(origins)
            || locals.iter().any(|(name, other)| {
                Some(name.as_str()) != owned_input
                    && !matches!(locals.moves.get(name), Some(VarState::Consumed(_)))
                    && !other.is_disjoint(origins)
            })
        {
            self.store_errors.push(span);
            return false;
        }
        if let Some(name) = owned_input {
            locals.moves.insert(name.to_string(), VarState::Consumed(span));
        }
        true
    }

    fn install_in_view(&mut self, value: &Origins, receiver: &Origins, site: Span, locals: &mut Bindings) {
        if value.is_subset(receiver) {
            return;
        }
        if !self.is_disconnected(value) {
            self.store_errors.push(site);
            return;
        }
        let views: Origins = receiver.iter().copied().filter(|origin| {
            matches!(origin, Origin::View { .. } | Origin::RequiredView(_))
        }).collect();
        for other in locals.values_mut() {
            if !other.is_disjoint(value) {
                other.extend(&views);
            }
        }
    }

    fn is_disconnected(&self, origins: &Origins) -> bool {
        origins.is_disjoint(&self.summary.retained)
            && origins.iter().all(|origin| {
                matches!(origin, Origin::Fresh(_)) || self.transferable_inputs.contains(origin)
            })
    }

    fn merge(locals: &mut Bindings, branch: &Bindings) {
        let mut divergent_epochs = HashSet::new();
        locals.held.retain(|place, epoch| {
            let Some(other_epoch) = branch.held.get(place) else { return false };
            if epoch != other_epoch {
                divergent_epochs.insert(*epoch);
                divergent_epochs.insert(*other_epoch);
            }
            true
        });
        locals.guards.retain(|name, place| branch.guards.get(name) == Some(place));
        locals.places.retain(|name, place| branch.places.get(name) == Some(place));
        locals.guard_results.retain(|id, guard| branch.guard_results.get(id) == Some(guard));
        for (key, state) in &mut locals.moves {
            if let Some(inferred) = branch.moves.get(key) {
                *state = consume_join2(state, inferred);
            }
        }
        for (key, value) in &mut locals.values {
            if let Some(inferred) = branch.get(key) {
                value.extend(inferred);
            }
            if value.iter().any(|origin| matches!(origin, Origin::View { epoch, .. }
                if divergent_epochs.contains(epoch)))
            {
                value.insert(Origin::ExpiredView);
            }
        }
    }

    fn invoke_literal(
        &mut self,
        arg: Option<&Expr>,
        trailing: Option<&Trailing>,
        locals: &mut Bindings,
        lock: Place,
        epoch: ExprId,
        keep_lock: bool,
    ) -> Option<Origins> {
        let mut callback = Body {
            program: self.program,
            summaries: self.summaries,
            inputs: self.inputs.clone(),
            writable_params: self.writable_params.clone(),
            transferable_inputs: self.transferable_inputs.clone(),
            summary: Summary::default(),
            allow_caller_lock: self.allow_caller_lock,
            transfer_errors: Vec::new(),
            guard_errors: Vec::new(),
            view_errors: Vec::new(),
            store_errors: Vec::new(),
            moved_errors: Vec::new(),
            transfer_calls: HashMap::new(),
            synchronous_callbacks: HashMap::new(),
        };
        let mut scope = locals.clone();
        scope.held.insert(lock.clone(), epoch);
        let (value, body_span) = match (arg.map(|e| &e.kind), trailing) {
            (Some(ExprKind::ClosureFull(sig)), None) | (None, Some(Trailing::Fn(sig)))
                if sig.params.is_empty() =>
            {
                match &sig.body {
                    FnBody::Expr(expr) => (callback.expr(expr, &mut scope), expr.span),
                    FnBody::Block(block) => (callback.block(block, &mut scope), block.span),
                    FnBody::External => return None,
                }
            }
            (Some(ExprKind::ClosureLight { params, body }), None) if params.is_empty() => {
                match body {
                    ClosureBody::Expr(expr) => (callback.expr(expr, &mut scope), expr.span),
                    ClosureBody::Block(block) => (callback.block(block, &mut scope), block.span),
                }
            }
            (Some(ExprKind::Lambda { params, body, .. }), None) if params.is_empty() => {
                (callback.expr(body, &mut scope), body.span)
            }
            (None, Some(Trailing::Block(block))) => (callback.block(block, &mut scope), block.span),
            _ => return None,
        };
        self.synchronous_callbacks.insert(epoch, body_span);
        self.synchronous_callbacks.extend(callback.synchronous_callbacks);
        if keep_lock {
            if scope.held.get(&lock) != Some(&epoch) {
                self.guard_errors.push(body_span);
            }
        } else {
            scope.held.remove(&lock);
        }
        Self::merge(locals, &scope);
        self.summary.required_locks.extend(callback.summary.required_locks);
        for (site, places) in callback.summary.required_views {
            self.summary.required_views.entry(site).or_default().extend(places);
        }
        self.summary.unknown_lock_requirement |= callback.summary.unknown_lock_requirement;
        self.guard_errors.extend(callback.guard_errors);
        self.view_errors.extend(callback.view_errors);
        self.store_errors.extend(callback.store_errors);
        self.moved_errors.extend(callback.moved_errors);
        for (call, positions) in callback.transfer_calls {
            self.transfer_calls.entry(call).or_default().extend(positions);
        }
        self.summary.released_locks.extend(callback.summary.released_locks);
        self.summary.unverified_guard_roots.extend(callback.summary.unverified_guard_roots);
        self.summary.unverified_guard_scope |= callback.summary.unverified_guard_scope;
        self.summary.reacquired_locks.extend(callback.summary.reacquired_locks);
        self.summary.written.extend(callback.summary.written);
        self.summary.retained.extend(callback.summary.retained);
        self.summary.opaque |= callback.summary.opaque;
        self.transfer_errors.extend(callback.transfer_errors);
        let mut returned = callback.summary.returned;
        returned.extend(value);
        let original_count = returned.len();
        returned.retain(|origin| !matches!(origin, Origin::View { epoch: id, .. } if *id == epoch));
        if returned.len() != original_count {
            let span = arg.map(|expr| expr.span)
                .or_else(|| trailing.map(Trailing::span))
                .expect("an invoked callback has a span");
            self.view_errors.push(span);
            returned.insert(Origin::Unknown);
        }
        Some(returned)
    }

    fn check_transfer(
        &mut self,
        index: usize,
        args: &[CallArg],
        values: &[Origins],
        locals: &Bindings,
    ) {
        let arg = args[index].expr();
        let source = if let ExprKind::Ident(name) = &arg.kind {
            Some(name.as_str())
        } else {
            None
        };
        let origins = &values[index];
        let other_holder = locals.iter().any(|(name, value)| {
            Some(name.as_str()) != source
                && !matches!(locals.moves.get(name), Some(VarState::Consumed(_)))
                && !value.is_disjoint(origins)
        }) || values.iter().enumerate().any(|(i, value)| {
            i != index && !value.is_disjoint(origins)
        });
        if other_holder || self.summary.opaque || !self.is_disconnected(origins) {
            self.transfer_errors.push(arg.span);
        }
    }

    fn instantiate_call_place(
        &self,
        required: &Place,
        receiver: Option<&Place>,
        args: &[CallArg],
        ordered: &[crate::argbind::ArgBinding],
        locals: &Bindings,
    ) -> Option<Place> {
        use crate::argbind::ArgBinding;
        let mut base = match required.root {
            Origin::Receiver => receiver.cloned(),
            Origin::Param(index) => match ordered.get(index) {
                Some(ArgBinding::Positional(i) | ArgBinding::Named(i)) => {
                    self.place(args[*i].expr(), locals)
                }
                _ => None,
            },
            _ => None,
        }?;
        base.path.extend(&required.path);
        Some(base)
    }

    fn apply_lock_summary(
        &mut self,
        summary: &Summary,
        receiver: Option<&Place>,
        args: &[CallArg],
        ordered: &[crate::argbind::ArgBinding],
        site: &Expr,
        locals: &mut Bindings,
    ) {
        for required in &summary.required_locks {
            let at_call = self.instantiate_call_place(required, receiver, args, ordered, locals);
            self.require_lock(at_call, site.span, locals);
        }
        for lock in &summary.reacquired_locks {
            if let Some(lock) = self.instantiate_call_place(lock, receiver, args, ordered, locals) {
                self.reacquire(lock, site.id, locals);
            } else {
                locals.held.clear();
            }
        }
        for released in &summary.released_locks {
            if let Some(lock) = self.instantiate_call_place(released, receiver, args, ordered, locals) {
                self.end_guard(lock, locals);
            } else {
                locals.held.clear();
            }
        }
        let unverified: Option<Vec<_>> = summary.unverified_guard_roots.iter()
            .map(|root| self.instantiate_call_place(root, receiver, args, ordered, locals)).collect();
        if let Some(roots) = unverified.filter(|_| !summary.unverified_guard_scope) {
            self.forget_guard_roots(&roots, locals);
        } else {
            // The caller cannot identify which lock the opaque projection
            // refers to. Forget its epochs and propagate that uncertainty.
            let affected: HashSet<_> = locals.held.keys()
                .chain(self.summary.required_locks.iter()).cloned().collect();
            for lock in affected {
                self.end_guard(lock, locals);
            }
            self.summary.unverified_guard_scope = true;
        }
    }

    fn end_guard(&mut self, lock: Place, locals: &mut Bindings) {
        self.expire_views(&lock, locals);
        locals.held.remove(&lock);
        if matches!(lock.root, Origin::Receiver | Origin::Param(_)) {
            if lock.path.iter().collect::<HashSet<_>>().len() == lock.path.len() {
                self.summary.released_locks.insert(lock);
            } else {
                locals.held.clear();
            }
        }
    }

    fn consume_slot_guard(&mut self, arg: &Expr, locals: &mut Bindings) {
        if let ExprKind::Ident(name) = &arg.kind {
            if let Some(lock) = locals.guards.remove(name) {
                self.end_guard(lock, locals);
            }
        }
    }

    fn forget_unverified_guards(
        &mut self,
        receiver: Option<&Place>,
        args: &[CallArg],
        locals: &mut Bindings,
    ) {
        let places: Vec<_> = args.iter().filter_map(|arg| self.place(arg.expr(), locals))
            .chain(receiver.cloned()).collect();
        self.forget_guard_roots(&places, locals);
    }

    fn forget_guard_roots(&mut self, places: &[Place], locals: &mut Bindings) {
        let affected: HashSet<_> = locals.held.keys()
            .chain(self.summary.required_locks.iter()).filter(|lock| {
                places.iter().any(|base| lock.root == base.root && lock.path.starts_with(&base.path))
            }).cloned().collect();
        for lock in affected {
            self.end_guard(lock, locals);
        }
        self.summary.unverified_guard_roots.extend(places.iter().filter(|place| {
            matches!(place.root, Origin::Receiver | Origin::Param(_))
                && place.path.iter().collect::<HashSet<_>>().len() == place.path.len()
        }).cloned());
    }

    fn slot_lock_summary(&self, slot: &SlotContract, receiver: &Origins) -> Option<Summary> {
        // A fresh origin with a concrete type proves the representation of
        // this receiver. An erased parameter or factory result proves none.
        if receiver.len() != 1 {
            return None;
        }
        let Origin::Fresh(id) = receiver.iter().next()? else { return None };
        let declaration = self.program.concrete_records.get(id)?;
        let implementations = self.program.slot_implementations.get(&slot.method?)?;
        let mut candidates = implementations.iter().filter(|span| {
            let Some(fd) = self.program.declarations.get(*span) else { return false };
            let Some(receiver) = &fd.receiver else { return false };
            self.program.declarations_by_name.types_get_for_file(&receiver.type_name, fd.span.file_id)
                .is_some_and(|ty| &ty.span == declaration)
        });
        let implementation = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        let summary = self.summaries.get(implementation)?;
        (!summary.unknown_lock_requirement && !summary.opaque).then(|| summary.clone())
    }

    fn call_slot(
        &mut self,
        slot: &SlotContract,
        site: &Expr,
        receiver: &Origins,
        receiver_place: Option<&Place>,
        args: &[CallArg],
        values: &[Origins],
        locals: &mut Bindings,
    ) -> Option<Origins> {
        use crate::argbind::ArgBinding;
        let ordered = if let Some(params) = &slot.named_params {
            crate::argbind::bind_call_args(params, args).ok()
        } else if args.len() == slot.arity && args.iter().all(|arg| matches!(arg, CallArg::Item(_))) {
            Some((0..args.len()).map(ArgBinding::Positional).collect())
        } else {
            None
        };
        let Some(ordered) = ordered else {
            self.forget_unverified_guards(receiver_place, args, locals);
            for arg in args {
                self.consume_slot_guard(arg.expr(), locals);
            }
            return None;
        };
        let unverified_default = slot.named_params.is_some() && slot.method.is_none() && slot.has_isolation();
        if unverified_default || ordered.iter().any(|binding| {
            matches!(binding, ArgBinding::Default | ArgBinding::Variadic(_) | ArgBinding::StaticPack(_))
        }) {
            self.forget_unverified_guards(receiver_place, args, locals);
            for (index, binding) in ordered.iter().enumerate() {
                if matches!(ParamIsolation::at(&slot.params, index),
                    ParamIsolation::Consume | ParamIsolation::Transfer)
                {
                    if let ArgBinding::Positional(i) | ArgBinding::Named(i) = binding {
                        self.consume_slot_guard(args[*i].expr(), locals);
                    }
                }
            }
            return None;
        }
        if let Some(summary) = self.slot_lock_summary(slot, receiver) {
            self.apply_lock_summary(&summary, receiver_place, args, &ordered, site, locals);
        } else {
            // An unverified slot does not prove a live epoch for a lock
            // reachable through its receiver or arguments.
            self.forget_unverified_guards(receiver_place, args, locals);
        }
        let mut retained = receiver.clone();
        for (pi, binding) in ordered.iter().enumerate() {
            let mode = ParamIsolation::at(&slot.params, pi);
            match binding {
                ArgBinding::Positional(i) | ArgBinding::Named(i) => match mode {
                    ParamIsolation::Borrow => {}
                    ParamIsolation::Transfer => {
                        self.check_transfer(*i, args, values, locals);
                        self.transfer_calls.entry(site.id).or_default().insert(*i);
                        if let ExprKind::Ident(name) = &args[*i].expr().kind {
                            locals.places.remove(name);
                            locals.moves.insert(name.clone(), VarState::Consumed(site.span));
                        }
                        self.consume_slot_guard(args[*i].expr(), locals);
                    }
                    ParamIsolation::Consume => {
                        self.transfer_calls.entry(site.id).or_default().insert(*i);
                        self.consume_slot_guard(args[*i].expr(), locals);
                        retained.extend(&values[*i]);
                    }
                    ParamIsolation::Unspecified => retained.extend(&values[*i]),
                },
                ArgBinding::Default | ArgBinding::Variadic(_) | ArgBinding::StaticPack(_) => return None,
            }
        }
        let mut result = retained.clone();
        self.store(retained, site.span);
        if slot.result_isolated && site.id.is_set() {
            Some(Origins::from([Origin::Fresh(site.id)]))
        } else {
            result.insert(Origin::Unknown);
            Some(result)
        }
    }

    fn call(
        &mut self,
        site: &Expr,
        func: &Expr,
        args: &[CallArg],
        trailing: Option<&Trailing>,
        locals: &mut Bindings,
    ) -> Origins {
        let func = match &func.kind {
            ExprKind::TurboFish { base, .. } => base.as_ref(),
            _ => func,
        };
        let obj = match &func.kind {
            ExprKind::Member { obj, .. } => Some(obj.as_ref()),
            _ => None,
        };
        let receiver = obj.map(|obj| self.expr(obj, locals)).unwrap_or_default();
        let place = obj.and_then(|obj| self.place(obj, locals));
        let target = self.program.callees.get(&site.id).copied();
        if let Some(target) = target {
            if self.program.acquire.contains(&target) {
                return Origins::from([Origin::Unknown]);
            }
            if self.program.release.contains(&target) {
                if let Some(lock) = &place {
                    locals.held.remove(lock);
                    if matches!(lock.root, Origin::Receiver | Origin::Param(_)) {
                        self.summary.released_locks.insert(lock.clone());
                    }
                } else {
                    locals.held.clear();
                }
                return Origins::new();
            } else if self.program.unlock.contains(&target) {
                if let Some(Expr { kind: ExprKind::Ident(name), .. }) = obj {
                    if let Some(lock) = locals.guards.remove(name) {
                        locals.held.remove(&lock);
                    } else {
                        locals.held.clear();
                    }
                } else {
                    locals.held.clear();
                }
                return Origins::new();
            } else if self.program.with_lock.contains(&target) {
                let input = match args {
                    [] if trailing.is_some() => Some(None),
                    [arg] if trailing.is_none() => Some(Some(arg.expr())),
                    _ => None,
                };
                if let (Some(input), Some(lock)) = (input, place.clone()) {
                    if let Some(result) = self.invoke_literal(input, trailing, locals, lock, site.id, false) {
                        return result;
                    }
                }
            }
        }
        if let Some(&has_predicate) = target.and_then(|target| self.program.waits.get(&target)) {
            let mutex = args.iter().find(|arg| matches!(arg, CallArg::Named { name, .. } if name == "m"))
                .or_else(|| args.first().filter(|arg| matches!(arg, CallArg::Item(_))));
            let predicate = has_predicate.then(|| {
                args.iter().find(|arg| matches!(arg, CallArg::Named { name, .. } if name == "predicate"))
                    .or_else(|| args.get(1).filter(|arg| matches!(arg, CallArg::Item(_))))
            }).flatten();
            for arg in args {
                if predicate.is_none_or(|predicate| !std::ptr::eq(arg, predicate)) {
                    self.expr(arg.expr(), locals);
                }
            }
            if let Some(lock) = mutex.and_then(|arg| self.place(arg.expr(), locals)) {
                self.require_lock(Some(lock.clone()), site.span, locals);
                self.reacquire(lock.clone(), site.id, locals);
                if has_predicate {
                    // The predicate may run again after a wait. Existing
                    // views are stale on that path, while a fresh projection
                    // is protected by the reacquired epoch.
                    let predicate = predicate.map(CallArg::expr);
                    if self.invoke_literal(predicate, trailing, locals, lock, site.id, true).is_none() {
                        let verified_named = predicate.and_then(|expr| self.program.callees.get(&expr.id))
                            .and_then(|callee| self.summaries.get(callee))
                            .is_some_and(|summary| {
                                !summary.opaque
                                    && !summary.unknown_lock_requirement
                                    && summary.required_locks.is_empty()
                                    && summary.released_locks.is_empty()
                                    && summary.reacquired_locks.is_empty()
                            });
                        if !verified_named {
                            self.guard_errors.push(predicate.map_or(site.span, |expr| expr.span));
                        }
                    }
                }
            } else {
                self.guard_errors.push(site.span);
            }
            return Origins::new();
        }
        let values: Vec<_> = args.iter().map(|arg| self.expr(arg.expr(), locals)).collect();
        if target.is_some_and(|target| self.program.atomic_operations.contains(&target)) {
            // These canonical runtime calls take scalar arguments and only
            // access the cell during the call. They retain no receiver alias.
            return Origins::new();
        }
        if trailing.is_none() && values.iter().all(Origins::is_empty)
            && target.is_some_and(|target| self.program.std_allocations.contains(&target))
        {
            return Origins::from([Origin::Fresh(site.id)]);
        }
        if trailing.is_none() && target.is_some_and(|target| self.std_copy_result(site, target)) {
            return Origins::from([Origin::Fresh(site.id)]);
        }
        if trailing.is_none() && Self::contains_view(&receiver) {
            let access = target.and_then(|target| self.program.std_container_access.get(&target).copied());
            let primitive_key = args.first().is_some_and(|arg| self.primitive_hash_key(arg.expr()));
            match access {
                Some(ContainerAccess::View | ContainerAccess::HashIter) => return receiver,
                Some(ContainerAccess::VecContains) if obj.is_some_and(|o| self.primitive_vec_equality(o)) => {
                    return Origins::new();
                }
                Some(ContainerAccess::HashView) if primitive_key => return receiver,
                Some(ContainerAccess::Write) => {
                    for (arg, origins) in args.iter().zip(&values) {
                        self.install_in_view(origins, &receiver, arg.expr().span, locals);
                    }
                    return receiver;
                }
                Some(ContainerAccess::HashWrite) if primitive_key => {
                    for (arg, origins) in args.iter().zip(&values).skip(1) {
                        self.install_in_view(origins, &receiver, arg.expr().span, locals);
                    }
                    return receiver;
                }
                _ => {}
            }
        }
        let program = self.program;
        let summaries = self.summaries;
        let resolved = target.and_then(|span| {
            let callee = program.declarations.get(&span)?;
            let summary = summaries.get(&span)?;
            let ordered = crate::argbind::bind_call_args(&callee.params, args).ok()?;
            Some((*callee, summary, ordered))
        });
        if trailing.is_none() {
            if let Some((callee, summary, ordered)) = resolved {
                use crate::argbind::ArgBinding;
                for (param, binding) in callee.params.iter().zip(&ordered) {
                    if param.isolation != ParamIsolation::Transfer {
                        continue;
                    }
                    match binding {
                        ArgBinding::Positional(i) | ArgBinding::Named(i) => {
                            self.check_transfer(*i, args, &values, locals);
                        }
                        ArgBinding::Default | ArgBinding::Variadic(_) | ArgBinding::StaticPack(_) => {
                            self.transfer_errors.push(site.span);
                        }
                    }
                }
                if callee.params.iter().any(|param| param.isolation == ParamIsolation::Transfer) {
                    let consumed = ordered.iter().zip(&callee.params).filter_map(|(binding, param)| {
                        match binding {
                            ArgBinding::Positional(i) | ArgBinding::Named(i) if param.consume => Some(*i),
                            _ => None,
                        }
                    });
                    self.transfer_calls.entry(site.id).or_default().extend(consumed);
                }
                if summary.unknown_lock_requirement {
                    self.summary.unknown_lock_requirement = true;
                    self.guard_errors.push(site.span);
                }
                self.apply_lock_summary(summary, place.as_ref(), args, &ordered, site, locals);
                for (index, (param, binding)) in callee.params.iter().zip(&ordered).enumerate() {
                    if !param.consume {
                        continue;
                    }
                    let (ArgBinding::Positional(i) | ArgBinding::Named(i)) = binding else { continue };
                    let ExprKind::Ident(name) = &args[*i].expr().kind else { continue };
                    let Some(lock) = locals.guards.remove(name) else { continue };
                    let Some(epoch) = locals.held.remove(&lock) else { continue };
                    let origin = Origin::Param(index);
                    if !summary.opaque && !summary.retained.contains(&origin)
                        && summary.returned == Origins::from([origin])
                    {
                        locals.guard_results.insert(site.id, (lock, epoch));
                    }
                }
                self.summary.opaque |= summary.opaque;
                let instantiate = |origins: &Origins| {
                    let mut out = Origins::new();
                    for origin in origins {
                        match origin {
                            Origin::Receiver => out.extend(&receiver),
                            Origin::Param(index) => match ordered.get(*index) {
                                Some(ArgBinding::Positional(i) | ArgBinding::Named(i)) => out.extend(&values[*i]),
                                _ => {
                                    out.extend(values.iter().flatten());
                                    out.insert(Origin::Unknown);
                                }
                            },
                            Origin::Fresh(_) => {
                                out.insert(if site.id.is_set() { Origin::Fresh(site.id) } else { Origin::Unknown });
                            }
                            Origin::View { .. } | Origin::ExpiredView | Origin::Unknown => {
                                out.insert(Origin::Unknown);
                            }
                            Origin::RequiredView(_) => {}
                        }
                    }
                    out
                };
                for origin in &summary.written {
                    match origin {
                        Origin::Receiver => {
                            if let Some(obj) = obj { self.write_through(obj, locals); }
                        }
                        Origin::Param(index) => {
                            if let Some(ArgBinding::Positional(i) | ArgBinding::Named(i)) = ordered.get(*index) {
                                self.write_place(args[*i].expr(), locals);
                            }
                        }
                        _ => {}
                    }
                }
                self.summary.written.extend(instantiate(&summary.written).intersection(&self.inputs));
                let mut retained = instantiate(&summary.retained);
                let mut returned = instantiate(&summary.returned);
                for (origins, into) in [
                    (&summary.retained, &mut retained),
                    (&summary.returned, &mut returned),
                ] {
                    for origin in origins {
                        if let Origin::RequiredView(view) = origin {
                            if let Some(locks) = summary.required_views.get(view) {
                                for required in locks {
                                    let lock = self.instantiate_call_place(
                                        &required.lock, place.as_ref(), args, &ordered, locals,
                                    );
                                    into.extend(self.projected_view(lock, required.field, site, locals));
                                }
                            } else {
                                into.insert(Origin::Unknown);
                            }
                        }
                    }
                }
                self.store(retained, site.span);
                return returned;
            }
        }
        if trailing.is_none() {
            if let Some(slot) = program.slots.get(&site.id) {
                if let Some(result) = self.call_slot(slot, site, &receiver, place.as_ref(), args, &values, locals) {
                    return result;
                }
            }
        }
        let mut unknown = receiver;
        unknown.extend(values.into_iter().flatten());
        match &func.kind {
            ExprKind::Ident(name) => {
                if let Some(value) = locals.get(name) { unknown.extend(value); }
            }
            ExprKind::Member { .. } | ExprKind::Path(_) => {}
            _ => unknown.extend(self.expr(func, locals)),
        }
        if let Some(trailing) = trailing {
            unknown.extend(self.unverified_flow(trailing.span(), locals));
        }
        unknown.insert(Origin::Unknown);
        self.summary.opaque = true;
        self.store(unknown.clone(), site.span);
        unknown
    }
}

fn analyze_body<'a, 'm, 'p>(
    fd: &FnDecl,
    program: &'p Program<'a, 'm>,
    summaries: &'p HashMap<Span, Summary>,
    summary: Summary,
) -> Body<'a, 'm, 'p> {
    let mut locals = Bindings::default();
    for (index, param) in fd.params.iter().enumerate() {
        let root = Origin::Param(index);
        if param.is_mut { locals.input_slots.insert(param.name.clone(), index); }
        locals.values.insert(param.name.clone(), Origins::from([root]));
        locals.moves.insert(param.name.clone(), VarState::Live);
        locals.places.insert(param.name.clone(), Place { root, path: Vec::new() });
    }
    let mut inputs: Origins = locals.values().flatten().copied().collect();
    if fd.receiver.is_some() {
        inputs.insert(Origin::Receiver);
    }
    let writable_params = fd.params.iter()
        .filter(|param| param.is_mut)
        .map(|param| param.name.clone())
        .collect();
    let transferable_inputs = fd.params.iter().enumerate()
        .filter(|(_, param)| param.isolation == ParamIsolation::Transfer)
        .map(|(index, _)| Origin::Param(index))
        .collect();
    let mut body = Body {
        program,
        summaries,
        inputs,
        writable_params,
        transferable_inputs,
        summary,
        allow_caller_lock: true,
        transfer_errors: Vec::new(),
        guard_errors: Vec::new(),
        view_errors: Vec::new(),
        store_errors: Vec::new(),
        moved_errors: Vec::new(),
        transfer_calls: HashMap::new(),
        synchronous_callbacks: HashMap::new(),
    };
    for (index, param) in fd.params.iter().enumerate() {
        if body.independently_readable(&ResolvedType::from_type_ref(&param.ty), param.span, &mut HashSet::new()) {
            body.inputs.remove(&Origin::Param(index));
            locals.values.insert(param.name.clone(), Origins::new());
        }
    }
    let result_type = fd.return_type.as_ref().map(ResolvedType::from_type_ref)
        .unwrap_or(ResolvedType::Unit);
    let unit_result = matches!(result_type, ResolvedType::Unit);
    let returned = match &fd.body {
        FnBody::Block(block) => body.block_result(block, &mut locals, !unit_result),
        FnBody::Expr(expr) => body.expr(expr, &mut locals),
        FnBody::External => unreachable!(),
    };
    let independent_result = body.independently_readable(&result_type, fd.span, &mut HashSet::new());
    if !unit_result && Body::contains_local_view(&returned) {
        let span = match &fd.body {
            FnBody::Expr(expr) => expr.span,
            FnBody::Block(block) => block.trailing.as_ref().map_or(block.span, |tail| tail.span),
            FnBody::External => unreachable!(),
        };
        body.view_errors.push(span);
    }
    if independent_result {
        body.summary.returned.clear();
    } else {
        body.summary.returned.extend(returned);
    }
    body
}

fn infer(program: &Program<'_, '_>) -> HashMap<Span, Summary> {
    let mut summaries: HashMap<_, _> = program.declarations.iter()
        .filter(|(_, f)| !matches!(f.body, FnBody::External))
        .map(|(span, _)| (*span, Summary::default()))
        .collect();
    loop {
        let mut additions = Vec::new();
        for (span, current) in &summaries {
            let fd = program.declarations[span];
            let checked = analyze_body(fd, program, &summaries, current.clone());
            if &checked.summary != current {
                additions.push((*span, checked.summary));
            }
        }
        if additions.is_empty() {
            return summaries;
        }
        summaries.extend(additions);
    }
}

// D446 uses the same declaration identities for lock origins and fiber calls.
pub(in crate::types) fn std_copy(module: &Module, fd: &FnDecl) -> Option<Span> {
    let path = module.stdlib_files.get(&fd.span.file_id)?;
    let receiver = fd.receiver.as_ref()?.type_name.as_str();
    let std_source = match receiver {
        "Vec" => "collections/vec/protocols.nv",
        "HashMap" => "collections/hash_map/core.nv",
        _ => return None,
    };
    (fd.name == "clone" && path == std::path::Path::new(std_source)).then_some(fd.span)
}

pub(in crate::types) fn std_allocation(module: &Module, fd: &FnDecl) -> Option<Span> {
    let path = module.stdlib_files.get(&fd.span.file_id)?;
    let receiver = fd.receiver.as_ref()?;
    let source = match receiver.type_name.as_str() {
        "Vec" => "collections/vec/core.nv",
        "HashMap" => "collections/hash_map/core.nv",
        "Set" => "collections/set/core.nv",
        _ => return None,
    };
    let capacity = matches!(fd.params.as_slice(), [p]
        if matches!(&p.ty, crate::ast::TypeRef::Named { path, .. }
            if path.as_slice() == ["int"]));
    (fd.name == "new" && capacity && path.as_path() == std::path::Path::new(source))
        .then_some(fd.span)
}

pub(in crate::types) fn check_contracts(
    module: &Module,
    callees: &HashMap<ExprId, Span>,
    types: &HashMap<ExprId, ResolvedType>,
    projections: &HashMap<ExprId, Projection>,
    initializers: &HashMap<ExprId, Vec<bool>>,
    iteration_elements: &HashMap<ExprId, ResolvedType>,
    slots: &HashMap<ExprId, SlotContract>,
    callbacks: &HashMap<Span, FnDecl>,
    slot_implementations: &HashMap<Span, HashSet<Span>>,
    declarations_by_name: &TypeCheckCtx<'_>,
    transfer_calls: &mut HashMap<ExprId, HashSet<usize>>,
    synchronous_callbacks: &mut HashMap<ExprId, Span>,
    writers: Option<&mut HashSet<Span>>,
    errors: &mut Vec<Diagnostic>,
) {
    let skip_isolation = projections.is_empty() && initializers.is_empty() && slots.is_empty()
        && callbacks.is_empty() && !module.items.iter().any(|item| {
            matches!(item, Item::Fn(fd) if fd.return_isolated
                || fd.params.iter().any(|param| param.isolation != ParamIsolation::Unspecified))
        });
    if skip_isolation && writers.is_none() { return; }
    let test_bodies: Vec<_> = module.items.iter().filter_map(|item| match item {
        Item::Test(test) => Some(FnDecl {
            span: test.span,
            body: FnBody::Block(test.body.clone()),
            ..FnDecl::default()
        }),
        _ => None,
    }).collect();
    let declarations: HashMap<_, _> = module.items.iter().filter_map(|item| match item {
        Item::Fn(fd) => Some((fd.span, fd)),
        _ => None,
    }).chain(callbacks.iter().map(|(span, body)| (*span, body)))
        .chain(test_bodies.iter().map(|body| (body.span, body)))
        .collect();
    let runtime: Vec<_> = declarations.values().copied()
        .filter(|fd| module.runtime_sync_file == Some(fd.span.file_id))
        .chain(crate::codegen::external_registry::builtin_sig_modules().iter()
            .filter(|module| module.name == ["runtime", "sync"])
            .flat_map(|module| module.items.iter().filter_map(|item| match item {
                Item::Fn(fd) => Some(fd),
                _ => None,
            })))
        .collect();
    let operation = |type_name: &str, name: &str| runtime.iter().filter_map(|fd| {
        let receiver = fd.receiver.as_ref()?;
        (receiver.type_name == type_name && fd.name == name).then_some(fd.span)
    }).collect();
    let std_copies = declarations.values().filter_map(|fd| std_copy(module, fd)).collect();
    let std_allocations = declarations.values().filter_map(|fd| std_allocation(module, fd)).collect();
    let std_container_access = declarations.values().filter_map(|fd| {
        let path = module.stdlib_files.get(&fd.span.file_id)?;
        let receiver = fd.receiver.as_ref()?.type_name.as_str();
        let file = path.to_str()?.replace('\\', "/");
        let access = match (receiver, file.as_str(), fd.name.as_str()) {
            ("Vec", "collections/vec/core.nv", "len" | "is_empty")
            | ("Vec", "collections/vec/views.nv", "slice")
            | ("Vec", "collections/vec/iter.nv", "iter")
            | ("Vec", "collections/vec/access.nv", "first" | "last" | "get")
            | ("HashMap", "collections/hash_map/core.nv", "len")
            | ("Vec", "collections/vec/mutate.nv", "remove") => ContainerAccess::View,
            ("Vec", "collections/vec/access.nv", "contains") => ContainerAccess::VecContains,
            ("HashMap", "collections/hash_map/core.nv", "iter") => ContainerAccess::HashIter,
            // Vec mutations do not dispatch a user-supplied equality, hash,
            // or comparison routine. Argument graphs are checked below.
            ("Vec", "collections/vec/mutate.nv", "push" | "insert" | "clear") => ContainerAccess::Write,
            ("HashMap", "collections/hash_map/core.nv", "get" | "contains") => ContainerAccess::HashView,
            ("HashMap", "collections/hash_map/core.nv", "insert" | "insert_new") => ContainerAccess::HashWrite,
            _ => return None,
        };
        Some((fd.span, access))
    }).collect();
    let program = Program {
        callees, types, declarations, projections, initializers, iteration_elements, slots, slot_implementations,
        std_copies, std_allocations,
        unit_variants: &declarations_by_name.lock_unit_variants.borrow(),
        concrete_records: &declarations_by_name.lock_concrete_records.borrow(),
        std_container_access, declarations_by_name,
        with_lock: operation("Mutex", "with_lock"),
        acquire: operation("Mutex", "lock"),
        release: operation("Mutex", "unlock"),
        unlock: operation("MutexGuard", "unlock"),
        atomic_operations: runtime.iter().filter_map(|fd| {
            let receiver = fd.receiver.as_ref()?;
            (matches!(receiver.type_name.as_str(), "AtomicIntCell" | "AtomicBoolCell")
                && matches!(fd.name.as_str(), "load" | "store" | "fetch_add" | "exchange_if"))
                .then_some(fd.span)
        }).collect(),
        waits: runtime.iter().filter_map(|fd| {
            let receiver = fd.receiver.as_ref()?;
            let first = fd.params.first()?;
            (receiver.type_name == "Condvar"
                && matches!(fd.name.as_str(), "wait" | "wait_for" | "wait_until")
                && matches!(&first.ty, crate::ast::TypeRef::Named { path, .. }
                    if path.as_slice() == ["Mutex"]))
                .then_some((fd.span, fd.name == "wait_until"))
        }).collect(),
    };
    let summaries = infer(&program);
    if let Some(writers) = writers {
        writers.extend(summaries.iter().filter_map(|(span, facts)| {
            (!facts.written.is_empty()).then_some(*span)
        }));
    }
    if skip_isolation { return; }
    let declared_slots = declarations_by_name.lock_slots_requiring_body.borrow();
    let mut declarations: Vec<_> = program.declarations.values().copied().collect();
    declarations.sort_by_key(|fd| (fd.span.file_id, fd.span.start, fd.span.end));
    for fd in declarations {
        if matches!(fd.body, FnBody::External)
            && fd.params.iter().any(|param| param.isolation == ParamIsolation::Transfer)
        {
            errors.push(Diagnostic::new(
                "[E_LOCK_SLOT_UNVERIFIED] this external function has no verified ownership transfer contract",
                fd.span,
            ));
        }
        let checked = summaries.get(&fd.span).map(|_| {
            analyze_body(fd, &program, &summaries, Summary::default())
        });
        let mut implementations = slot_implementations.iter()
            .filter(|(_, methods)| methods.contains(&fd.span)).peekable();
        let implements_slot = implementations.peek().is_some();
        let requires_checked_body = implementations.any(|(slot, _)| declared_slots.contains(slot))
            || (callbacks.contains_key(&fd.span) && (fd.return_isolated
                || ParamIsolation::has_declared_contract(&ParamIsolation::for_signature(&fd.params))));
        if (requires_checked_body && checked.is_none())
            || ((implements_slot || callbacks.contains_key(&fd.span))
            && checked.as_ref().is_some_and(|body| {
                body.summary.unknown_lock_requirement
                    || body.summary.required_locks.iter().any(|lock| {
                        // A wait/release on an explicit mutex argument can
                        // be checked by the abstract call against its place.
                        !matches!(lock.root, Origin::Param(_))
                            || !(body.summary.reacquired_locks.contains(lock)
                                || body.summary.released_locks.contains(lock))
                    })
            }))
        {
            errors.push(Diagnostic::new(
                "[E_LOCK_SLOT_UNVERIFIED] this implementation requires a guard the abstract slot does not provide",
                fd.span,
            ));
        }
        if fd.return_isolated && checked.as_ref().is_none_or(|body| {
            body.summary.opaque || !body.is_disconnected(&body.summary.returned)
        }) {
            errors.push(Diagnostic::new(
                "[E_LOCK_RESULT_NOT_ISOLATED] cannot prove detached ownership of the returned mutable graph",
                fd.return_type.as_ref().map_or(fd.span, |ty| ty.span()),
            ));
        }
        if let Some(body) = &checked {
            synchronous_callbacks.extend(body.synchronous_callbacks.iter().map(|(&id, &span)| (id, span)));
            for (&call, positions) in &body.transfer_calls {
                transfer_calls.entry(call).or_default().extend(positions.iter().copied());
            }
            for span in body.guard_errors.iter().collect::<HashSet<_>>() {
                errors.push(Diagnostic::new(
                    "[E_LOCK_GUARD_REQUIRED] this access requires a live guard for the associated lock of this instance",
                    *span,
                ));
            }
            for span in body.view_errors.iter().collect::<HashSet<_>>() {
                errors.push(Diagnostic::new(
                    "[E_LOCK_VIEW_ESCAPE] a view of protected state may outlive its guard",
                    *span,
                ));
            }
            for span in body.store_errors.iter().collect::<HashSet<_>>() {
                errors.push(Diagnostic::new(
                    "[E_LOCK_INSTALL_ALIAS] cannot prove that the installed state has no accessible mutable alias",
                    *span,
                ));
            }
            for span in body.moved_errors.iter().collect::<HashSet<_>>() {
                errors.push(Diagnostic::new(
                    "[E_LOCK_TRANSFER_USE] this binding was consumed on at least one path to the use",
                    *span,
                ));
            }
            for span in &body.transfer_errors {
                errors.push(Diagnostic::new(
                    "[E_LOCK_TRANSFER_NOT_ISOLATED] cannot prove detached ownership at this transfer",
                    *span,
                ));
            }
        }
        for (index, param) in fd.params.iter().enumerate() {
            if param.isolation != ParamIsolation::Borrow {
                continue;
            }
            let origin = Origin::Param(index);
            if summaries.get(&fd.span).is_none_or(|summary| {
                summary.retained.contains(&origin) || summary.returned.contains(&origin)
            }) {
                errors.push(Diagnostic::new(
                    format!("[E_LOCK_BORROW_ESCAPE] cannot prove that borrowed parameter `{}` stays within this call", param.name),
                    param.span,
                ));
            }
        }
    }
}
