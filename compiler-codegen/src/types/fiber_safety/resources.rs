// SPDX-License-Identifier: MIT OR Apache-2.0
//! D493. Track resource identity separately from effect rows. Calls substitute
//! actual origins into symbolic summaries, including unmarked forwarding bodies.
use super::*;
use crate::ast::HandlerMethod;
use callbacks::Target;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Key {
    Unknown,
    Fresh(ExprId),
    Param(usize),
    Receiver,
    Handler(usize),
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Use {
    Resource(Key),
    Invoke(usize, Vec<Key>),
    Operation(String, String, Vec<Key>),
    Create,
}
type Uses = HashSet<Use>;

fn inside(outer: Span, inner: Span) -> bool {
    outer.file_id == inner.file_id && outer.start <= inner.start && inner.end <= outer.end
}

fn enclosing(spans: &[Span], inner: Span) -> Option<Span> {
    spans
        .iter()
        .copied()
        .filter(|s| inside(*s, inner))
        .min_by_key(|s| s.end - s.start)
}

fn marked(fd: &FnDecl) -> bool {
    fd.effects
        .iter()
        .any(|e| effect_name(e).as_deref() == Some("Exclusive"))
}

struct Analysis<'a> {
    cx: &'a JudgeCtx<'a>,
    contexts: &'a HashMap<Target, HashSet<Span>>,
    summaries: HashMap<Target, Uses>,
    handlers: Vec<(usize, Span, &'a str, &'a HandlerMethod)>,
    opaque: HashSet<Span>,
    actuals: HashMap<(usize, usize), HashSet<Target>>,
}

