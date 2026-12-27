// SPDX-License-Identifier: MIT OR Apache-2.0
//! D493 data provenance. A summary is symbolic in the caller's owner and
//! arguments. In particular two calls returning the same nominal type need
//! not carry the same requirement. No TLS or address comparison is evidence.
use super::*;
use crate::ast::OwnerContract;
use crate::diag::Diagnostic;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Input {
    Receiver,
    Param(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Variant {
    Snapshot,
    Ok,
    Err,
}

impl Variant {
    fn named(name: &str) -> Option<Self> {
        match name {
            "Ok" => Some(Self::Ok),
            "Err" => Some(Self::Err),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    // The instance itself is bound. A primitive field may be free, but a
    // trusted opaque handle stored in the same field remains Current.
    Instance,
    Current,
    Callable(Span),
    Free,
    Argument(Input, Option<Variant>),
}
// Keep the outer Result discriminant separate from a projection on an
// input. A wrapper can return Ok(x) where x came from its argument's Err.
// Unknown alternatives participate in both arms. Bound the domain even
// for recursive wrappers by retaining only the outermost projection.
type Flow = HashSet<(Source, Option<Variant>)>;

fn project(flow: Flow, variant: Option<Variant>) -> Flow {
    let Some(want) = variant else { return flow };
    if want == Variant::Snapshot {
        return flow.into_iter().map(|(source, _)| (match source {
            Source::Instance => Source::Free,
            Source::Argument(input, None) => Source::Argument(input, Some(want)),
            other => other,
        }, None)).collect();
    }
    flow.into_iter()
        .filter_map(|(source, tag)| match (source, tag) {
            (_, Some(actual)) if actual != want => None,
            (Source::Argument(input, None), None) => {
                Some((Source::Argument(input, Some(want)), None))
            }
            _ => Some((source, None)),
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Payload {
    Typed(ExprId),
    // D489: a bare integer takes its contextual type. Its default
    // resolved type must not hide an untrusted alternative from a handler.
    IntegerLiteral,
}

#[derive(Default, PartialEq, Eq)]
struct Summary {
    main_only: bool,
    launches: bool,
    // D493 §3: this instance calls something that requires `SameThread`,
    // a callable parameter included, judged by its actual value here.
    same_thread: bool,
    result: Flow,
    // Preserve the throwing expression identity for typed D65 dispatch.
    // The normal return and each exceptional exit have independent origins.
    failures: HashMap<Payload, Flow>,
    // At a launch only owner-free values are eligible. A local owner-only
    // operation also accepts the current owner's values, but not opaque ones.
    crossing: HashSet<(Input, Option<Variant>)>,
    local: HashSet<(Input, Option<Variant>)>,
}

pub(super) fn marked(fd: &FnDecl) -> bool {
    fd.effects
        .iter()
        .any(|e| matches!(effect_name(e), Some("SameThread" | "MainThread")))
}

pub(super) fn main_thread(fd: &FnDecl) -> bool {
    fd.effects.iter().any(|e| effect_name(e) == Some("MainThread"))
}

pub(super) fn dedicated(fd: &FnDecl) -> bool {
    matches!(fd.owner_contract, Some(OwnerContract::OsThread))
}

pub(super) struct Catch<'a> {
    body: Span,
    payload: Option<&'a TypeRef>,
    slot: Option<usize>,
}

// The handler is outside its own protected body. A rethrow therefore
// resolves to the next enclosing handler, just as in D65.
pub(super) fn note_catch<'a>(
    f: &mut Frame<'a>,
    b: &'a crate::ast::WithBinding,
    body: Span,
    depth: usize,
) {
    let TypeRef::Named { generics, .. } = peel_ty(&b.effect) else {
        return;
    };
    let param = match &b.handler.kind {
        ExprKind::ClosureLight { params, .. } => params.first().map(|p| (&p.name, p.span)),
        ExprKind::Lambda { params, .. } => params.first().map(|p| (&p.name, p.span)),
        ExprKind::ClosureFull(sb) => sb.params.first().map(|p| (&p.name, p.span)),
        _ => None,
    };
    let slot = param.map(|(name, span)| {
        let i = f.decls.len();
        f.scopes.push(b.handler.span);
        f.decls.push(Decl {
            name: name.clone(),
            span,
            mutable: false,
            is_param: false,
            ty: generics.first().cloned(),
            init: None,
            src: None,
            depth: depth + 1,
            proj: Vec::new(),
        });
        i
    });
    f.fail_handlers.push(Catch {
        body,
        payload: generics.first(),
        slot,
    });
}

pub(super) fn binding(f: &Frame, name: &str, pos: usize) -> Option<usize> {
    f.decls.iter().enumerate().rev().find_map(|(i, d)| {
        if d.name != name || d.span.end > pos || d.init.is_some_and(|e| pos < e.span.end) {
            return None;
        }
        if matches!(d.src, Some(Src::Recv(v)) if pos < v.span.end) {
            return None;
        }
        if !d.is_param
            && f.scopes
                .iter()
                .any(|b| b.start <= d.span.start && d.span.end <= b.end && pos >= b.end)
        {
            return None;
        }
        Some(i)
    })
}

// Build separate call edges for invoke(create, ...) and invoke(use, ...).
// Specializations contain only resolved declaration identities. Recursive
// calls therefore revisit finite keys instead of expanding a call stack.
/// Only sites marked in some instance need a caller-specific lookup.
#[derive(Default)]
pub(super) struct CallMarks(HashMap<ExprId, HashSet<Instance>>, HashSet<(ExprId, Instance)>);

impl CallMarks {
    pub(super) fn pinned(&self, site: ExprId, caller: &Instance) -> bool {
        self.1.contains(&(site, caller.clone()))
    }

    pub(super) fn requires_owner(&self, site: &ExprId, caller: &Instance) -> bool {
        self.0.get(site).is_some_and(|clean| !clean.contains(caller))
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Instance {
    pub(super) frame: usize,
    bindings: Vec<(usize, Span)>,
}

impl Instance {
    fn callable<'a>(&self, cx: &'a JudgeCtx<'a>, mut e: &'a Expr) -> Option<&'a FnDecl> {
        let f = &cx.all[self.frame].frame;
        loop {
            if !matches!(
                e.kind,
                ExprKind::Ident(_) | ExprKind::Member { .. } | ExprKind::Path(_)
            ) {
                return None;
            }
            if let Some(fd) = cx.resolved.get(&e.id).and_then(|k| cx.by_span.get(k)) {
                return Some(fd);
            }
            let ExprKind::Ident(n) = &e.kind else {
                return None;
            };
            if let Some(i) = binding(f, n, e.span.start) {
                let d = &f.decls[i];
                if d.is_param {
                    let key = self.bindings.iter().find(|(j, _)| *j == i)?.1;
                    return cx.by_span.get(&key).copied();
                }
                if d.mutable {
                    return None;
                }
                e = d.init?;
            } else {
                let mut candidates = cx
                    .fn_decls
                    .get(n)?
                    .iter()
                    .copied()
                    .filter(|fd| fd.receiver.is_none());
                let fd = candidates.next()?;
                return candidates.next().is_none().then_some(fd);
            }
        }
    }

    pub(super) fn unbound(frame: usize) -> Self {
        Self { frame, bindings: vec![] }
    }

    /// The graph and the return-value judge must agree on the same
    /// ordered bindings, including aliases and skipped defaults.
    pub(super) fn for_call<'a>(
        &self, cx: &'a JudgeCtx<'a>, frame: usize, fd: &'a FnDecl,
        args: &'a [crate::ast::CallArg], trailing: bool,
    ) -> Self {
        let mut bindings = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            let Some(j) = Pass::arg_index(fd, arg, i) else {
                continue;
            };
            if !fd
                .params
                .get(j)
                .is_some_and(|p| matches!(peel_ty(&p.ty), TypeRef::Func { .. }))
            {
                continue;
            }
            if let Some(actual) = self.callable(cx, arg.expr()) {
                bindings.push((j, actual.span));
            }
        }
        // Omitted callbacks execute at this call. Resolve their names
        // in the callee's frame, with earlier supplied parameters bound.
        let mut target = Instance { frame, bindings };
        for (i, p, value) in Judge::default_args(fd, args, trailing) {
            if matches!(peel_ty(&p.ty), TypeRef::Func { .. }) {
                if let Some(actual) = target.callable(cx, value) {
                    target.bindings.push((i, actual.span));
                }
            }
        }
        target
    }

    fn edges(&self, cx: &JudgeCtx<'_>) -> Vec<(ExprId, Instance)> {
        let mut edges = Vec::new();
        for site in &cx.all[self.frame].sites {
            let Site::Call { call, func, .. } = site else {
                continue;
            };
            let ExprKind::Call { args, trailing, .. } = &call.kind else {
                continue;
            };
            let Some(fd) = cx
                .resolved
                .get(&call.id)
                .and_then(|k| cx.by_span.get(k))
                .copied()
                .or_else(|| self.callable(cx, func))
            else {
                continue;
            };
            let Some(&frame) = cx.frame_of.get(&(std::ptr::from_ref(fd) as usize)) else {
                continue;
            };
            let target = self.for_call(cx, frame, fd, args, trailing.is_some());
            edges.push((call.id, target));
        }
        edges
    }
}

struct Pass<'a> {
    edges: &'a HashMap<ExprId, usize>,
    instances: &'a [Instance],
    cx: &'a JudgeCtx<'a>,
    item: &'a Collected<'a>,
    summaries: &'a [Summary],
    locals: Vec<Flow>,
    instance: &'a Instance,
    indirect: std::cell::RefCell<HashSet<usize>>,
}

impl Pass<'_> {
    fn read(&self, name: &str, pos: usize) -> Flow {
        binding(&self.item.frame, name, pos)
            .map(|i| self.locals[i].clone())
            .unwrap_or_default()
    }

    fn target(&self, e: &Expr) -> Option<(&FnDecl, &Summary)> {
        let i = if let Some(i) = self.edges.get(&e.id) {
            *i
        } else {
            // A handler stored in a record, a mutable binding or a factory
            // result can become known only after local propagation.
            let ExprKind::Call { func, .. } = &e.kind else {
                return None;
            };
            let flow = self.flow(func);
            if flow.len() != 1 {
                return None;
            }
            let (Source::Callable(span), _) = flow.iter().next()? else {
                return None;
            };
            let fd = *self.cx.by_span.get(span)?;
            let index = *self.cx.frame_of.get(&(std::ptr::from_ref(fd) as usize))?;
            self.indirect.borrow_mut().insert(index);
            index
        };
        let fd = self.cx.all[self.instances[i].frame].fd?;
        Some((fd, &self.summaries[i]))
    }

    fn arg_index(fd: &FnDecl, arg: &CallArg, i: usize) -> Option<usize> {
        match arg.arg_name() {
            Some(n) => fd.params.iter().position(|p| p.name == n),
            None if !arg.is_spread() => Some(i),
            _ => None,
        }
    }

    fn actuals<'b>(
        fd: &'b FnDecl,
        func: &'b Expr,
        args: &'b [CallArg],
    ) -> impl Iterator<Item = (Option<Input>, &'b Expr)> + 'b {
        let receiver = match &func.kind {
            ExprKind::Member { obj, .. }
                if fd
                    .receiver
                    .as_ref()
                    .is_some_and(|r| r.kind == crate::ast::ReceiverKind::Instance) =>
            {
                Some((Some(Input::Receiver), obj.as_ref()))
            }
            _ => None,
        };
        let params = args
            .iter()
            .enumerate()
            .map(move |(i, a)| (Self::arg_index(fd, a, i).map(Input::Param), a.expr()));
        receiver.into_iter().chain(params)
    }

    fn instantiate(&self, flow: &Flow, fd: &FnDecl, func: &Expr, args: &[CallArg]) -> Flow {
        let mut out = Flow::new();
        for &(source, tag) in flow {
            let Source::Argument(input, projection) = source else {
                out.insert((source, tag));
                continue;
            };
            for (slot, actual) in Self::actuals(fd, func, args) {
                if slot.is_none_or(|slot| slot == input) {
                    out.extend(
                        project(self.flow(actual), projection)
                            .into_iter()
                            .map(|(src, inner)| (src, tag.or(inner))),
                    );
                }
            }
        }
        out
    }

    // Route exceptional exits through the same local fixed point as
    // assignments. No call-stack expansion, including for recursive relays.
    fn failures(&self) -> Vec<(Payload, Span, Flow)> {
        let mut exits = Vec::new();
        for value in &self.item.frame.throws {
            let payload = if super::super::TypeCheckCtx::bare_int_literal_value(value).is_some() {
                Payload::IntegerLiteral
            } else {
                Payload::Typed(value.id)
            };
            exits.push((payload, value.span, self.flow(value)));
        }
        for site in &self.item.sites {
            let Site::Call { call, func, .. } = site else {
                continue;
            };
            let ExprKind::Call { args, .. } = &call.kind else {
                continue;
            };
            let Some((fd, summary)) = self.target(call) else {
                continue;
            };
            for (&origin, flow) in &summary.failures {
                exits.push((origin, call.span, self.instantiate(flow, fd, func, args)));
            }
        }
        exits
    }

    fn tail(&self, b: &Block) -> Flow {
        b.trailing
            .as_ref()
            .map(|x| self.flow(x))
            .unwrap_or_default()
    }

    fn flow(&self, e: &Expr) -> Flow {
        let mut out = Flow::new();
        if matches!(
            e.kind,
            ExprKind::Ident(_) | ExprKind::Path(_) | ExprKind::Member { .. }
        ) {
            if let Some(fd) = self.instance.callable(self.cx, e) {
                if self.cx.affine.contains(&fd.span) {
                    return Flow::from([(Source::Callable(fd.span), None)]);
                }
            }
        }
        match &e.kind {
            ExprKind::Ident(n) => return self.read(n, e.span.start),
            ExprKind::SelfAccess => {
                return Flow::from([(Source::Argument(Input::Receiver, None), None)])
            }
            ExprKind::Call { func, args, .. } => {
                if let Some((fd, s)) = self.target(e) {
                    out = self.instantiate(&s.result, fd, func, args);
                } else {
                    // An opaque function cannot certify the identity of its
                    // result, even if a proven handle was passed into it.
                    if self
                        .cx
                        .resolved
                        .get(&e.id)
                        .and_then(|k| self.cx.by_span.get(k))
                        .is_some_and(|fd| fd.is_external)
                    {
                        out.insert((Source::Free, None));
                    }
                    // Constructors and unresolved carriers cannot erase a dependency.
                    let tag = match &func.kind {
                        ExprKind::Ident(name) if args.len() == 1 => Variant::named(name),
                        _ => None,
                    };
                    for a in args {
                        out.extend(self.flow(a.expr()).into_iter().map(|(src, _)| (src, tag)));
                    }
                }
            }
            ExprKind::RecordLit { type_name, fields, .. } => {
                let bound = type_name.as_ref().and_then(|path| path.last())
                    .and_then(|name| self.cx.type_decls.get(name))
                    .is_some_and(|td| thread_type(td).is_some())
                    || resolved_type_named_ref(self.cx.resolved_types.get(&e.id))
                        .is_some_and(|ty| thread_policy(&ty, self.cx.type_decls).is_some());
                if bound {
                    out.insert((Source::Instance, None));
                }
                for f in fields {
                    let field = match &f.value {
                        Some(v) => self.flow(v),
                        None => self.read(&f.name, f.span.start),
                    };
                    // A typed constructor supplies its own owner. Ordinary data
                    // fields do not provide alternative origins for the record.
                    // Keep dependencies on other resources and parameters.
                    out.extend(field.into_iter().filter(|(src, _)| {
                        !bound || !matches!(src, Source::Free)
                    }));
                }
            }
            ExprKind::ClosureFull(_)
            | ExprKind::ClosureLight { .. }
            | ExprKind::Lambda { .. }
            | ExprKind::HandlerLit { .. } => {
                if let Some(c) = self.item.frame.closures.iter().find(|c| c.span == e.span) {
                    if self
                        .item
                        .frame
                        .receiver_uses
                        .iter()
                        .any(|(span, _)| e.span.start <= span.start && span.end <= e.span.end)
                    {
                        out.insert((Source::Argument(Input::Receiver, None), None));
                    }
                    for n in &c.free {
                        out.extend(self.read(n, e.span.start));
                    }
                }
            }
            ExprKind::Block(b) | ExprKind::Supervised { body: b, .. } => return self.tail(b),
            ExprKind::If { then, else_, .. } | ExprKind::IfLet { then, else_, .. } => {
                out.extend(self.tail(then));
                match else_ {
                    Some(ElseBranch::Block(b)) => out.extend(self.tail(b)),
                    Some(ElseBranch::If(x)) => out.extend(self.flow(x)),
                    None => {}
                }
            }
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    out.extend(match &arm.body {
                        MatchArmBody::Block(b) => self.tail(b),
                        MatchArmBody::Expr(x) => self.flow(x),
                    });
                }
            }
            ExprKind::ArrayLit(xs) => {
                for x in xs {
                    let (ArrayElem::Item(v) | ArrayElem::Spread(v)) = x;
                    out.extend(self.flow(v));
                }
            }
            ExprKind::TupleLit(xs) => {
                for x in xs {
                    out.extend(self.flow(x));
                }
            }
            ExprKind::MapLit { elems, .. } => {
                for x in elems {
                    match x {
                        MapElem::Pair(k, v) => {
                            out.extend(self.flow(k));
                            out.extend(self.flow(v));
                        }
                        MapElem::Spread(v) => out.extend(self.flow(v)),
                    }
                }
            }
            ExprKind::Coalesce(x, y) => {
                out.extend(self.flow(x));
                out.extend(self.flow(y));
            }
            ExprKind::Member { obj: x, .. } if self.cx.resolved_types.get(&e.id)
                .and_then(rt_to_typeref).as_ref().and_then(named_base)
                .is_some_and(is_primitive_name) =>
                return project(self.flow(x), Some(Variant::Snapshot)),
            ExprKind::Member { obj: x, .. }
            | ExprKind::Index { obj: x, .. }
            | ExprKind::Unary {
                op: crate::ast::UnOp::AddrOf | crate::ast::UnOp::RawAddrOf | crate::ast::UnOp::Deref,
                operand: x,
            }
            | ExprKind::RefArg(x)
            | ExprKind::As(x, _)
            | ExprKind::Try(x)
            | ExprKind::Bang(x) => return self.flow(x),
            _ => {}
        }
        if out.is_empty() {
            out.insert((Source::Free, None));
        }
        out
    }

    fn store(&mut self, obj: &Expr, value: &Expr) -> bool {
        let mut base = obj;
        while let ExprKind::Member { obj, .. } | ExprKind::Index { obj, .. } = &base.kind {
            base = obj;
        }
        let ExprKind::Ident(n) = &base.kind else {
            return false;
        };
        let Some(i) = binding(&self.item.frame, n, base.span.start) else {
            return false;
        };
        let flow = self.flow(value);
        let before = self.locals[i].len();
        self.locals[i].extend(flow);
        before != self.locals[i].len()
    }

    /// D493 §3: is the call made where the fn itself executes — in its own
    /// body, or in a closure its body runs (called where created, or by its
    /// bound name in the same body)? A closure the fn only creates (returns,
    /// stores, hands on) is a value of its own: its calls give the fn nothing
    /// and are judged where the value is read.
    fn reaches_here(&self, site: &Site<'_>) -> bool {
        let Site::Call { func, bd, .. } = site else { return false };
        if bd.is_some() {
            return false;
        }
        let f = &self.item.frame;
        let Some(c) = f.closures.iter().rev().find(|c| c.span.start <= func.span.start && func.span.end <= c.span.end)
        else {
            return true;
        };
        if c.immediate {
            return true;
        }
        // The binding is not visible in its own initializer. Identify it
        // by the declaration we recorded, then resolve uses after its end.
        let Some(name) = c.bound_name.as_deref() else { return false };
        let Some(d) = f.decls.iter().position(|d| d.name == name && Some(d.span) == c.bound)
        else { return false };
        f.uses.iter().any(|u| {
            &u.name == name
                && u.span.start >= c.span.end
                && binding(f, name, u.span.start) == Some(d)
                && u.depth == f.decls[d].depth
                && matches!(u.role, Role::Call)
        })
    }

    fn run(&mut self, diagnostics: &mut Vec<Diagnostic>, pinned: &mut HashSet<ExprId>) -> Summary {
        let mut result = Summary::default();
        result.launches = self.item.fd.is_some_and(dedicated);
        if let Some(fd) = self
            .item
            .fd
            .filter(|fd| matches!(fd.body, FnBody::External))
        {
            result.same_thread = marked(fd);
            if let Some(main) = fd.return_type.as_ref().and_then(|ty| thread_policy(ty, self.cx.type_decls)) {
                result.result.insert((Source::Current, None));
                result.main_only = main;
            }
            for (i, param) in fd.params.iter().enumerate() {
                if let Some(main) = thread_policy(&param.ty, self.cx.type_decls) {
                    result.local.insert((Input::Param(i), None));
                    result.main_only |= main;
                }
            }
            match &fd.owner_contract {
                Some(OwnerContract::CreateMain | OwnerContract::CreateCurrent) => {
                    result.main_only = matches!(fd.owner_contract, Some(OwnerContract::CreateMain));
                    result.result.insert((Source::Current, None));
                }
                Some(OwnerContract::Use(n)) => {
                    result.local.extend(
                        fd.params
                            .iter()
                            .position(|p| p.name == *n)
                            .map(|i| (Input::Param(i), None)),
                    );
                }
                _ => result.main_only |= main_thread(fd) || (marked(fd) && result.local.is_empty() && result.result.is_empty()),
            }
            return result;
        }
        let f = &self.item.frame;
        let entry = self.item.fd.is_some_and(dedicated);
        result.same_thread = self.item.fd.is_some_and(marked);
        result.main_only = self.item.fd.is_some_and(main_thread);
        let mut transfers = Vec::new();
        loop {
            let mut changed = false;
            for (i, d) in f.decls.iter().enumerate() {
                let dep = if d.is_param {
                    Flow::from([(Source::Argument(Input::Param(i), None), None)])
                } else if let Some(v) = d.init {
                    self.flow(v)
                } else if let Some(Src::Iter(v) | Src::Recv(v)) = d.src {
                    self.flow(v)
                } else {
                    continue;
                };
                let old = self.locals[i].len();
                let variant = match d.proj.first() {
                    Some(Proj::Payload(name, 0)) => Variant::named(name),
                    _ => None,
                };
                self.locals[i].extend(project(dep, variant));
                changed |= self.locals[i].len() != old;
            }
            for s in &self.item.sites {
                match s {
                    Site::LocalAssign { target: obj, value }
                    | Site::FieldAssign { obj, value, .. } => changed |= self.store(obj, value),
                    Site::Call {
                        member: Some((obj, "push" | "append" | "insert")),
                        args,
                        ..
                    } => {
                        for v in args {
                            changed |= self.store(obj, v);
                        }
                    }
                    _ => {}
                }
            }
            for (origin, site, flow) in self.failures() {
                let encloses = |s: Span| s.start <= site.start && site.end <= s.end;
                let boundary = f.boundaries.iter().rev().find(|s| encloses(**s));
                let handler = f.fail_handlers.iter().rev().find(|h| {
                    encloses(h.body)
                        && boundary.is_none_or(|b| b.start <= h.body.start)
                        && h.payload.is_none_or(|ty| {
                            let expected = super::super::ResolvedType::from_type_ref(ty);
                            match origin {
                                Payload::Typed(id) => {
                                    self.cx.resolved_types.get(&id) == Some(&expected)
                                }
                                Payload::IntegerLiteral => expected.int_width_sign().is_some(),
                            }
                        })
                });
                if let Some(slot) = handler.and_then(|h| h.slot) {
                    let before = self.locals[slot].len();
                    self.locals[slot].extend(flow);
                    changed |= before != self.locals[slot].len();
                } else if entry || boundary.is_some() {
                    transfers.push((site, flow));
                } else {
                    result.failures.entry(origin).or_default().extend(flow);
                }
            }
            if !changed {
                break;
            }
            transfers.clear();
            result.failures.clear();
        }
        for e in &f.returns {
            result.result.extend(self.flow(e));
        }
        let mut seen = HashSet::new();
        let mut require = |flow: Flow,
                           span: Span,
                           crossing: bool,
                           diagnostics: &mut Vec<Diagnostic>| {
            let mut bad = !crossing && flow.is_empty();
            for (v, _) in flow {
                match v {
                    Source::Argument(i, tag) if crossing => {
                        result.crossing.insert((i, tag));
                    }
                    Source::Argument(..) if entry => bad = true,
                    Source::Argument(i, tag) => {
                        result.local.insert((i, tag));
                    }
                    Source::Current | Source::Instance => bad |= crossing,
                    Source::Callable(_) => bad = true,
                    Source::Free => bad |= !crossing,
                }
            }
            if bad && seen.insert(span) {
                let reason = if crossing {
                    "[E_OWNER_PROOF] transfer across owners requires unbound data (D441)"
                } else {
                    "[E_OWNER_PROOF] owner of this argument is not proven by a trusted creation contract (D493)"
                };
                diagnostics.push(Diagnostic::new(reason, span));
            }
        };
        for (site, flow) in transfers {
            require(flow, site, true, diagnostics);
        }
        if entry {
            for value in &f.returns {
                require(self.flow(value), value.span, true, diagnostics);
            }
        }
        for &(span, boundary) in &f.receiver_uses {
            if boundary {
                require(
                    Flow::from([(Source::Argument(Input::Receiver, None), None)]),
                    span,
                    true,
                    diagnostics,
                );
            }
        }
        for value in &f.sends {
            require(self.flow(value), value.span, true, diagnostics);
        }
        for u in &f.uses {
            if u.boundary.is_some() {
                // Walk every launch between the binding and this use. A nested
                // same-owner launch cannot repair an earlier transfer.
                let declaration = binding(f, &u.name, u.span.start).map(|i| f.decls[i].span.start);
                if f.boundaries.iter().filter(|b| b.start <= u.span.start && u.span.end <= b.end)
                    .all(|b| declaration.is_some_and(|pos| b.start <= pos)
                        || f.same_owner_edges.contains(b)) { continue; }
                require(self.read(&u.name, u.span.start), u.span, true, diagnostics);
            }
        }
        for site in &self.item.sites {
            let active = match site {
                Site::Boundary { withs, .. } => Some(withs),
                Site::Call { call, withs, .. }
                    if self.target(call).is_some_and(|(_, s)| s.launches) =>
                {
                    result.launches = true;
                    Some(withs)
                }
                _ => None,
            };
            if let Some(active) = active.filter(|v| !v.is_empty()) {
                for candidate in &self.item.sites {
                    if let Site::Handler { handler, with } = candidate {
                        if active.contains(with) {
                            require(self.flow(handler), handler.span, true, diagnostics);
                        }
                    }
                }
            }
            let Site::Call {
                call, member, func, bd, ..
            } = site
            else {
                continue;
            };
            let ExprKind::Call { args, .. } = &call.kind else {
                continue;
            };
            if self.reaches_here(site) {
                if let Some(requirements) = self.cx.operation_markers.get(&call.span) {
                    use super::super::operation_requirements::Effect;
                    let main = requirements.contains(Effect::MainThread);
                    let same = main || requirements.contains(Effect::SameThread);
                    if let Some(fd) = self.item.fd {
                        let main_owner = !entry && !fd.blocking_attr
                            && (main_thread(fd) || (fd.name == "main" && fd.receiver.is_none()));
                        let stable_owner = !fd.blocking_attr && (main_owner || entry || marked(fd));
                        if main && !main_owner {
                            diagnostics.push(Diagnostic::new(
                                "[E_MAIN_THREAD_REQUIRED] the selected handler operation requires MainThread (D493)",
                                func.span,
                            ));
                        } else if same && !stable_owner {
                            diagnostics.push(Diagnostic::new(
                                "[E_OWNER_PROOF] the selected handler operation requires SameThread (D493)",
                                func.span,
                            ));
                        }
                    }
                    result.same_thread |= same && !entry;
                    result.main_only |= main && !entry;
                }
            }
            let target = self.target(call);
            if target.is_none()
                && self
                    .flow(func)
                    .iter()
                    .any(|(v, _)| matches!(v, Source::Callable(_)))
            {
                diagnostics.push(Diagnostic::new(
                    "[E_OWNER_PROOF] owner contract of indirect call is ambiguous (D493)",
                    func.span,
                ));
            }
            if let Some((fd, summary)) = target {
                // Only a live typed resource constructed on this execution
                // path proves stability. Scalars, unknown inputs and mixed
                // alternatives cannot discharge the requirement. Transfers
                // across a task boundary are still checked independently.
                if matches!(bd, Some("spawn" | "detach")) && !summary.main_only
                    && !dedicated(fd) && !fd.blocking_attr
                    && Self::actuals(fd, func, args).any(|(_, actual)| {
                        let ty = resolved_type_named_ref(self.cx.resolved_types.get(&actual.id));
                        if ty.as_ref().and_then(|t| thread_policy(t, self.cx.type_decls)) != Some(false) {
                            return false;
                        }
                        let flow = self.flow(actual);
                        !flow.is_empty() && flow.iter().all(|(s, _)| matches!(s, Source::Instance))
                    })
                {
                    pinned.insert(call.id);
                }
                if summary.main_only && !dedicated(fd)
                    && matches!(bd, Some("#thread(new)" | "#thread(same)")) {
                    diagnostics.push(Diagnostic::new(
                        "[E_OWNER_PROOF] main thread required by this call, including through wrappers (D493)", func.span));
                }
                if summary.same_thread && !dedicated(fd) && self.reaches_here(site) {
                    result.same_thread = true;
                    // Only a direct named call imposes a spelling at this
                    // declaration. Callback requirements stay per instance.
                    if !entry && !main_thread(fd) && marked(fd)
                        && self.cx.resolved.get(&call.id) == Some(&fd.span)
                        && self.item.fd.is_some_and(|caller|
                            !(caller.name == "main" && caller.receiver.is_none()) && !marked(caller)) {
                        diagnostics.push(Diagnostic::new(
                            "[E_OWNER_PROOF] declare SameThread on this caller or provide a stable owner (D493)",
                            func.span));
                    }
                }
                if summary.main_only && !dedicated(fd) && self.reaches_here(site) {
                    if !entry && main_thread(fd) && self.cx.resolved.get(&call.id) == Some(&fd.span)
                        && self.item.fd.is_some_and(|caller|
                        !(caller.name == "main" && caller.receiver.is_none()) && !main_thread(caller)) {
                        diagnostics.push(Diagnostic::new(
                            "[E_MAIN_THREAD_REQUIRED] declare MainThread on this caller or place the task on the main thread (D493)",
                            func.span));
                    }
                    if entry {
                        diagnostics.push(Diagnostic::new(
                            "[E_OWNER_PROOF] main thread required by this call, including through wrappers (D493)", func.span));
                    } else {
                        result.main_only = true;
                    }
                }
            }
            if matches!(member, Some((obj, "send" | "try_send"))
                if self.cx.resolved_types.get(&obj.id).and_then(rt_to_typeref)
                    .as_ref().and_then(named_base).map_or(target.is_none(),is_channel_name))
            {
                for arg in args {
                    require(self.flow(arg.expr()), arg.expr().span, true, diagnostics);
                }
            }
            if let Some((fd, summary)) = target {
                for (slot, actual) in Self::actuals(fd, func, args) {
                    if fd.blocking_attr || dedicated(fd) {
                        require(self.flow(actual), actual.span, true, diagnostics);
                    }
                    for (crossing, requirements) in
                        [(true, &summary.crossing), (false, &summary.local)]
                    {
                        for &(input, projection) in requirements {
                            if slot.is_none_or(|s| s == input) {
                                require(
                                    project(self.flow(actual), projection),
                                    actual.span,
                                    crossing,
                                    diagnostics,
                                );
                            }
                        }
                    }
                }
            }
        }
        result
    }
}

