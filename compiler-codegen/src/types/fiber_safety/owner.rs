// SPDX-License-Identifier: MIT OR Apache-2.0
//! D493 data provenance. A summary is symbolic in the caller's owner and
//! arguments. In particular two calls returning the same nominal type need
//! not carry the same requirement. No TLS or address comparison is evidence.
use super::*;
use crate::ast::OwnerContract;
use crate::diag::Diagnostic;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    Current,
    Callable(Span),
    Free,
    Argument(usize),
}
type Flow = HashSet<Source>;

#[derive(Default, PartialEq, Eq)]
struct Summary {
    main_only: bool,
    launches: bool,
    result: Flow,
    // At a launch only owner-free values are eligible. A local owner-only
    // operation also accepts the current owner's values, but not opaque ones.
    crossing: HashSet<usize>,
    local: HashSet<usize>,
}

pub(super) fn marked(fd: &FnDecl) -> bool {
    fd.effects
        .iter()
        .any(|e| effect_name(e) == Some("SameThread"))
}

pub(super) fn dedicated(fd: &FnDecl) -> bool {
    matches!(fd.owner_contract, Some(OwnerContract::OsThread))
}

fn binding(f: &Frame, name: &str, pos: usize) -> Option<usize> {
    f.decls.iter().enumerate().rev().find_map(|(i, d)| {
        if d.name != name || d.span.end > pos || d.init.is_some_and(|e| pos < e.span.end) {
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
#[derive(Clone, PartialEq, Eq, Hash)]
struct Instance {
    frame: usize,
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

    fn edges(&self, cx: &JudgeCtx<'_>) -> Vec<(ExprId, Instance)> {
        let mut edges = Vec::new();
        for site in &cx.all[self.frame].sites {
            let Site::Call { call, func, .. } = site else {
                continue;
            };
            let ExprKind::Call { args, .. } = &call.kind else {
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
            edges.push((call.id, Instance { frame, bindings }));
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
            let Source::Callable(span) = flow.iter().next()? else {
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
                    return Flow::from([Source::Callable(fd.span)]);
                }
            }
        }
        match &e.kind {
            ExprKind::Ident(n) => return self.read(n, e.span.start),
            ExprKind::Call { args, .. } => {
                if let Some((fd, s)) = self.target(e) {
                    out.extend(
                        s.result
                            .iter()
                            .copied()
                            .filter(|v| !matches!(v, Source::Argument(_))),
                    );
                    for (i, arg) in args.iter().enumerate() {
                        if Self::arg_index(fd, arg, i)
                            .is_none_or(|j| s.result.contains(&Source::Argument(j)))
                        {
                            out.extend(self.flow(arg.expr()));
                        }
                    }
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
                        out.insert(Source::Free);
                    }
                    // Constructors and unresolved carriers cannot erase a dependency.
                    for a in args {
                        out.extend(self.flow(a.expr()));
                    }
                }
            }
            ExprKind::RecordLit { fields, .. } => {
                for f in fields {
                    out.extend(match &f.value {
                        Some(v) => self.flow(v),
                        None => self.read(&f.name, f.span.start),
                    });
                }
            }
            ExprKind::ClosureFull(_)
            | ExprKind::ClosureLight { .. }
            | ExprKind::Lambda { .. }
            | ExprKind::HandlerLit { .. } => {
                if let Some(c) = self.item.frame.closures.iter().find(|c| c.span == e.span) {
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
            out.insert(Source::Free);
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

    fn run(&mut self, diagnostics: &mut Vec<Diagnostic>) -> Summary {
        let mut result = Summary::default();
        result.launches = self.item.fd.is_some_and(dedicated);
        if let Some(fd) = self
            .item
            .fd
            .filter(|fd| matches!(fd.body, FnBody::External))
        {
            match &fd.owner_contract {
                Some(OwnerContract::CreateMain | OwnerContract::CreateCurrent) => {
                    result.main_only = matches!(fd.owner_contract, Some(OwnerContract::CreateMain));
                    result.result.insert(Source::Current);
                }
                Some(OwnerContract::Use(n)) => {
                    result
                        .local
                        .extend(fd.params.iter().position(|p| p.name == *n));
                }
                _ => result.main_only = marked(fd),
            }
            return result;
        }
        let f = &self.item.frame;
        loop {
            let mut changed = false;
            for (i, d) in f.decls.iter().enumerate() {
                let dep = if d.is_param {
                    Flow::from([Source::Argument(i)])
                } else if let Some(v) = d.init {
                    self.flow(v)
                } else if let Some(Src::Iter(v) | Src::Recv(v)) = d.src {
                    self.flow(v)
                } else {
                    continue;
                };
                let old = self.locals[i].len();
                self.locals[i].extend(dep);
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
            if !changed {
                break;
            }
        }
        for e in &f.returns {
            result.result.extend(self.flow(e));
        }
        let entry = self.item.fd.is_some_and(dedicated);
        let mut seen = HashSet::new();
        let mut require = |flow: Flow,
                           span: Span,
                           crossing: bool,
                           diagnostics: &mut Vec<Diagnostic>| {
            let mut bad = !crossing && flow.is_empty();
            for v in flow {
                match v {
                    Source::Argument(i) if crossing => {
                        result.crossing.insert(i);
                    }
                    Source::Argument(_) if entry => bad = true,
                    Source::Argument(i) => {
                        result.local.insert(i);
                    }
                    Source::Current => bad |= crossing,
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
        if entry {
            for value in &f.returns {
                require(self.flow(value), value.span, true, diagnostics);
            }
        }
        for value in &f.sends {
            require(self.flow(value), value.span, true, diagnostics);
        }
        for u in &f.uses {
            if u.boundary.is_some() {
                require(self.read(&u.name, u.span.start), u.span, true, diagnostics);
            }
        }
        for site in &self.item.sites {
            let active = match site {
                Site::Boundary { withs } => Some(withs),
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
                call, member, func, ..
            } = site
            else {
                continue;
            };
            let ExprKind::Call { args, .. } = &call.kind else {
                continue;
            };
            let target = self.target(call);
            if target.is_none()
                && self
                    .flow(func)
                    .iter()
                    .any(|v| matches!(v, Source::Callable(_)))
            {
                diagnostics.push(Diagnostic::new(
                    "[E_OWNER_PROOF] owner contract of indirect call is ambiguous (D493)",
                    func.span,
                ));
            }
            if let Some((fd, summary)) = target {
                if summary.main_only && !dedicated(fd) {
                    if entry {
                        diagnostics.push(Diagnostic::new(
                            "[E_OWNER_PROOF] main thread required by this call, including through wrappers (D493)", func.span));
                    } else {
                        result.main_only = true;
                    }
                }
            }
            for (i, arg) in args.iter().enumerate() {
                let mut crossing = matches!(member, Some((obj, "send" | "try_send"))
                    if self.cx.resolved_types.get(&obj.id).and_then(rt_to_typeref)
                        .as_ref().and_then(named_base).map_or(target.is_none(),is_channel_name));
                let mut local = false;
                if let Some((fd, summary)) = target {
                    let idx = Self::arg_index(fd, arg, i);
                    crossing |= fd.blocking_attr
                        || dedicated(fd)
                        || idx.map_or(!summary.crossing.is_empty(), |j| {
                            summary.crossing.contains(&j)
                        });
                    local = idx.map_or(!summary.local.is_empty(), |j| summary.local.contains(&j));
                }
                if crossing {
                    require(self.flow(arg.expr()), arg.expr().span, true, diagnostics);
                }
                if local {
                    require(self.flow(arg.expr()), arg.expr().span, false, diagnostics);
                }
            }
        }
        result
    }
}

pub(super) fn check(cx: &JudgeCtx<'_>, errors: &mut Vec<Diagnostic>) -> HashSet<ExprId> {
    if cx.affine.is_empty() && !cx.by_span.values().any(|fd| dedicated(fd)) {
        return HashSet::new();
    }
    let mut instances: Vec<_> = (0..cx.all.len())
        .map(|frame| Instance {
            frame,
            bindings: vec![],
        })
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
        let summary = pass.run(&mut reports[i]);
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
    edges
        .iter()
        .flat_map(|m| m.iter())
        .filter_map(|(id, i)| summaries[*i].launches.then_some(*id))
        .collect()
}