impl<'a> Analysis<'a> {
    fn callee(&self, i: usize, mut e: &'a Expr) -> Option<&'a FnDecl> {
        let f = &self.cx.all[i].frame;
        loop {
            if let ExprKind::Ident(name) = &e.kind {
                if let Some(j) = owner::binding(f, name, e.span.start) {
                    let d = &f.decls[j];
                    if d.mutable || !d.proj.is_empty() {
                        return None;
                    }
                    e = d.init?;
                    continue;
                }
            }
            return self
                .cx
                .targets
                .get(&e.id)
                .or_else(|| {
                    self.cx
                        .resolved
                        .get(&e.id)
                        .and_then(|s| self.cx.by_span.get(s))
                })
                .copied()
                .or_else(|| {
                    let ExprKind::Ident(name) = &e.kind else {
                        return None;
                    };
                    callbacks::local_function(self.cx, name, e.span).copied()
                });
        }
    }

    fn variable(&self, i: usize, name: &str, pos: usize, depth: usize) -> Key {
        let f = &self.cx.all[i].frame;
        let binding = owner::binding(f, name, pos);
        for &(j, _, _, m) in &self.handlers {
            if i == j
                && m.span.start <= pos
                && pos < m.span.end
                && !binding.is_some_and(|k| inside(m.span, f.decls[k].span))
            {
                if let Some(p) = m.params.iter().position(|p| p.name == name) {
                    return Key::Handler(p);
                }
            }
        }
        let Some(j) = binding else {
            return Key::Unknown;
        };
        let d = &f.decls[j];
        if d.mutable || !d.proj.is_empty() {
            return Key::Unknown;
        }
        if d.is_param {
            return Key::Param(j);
        }
        d.init
            .map_or(Key::Unknown, |x| self.origin(i, x, depth + 1))
    }

    fn actual(&self, i: usize, call: &'a Expr, fd: &FnDecl, k: Key, depth: usize) -> Key {
        let ExprKind::Call { func, args, .. } = &call.kind else {
            return Key::Unknown;
        };
        match k {
            Key::Param(p) => args
                .iter()
                .enumerate()
                .find(|(j, a)| {
                    !a.is_spread()
                        && a.arg_name()
                            .map_or(*j == p, |n| fd.params.get(p).is_some_and(|v| v.name == n))
                })
                .map_or(Key::Unknown, |(_, a)| self.origin(i, a.expr(), depth + 1)),
            Key::Receiver => match &func.kind {
                ExprKind::Member { obj, .. } => self.origin(i, obj, depth + 1),
                _ => Key::Unknown,
            },
            Key::Fresh(_) if call.id.is_set() => Key::Fresh(call.id),
            _ => Key::Unknown,
        }
    }

    fn origin(&self, i: usize, e: &'a Expr, depth: usize) -> Key {
        if depth > 48 {
            return Key::Unknown;
        }
        match &e.kind {
            ExprKind::Ident(n) => self.variable(i, n, e.span.start, depth),
            ExprKind::SelfAccess => Key::Receiver,
            ExprKind::Block(b) => b
                .trailing
                .as_ref()
                .map_or(Key::Unknown, |x| self.origin(i, x, depth + 1)),
            ExprKind::Member { obj, .. } => self.origin(i, obj, depth + 1),
            ExprKind::RecordLit { fields, .. } if fields.len() == 1 => {
                let f = &fields[0];
                f.value.as_ref().map_or_else(
                    || self.variable(i, &f.name, e.span.start, depth),
                    |v| self.origin(i, v, depth + 1),
                )
            }
            ExprKind::Call { func, .. } => {
                let Some(fd) = self.callee(i, func) else {
                    return Key::Unknown;
                };
                if fd.exclusive_contract.as_ref().is_some_and(|c| c.fresh) && e.id.is_set() {
                    return Key::Fresh(e.id);
                }
                let Some(&j) = self.cx.frame_of.get(&(std::ptr::from_ref(fd) as usize)) else {
                    return Key::Unknown;
                };
                let [v] = self.cx.all[j].frame.returns.as_slice() else {
                    return Key::Unknown;
                };
                self.actual(i, e, fd, self.origin(j, v, depth + 1), depth + 1)
            }
            _ => Key::Unknown,
        }
    }

    fn scope(&self, i: usize, span: Span) -> Target {
        for &(j, _, _, m) in &self.handlers {
            if i == j && inside(m.span, span) {
                return Target::Body(i, Some(m.span));
            }
        }
        Target::Body(i, callbacks::enclosing(&self.cx.all[i].frame, span))
    }

    fn dispatch(&self, u: Use, withs: &[Span], finish: Option<Target>, out: &mut Uses) {
        let Use::Operation(ref effect, ref name, ref args) = u else {
            out.insert(u);
            return;
        };
        let installed = withs.iter().rev().find(|w| {
            self.handlers
                .iter()
                .any(|(_, h, e, _)| h == *w && e == effect)
        });
        if installed.is_none() && finish.is_none() {
            out.insert(u);
            return;
        }
        let inherited = finish
            .and_then(|scope| self.contexts.get(&scope))
            .filter(|ids| {
                self.handlers
                    .iter()
                    .any(|(_, h, e, _)| e == effect && ids.contains(h))
            });
        for &(j, h, e, m) in &self.handlers {
            if installed.is_none() && inherited.is_some_and(|ids| !ids.contains(&h)) {
                continue;
            }
            if effect != e || m.name != *name || installed.is_some_and(|w| *w != h) {
                continue;
            }
            for v in self
                .summaries
                .get(&Target::Body(j, Some(m.span)))
                .into_iter()
                .flatten()
            {
                let k = match v {
                    Use::Resource(Key::Handler(p)) => args.get(*p).copied().unwrap_or(Key::Unknown),
                    Use::Resource(Key::Fresh(id)) => Key::Fresh(*id),
                    Use::Create => {
                        out.insert(Use::Create);
                        continue;
                    }
                    _ => Key::Unknown,
                };
                out.insert(Use::Resource(k));
            }
        }
    }

    fn invoke(
        &self,
        t: Target,
        args: Vec<Key>,
        withs: &[Span],
        finish: Option<Target>,
        out: &mut Uses,
    ) {
        if let Target::Param(p) = t {
            out.insert(Use::Invoke(p, args));
            return;
        }
        for u in self.summaries.get(&t).into_iter().flatten() {
            let map = |k| match (t, k) {
                (Target::Body(_, None), Key::Param(p)) => {
                    args.get(p).copied().unwrap_or(Key::Unknown)
                }
                (_, k) => k,
            };
            let v = match u {
                Use::Resource(k) => Use::Resource(map(*k)),
                Use::Operation(e, n, a) => {
                    Use::Operation(e.clone(), n.clone(), a.iter().copied().map(map).collect())
                }
                Use::Invoke(..) => Use::Resource(Key::Unknown),
                Use::Create => Use::Create,
            };
            self.dispatch(v, withs, finish, out)
        }
    }

    fn uses(&self, i: usize, site: &Site<'a>, finish: Option<Target>) -> Uses {
        let mut out = Uses::new();
        let Site::Call {
            func,
            call,
            args,
            withs,
            trailing_fn,
            ..
        } = site
        else {
            return out;
        };
        let keys = || args.iter().map(|a| self.origin(i, a, 0)).collect();
        let op = match &func.kind {
            ExprKind::Member { obj, name } => match &obj.kind {
                ExprKind::Ident(e) => Some((e, name)),
                _ => None,
            },
            ExprKind::Path(p) if p.len() >= 2 => Some((&p[p.len() - 2], &p[p.len() - 1])),
            _ => None,
        };
        if let Some((e, n)) = op.filter(|(e, n)| {
            self.handlers
                .iter()
                .any(|(_, _, a, m)| a == e && m.name == **n)
        }) {
            self.dispatch(
                Use::Operation(e.clone(), n.clone(), keys()),
                withs,
                finish,
                &mut out,
            );
            return out;
        }
        let Some(fd) = self.callee(i, func) else {
            if let Some(t) = callbacks::target(self.cx, i, func) {
                self.invoke(t, keys(), withs, finish, &mut out)
            }
            return out;
        };
        let map = |k| self.actual(i, call, fd, k, 0);
        if let Some(c) = &fd.exclusive_contract {
            for &p in &c.inputs {
                out.insert(Use::Resource(map(Key::Param(p))));
            }
            if c.fresh {
                out.insert(Use::Create);
            }
        } else if self.opaque.contains(&fd.span) {
            out.insert(Use::Resource(Key::Unknown));
        } else if let Some(&j) = self.cx.frame_of.get(&(std::ptr::from_ref(fd) as usize)) {
            for u in self
                .summaries
                .get(&Target::Body(j, None))
                .into_iter()
                .flatten()
            {
                let v = match u {
                    Use::Resource(k) => Use::Resource(map(*k)),
                    Use::Create => Use::Create,
                    Use::Operation(e, n, a) => {
                        Use::Operation(e.clone(), n.clone(), a.iter().copied().map(map).collect())
                    }
                    Use::Invoke(p, a) => {
                        let ExprKind::Call { args: raw, .. } = &call.kind else {
                            continue;
                        };
                        let target = raw
                            .iter()
                            .enumerate()
                            .find(|(k, a)| {
                                a.arg_name().map_or(*k == *p, |n| {
                                    fd.params.get(*p).is_some_and(|v| v.name == n)
                                })
                            })
                            .and_then(|(_, arg)| callbacks::target(self.cx, i, arg.expr()))
                            .or_else(|| {
                                trailing_fn
                                    .filter(|_| *p == args.len())
                                    .map(|s| Target::Body(i, Some(s)))
                            });
                        if let Some(t) = target {
                            self.invoke(
                                t,
                                a.iter().copied().map(map).collect(),
                                withs,
                                finish,
                                &mut out,
                            )
                        }
                        continue;
                    }
                };
                self.dispatch(v, withs, finish, &mut out)
            }
        }
        out
    }

    // Resolve the reverse direction as well: the boundary can be in
    // the callback consumer. Propagate actual bodies through relays.
    fn bind_callbacks(&mut self) {
        let mut forwards = Vec::new();
        for (i, c) in self.cx.all.iter().enumerate() {
            for site in &c.sites {
                let Site::Call {
                    func,
                    call,
                    trailing_fn,
                    ..
                } = site
                else {
                    continue;
                };
                let Some(fd) = self.callee(i, func) else {
                    continue;
                };
                let Some(&j) = self.cx.frame_of.get(&(std::ptr::from_ref(fd) as usize)) else {
                    continue;
                };
                let ExprKind::Call { args, .. } = &call.kind else {
                    continue;
                };
                for (p, param) in fd.params.iter().enumerate() {
                    if !matches!(param.ty, TypeRef::Func { .. }) {
                        continue;
                    }
                    let arg = args
                        .iter()
                        .enumerate()
                        .find(|(k, a)| a.arg_name().map_or(*k == p, |n| n == param.name));
                    let target = arg
                        .and_then(|(_, a)| callbacks::target(self.cx, i, a.expr()))
                        .or_else(|| {
                            trailing_fn
                                .filter(|_| p + 1 == fd.params.len())
                                .map(|s| Target::Body(i, Some(s)))
                        });
                    match target {
                        Some(Target::Param(q)) => forwards.push(((i, q), (j, p))),
                        Some(t) => {
                            self.actuals.entry((j, p)).or_default().insert(t);
                        }
                        None => {}
                    }
                }
            }
        }
        loop {
            let mut grew = false;
            for (from, to) in &forwards {
                let Some(values) = self.actuals.get(from).cloned() else {
                    continue;
                };
                let dest = self.actuals.entry(*to).or_default();
                let n = dest.len();
                dest.extend(values);
                grew |= dest.len() != n;
            }
            if !grew {
                break;
            }
        }
    }

    fn propagate(&mut self) {
        loop {
            let mut changed = false;
            for (i, c) in self.cx.all.iter().enumerate() {
                for site in &c.sites {
                    let Site::Call { call, .. } = site else {
                        continue;
                    };
                    let uses = self.uses(i, site, None);
                    if uses.is_empty() {
                        continue;
                    }
                    let scope = self.scope(i, call.span);
                    let set = self.summaries.entry(scope).or_default();
                    let n = set.len();
                    set.extend(uses);
                    changed |= set.len() != n;
                }
            }
            if !changed {
                break;
            }
        }
    }
}

/// Return isolated calls and pending resource diagnostics. The row judge
/// suppresses a pending diagnostic only if it reports Exclusive at that site.
/// A SameThread refusal leaves the independent resource diagnostic intact.
pub(super) fn check(
    cx: &JudgeCtx,
    contexts: &HashMap<Target, HashSet<Span>>,
) -> (HashSet<ExprId>, Vec<crate::diag::Diagnostic>) {
    let mut isolated = HashSet::new();
    let mut pending = Vec::new();
    if !cx.all.iter().any(|c| !c.frame.boundaries.is_empty())
        || !cx.by_span.values().any(|fd| marked(fd))
    {
        return (isolated, pending);
    }
    let mut a = Analysis {
        cx,
        contexts,
        summaries: HashMap::new(),
        handlers: Vec::new(),
        opaque: HashSet::new(),
        actuals: HashMap::new(),
    };
    for (i, c) in cx.all.iter().enumerate() {
        for site in &c.sites {
            if let Site::Handler { handler, with } = site {
                let mut value = *handler;
                while let ExprKind::Ident(name) = &value.kind {
                    let Some(k) = owner::binding(&c.frame, name, value.span.start) else {
                        break;
                    };
                    let Some(init) = c.frame.decls[k].init else {
                        break;
                    };
                    value = init;
                }
                if let ExprKind::HandlerLit {
                    effect_name,
                    generics: _,
                    methods,
                } = &value.kind
                {
                    if let Some(e) = effect_name.last() {
                        for m in methods {
                            a.handlers.push((i, *with, e, m));
                        }
                    }
                }
            }
        }
    }
    for fd in cx.by_span.values() {
        if marked(fd) && fd.exclusive_contract.is_none() && matches!(fd.body, FnBody::External) {
            a.opaque.insert(fd.span);
        }
    }
    a.propagate();
    // An explicit marker without an accounted-for operation remains opaque.
    for (i, c) in cx.all.iter().enumerate() {
        if let Some(fd) = c.fd {
            if marked(fd)
                && fd.exclusive_contract.is_none()
                && !a.summaries.contains_key(&Target::Body(i, None))
            {
                a.opaque.insert(fd.span);
            }
        }
    }
    a.propagate();
    a.bind_callbacks();
    for (i, c) in cx.all.iter().enumerate() {
        let f = &c.frame;
        if f.boundaries.is_empty() {
            continue;
        }
        let mut events = Vec::new();
        for site in &c.sites {
            let Site::Call { call, func, bd, .. } = site else {
                continue;
            };
            // Literal bodies are latent. Their accesses are instantiated at calls.
            if let Some(body) = callbacks::enclosing(f, call.span) {
                if !f.boundaries.iter().any(|s| inside(body, *s)) {
                    continue;
                }
            }
            let scope = Some(a.scope(i, call.span));
            let mut uses = a.uses(i, site, scope);
            let Site::Call { withs, .. } = site else {
                continue;
            };
            for u in uses.clone() {
                if let Use::Invoke(p, args) = u {
                    for &target in a.actuals.get(&(i, p)).into_iter().flatten() {
                        a.invoke(target, args.clone(), withs, scope, &mut uses)
                    }
                }
            }
            if uses.is_empty() {
                continue;
            }
            let keys: Vec<_> = uses
                .iter()
                .filter_map(|u| match u {
                    Use::Resource(k) => Some(*k),
                    _ => None,
                })
                .collect();
            if keys.is_empty() && !uses.contains(&Use::Create) {
                continue;
            }
            events.push((*call, *func, *bd, keys));
        }
        for (call, func, bd, keys) in &events {
            let Some(bd) = bd else { continue };
            let mut children = f
                .boundaries
                .iter()
                .copied()
                .filter(|s| inside(*s, call.span))
                .peekable();
            if children.peek().is_none() {
                continue;
            }
            // A nested child also borrows its resource on behalf of the
            // enclosing child until that child's own group has joined.
            let safe = *bd == "spawn"
                && children.all(|child| {
                    enclosing(&f.groups, child).is_some_and(|group| {
                        !f.loops
                            .iter()
                            .any(|l| inside(group, *l) && inside(*l, child))
                            && keys.iter().all(|k| {
                                matches!(k, Key::Fresh(_))
                                    && !events.iter().any(|(other, _, _, ks)| {
                                        inside(group, other.span)
                                            && other.span.end > child.end
                                            && ks
                                                .iter()
                                                .any(|v| !matches!(v, Key::Fresh(_)) || k == v)
                                    })
                            })
                    })
                });
            if safe && call.id.is_set() {
                isolated.insert(call.id);
            } else {
                pending.push(crate::diag::Diagnostic::new(
                    format!("[E_FIBER_UNSAFE_CALL] {bd} cannot prove exclusive access to this resource until join"),
                    func.span,
                ));
            }
        }
    }
    (isolated, pending)
}