/// Returns the calls that launch a fiber and, separately, the calls whose
/// target instance requires `SameThread` (D493 §3: the requirement of a
/// callable parameter follows its actual value, so it is a property of the
/// call, never of the callee's declaration).
/// `(launches, same_thread calls, same_thread declarations)`.
pub(super) fn check(
    cx: &JudgeCtx<'_>,
    errors: &mut Vec<Diagnostic>,
) -> (HashSet<ExprId>, CallMarks, HashSet<Span>) {
    if cx.affine.is_empty() && !cx.by_span.values().any(|fd| dedicated(fd))
        && !cx.type_decls.values().any(|td| thread_type(td).is_some()) {
        return (HashSet::new(), CallMarks::default(), HashSet::new());
    }
    let mut instances: Vec<_> = (0..cx.all.len())
        .map(Instance::unbound)
        .collect();
    let mut index: HashMap<_, _> = instances
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect();
    let mut edges = Vec::new();
    let mut callers = vec![Vec::new(); instances.len()];
    while edges.len() < instances.len() {
        let i = edges.len();
        let mut map = HashMap::new();
        for (expr, key) in instances[i].edges(cx) {
            let callee = *index.entry(key.clone()).or_insert_with(|| {
                instances.push(key);
                callers.push(Vec::new());
                instances.len() - 1
            });
            callers[callee].push(i);
            map.insert(expr, callee);
        }
        edges.push(map);
    }
    let n = instances.len();
    let mut summaries: Vec<_> = (0..n).map(|_| Summary::default()).collect();
    let mut queue: VecDeque<_> = (0..n).collect();
    let mut scheduled = vec![true; n];
    let mut pinned = vec![HashSet::new(); n];
    let mut reports = vec![Vec::new(); n];
    while let Some(i) = queue.pop_front() {
        scheduled[i] = false;
        reports[i].clear();
        let item = &cx.all[instances[i].frame];
        let mut pass = Pass {
            edges: &edges[i],
            instances: &instances,
            instance: &instances[i],
            indirect: Default::default(),
            cx,
            item,
            summaries: &summaries,
            locals: vec![Flow::new(); item.frame.decls.len()],
        };
        pinned[i].clear();
        let summary = pass.run(&mut reports[i], &mut pinned[i]);
        for target in pass.indirect.into_inner() {
            if !callers[target].contains(&i) {
                callers[target].push(i);
            }
        }
        if summary != summaries[i] {
            summaries[i] = summary;
            for &j in &callers[i] {
                if !scheduled[j] {
                    queue.push_back(j);
                    scheduled[j] = true;
                }
            }
        }
    }
    let mut seen = HashSet::new();
    errors.extend(
        reports
            .into_iter()
            .flatten()
            .filter(|d| seen.insert(d.span)),
    );
    let launches = edges
        .iter()
        .flat_map(|m| m.iter())
        .filter_map(|(id, i)| summaries[*i].launches.then_some(*id))
        .collect();
    // A dedicated entry runs its calls on the thread it owns.
    let marked: HashSet<_> = edges
        .iter()
        .flat_map(|m| m.iter())
        .filter(|&(_, i)| {
            summaries[*i].same_thread
                && cx.all[instances[*i].frame].fd.is_some_and(|fd| !dedicated(fd))
        })
        .map(|(id, _)| *id)
        .collect();
    // Only a known edge of the current caller is positive evidence.
    // Unbound or absent cases keep the conservative declaration result.
    let mut same_thread = CallMarks::default();
    for (caller, sites) in instances.iter().zip(pinned) {
        same_thread.1.extend(sites.into_iter().map(|id| (id, caller.clone())));
    }
    for id in marked {
        same_thread.0.insert(id, HashSet::new());
    }
    for (caller, calls) in instances.iter().zip(&edges) {
        if caller.bindings.is_empty() { continue; }
        for (id, &target) in calls {
            if let Some(clean) = same_thread.0.get_mut(id) {
                if !summaries[target].same_thread {
                    clean.insert(caller.clone());
                }
            }
        }
    }
    // A declaration carries the requirement as a VALUE only when no actual is
    // needed to get it: the instance with no binding. `relay(clean)` is a call
    // and is judged as one; the fn `relay` itself stays clean.
    let decls = instances
        .iter()
        .zip(&summaries)
        .filter(|(k, s)| {
            k.bindings.is_empty()
                && s.same_thread
                && cx.all[k.frame].fd.is_some_and(|fd| !dedicated(fd))
        })
        .filter_map(|(k, _)| cx.all[k.frame].fd.map(|fd| fd.span))
        .collect();
    (launches, same_thread, decls)
}
