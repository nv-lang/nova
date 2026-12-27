//! D441 §3(c). A callback can enter a fiber boundary without capturing
//! anything itself. Its child inherits handlers from the *invocation*.
//! Keep parameter dependencies symbolic until the actual callback is known.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Body(usize, Option<Span>),
    Param(usize),
}

#[derive(Default)]
struct Summary {
    launches: bool,
    // Presence means invoked, even with no handlers open in this frame.
    invoked: HashMap<usize, HashSet<WithId>>,
}

pub(super) fn enclosing(f: &Frame, span: Span) -> Option<Span> {
    f.closures
        .iter()
        .map(|c| c.span)
        .filter(|s| s.start <= span.start && span.end <= s.end)
        .min_by_key(|s| s.end - s.start)
}

// A bare function value need not have a resolved call span. Methods and
// unrelated modules may share its spelling. Never guess between overloads.
pub(super) fn local_function<'a>(
    cx: &JudgeCtx<'a>,
    name: &str,
    span: Span,
) -> Option<&'a &'a FnDecl> {
    let functions = cx.fn_decls.get(name)?;
    let mut local = functions
        .iter()
        .filter(|fd| fd.receiver.is_none() && fd.span.file_id == span.file_id);
    if let Some(fd) = local.next() {
        return local.next().is_none().then_some(fd);
    }
    let [fd] = functions.as_slice() else {
        return None;
    };
    fd.receiver.is_none().then_some(fd)
}

pub(super) fn target<'a>(cx: &JudgeCtx<'a>, i: usize, mut e: &'a Expr) -> Option<Target> {
    let f = &cx.all[i].frame;
    loop {
        if is_closure_lit(e) || matches!(e.kind, ExprKind::HandlerLit { .. }) {
            return Some(Target::Body(i, Some(e.span)));
        }
        if let ExprKind::Ident(name) = &e.kind {
            if let Some((j, d)) = f.decls.iter().enumerate().rev().find(|(_, d)| {
                d.name == *name
                    && d.span.end <= e.span.start
                    && !d.init.is_some_and(|x| e.span.start < x.span.end)
                    && !f.scopes.iter().any(|b| {
                        b.start <= d.span.start && d.span.end <= b.end && b.end <= e.span.start
                    })
            }) {
                if d.is_param {
                    return Some(Target::Param(j));
                }
                if d.mutable || !d.proj.is_empty() {
                    return None;
                }
                e = d.init?;
                continue;
            }
        }
        // A factory call resolves to the factory, not to the function it returns.
        if !matches!(
            e.unwrap_turbofish().kind,
            ExprKind::Ident(_) | ExprKind::Member { .. } | ExprKind::Path(_)
        ) {
            return None;
        }
        let fd = cx
            .targets
            .get(&e.id)
            .or_else(|| cx.resolved.get(&e.id).and_then(|s| cx.by_span.get(s)))
            .or_else(|| {
                let ExprKind::Ident(name) = &e.kind else {
                    return None;
                };
                local_function(cx, name, e.span)
            })?;
        let key = std::ptr::from_ref(*fd) as usize;
        return Some(Target::Body(*cx.frame_of.get(&key)?, None));
    }
}

struct Edge<'a> {
    caller: Target,
    callee: Target,
    withs: &'a [WithId],
    actual: HashMap<usize, Target>,
}

impl Summary {
    fn invoke(&mut self, p: usize, withs: impl Iterator<Item = WithId>) -> bool {
        let fresh = !self.invoked.contains_key(&p);
        let installed = self.invoked.entry(p).or_default();
        let old = installed.len();
        installed.extend(withs);
        fresh || installed.len() != old
    }
}

pub(super) fn inherited(
    cx: &JudgeCtx,
    contexts: &mut HashMap<Target, HashSet<WithId>>,
) -> HashSet<WithId> {
    // Restrict this pass to captured handlers. Explicit marker contracts
    // and owner transfer are checked independently by the existing judge.
    let mut captures = HashSet::new();
    let mut any_handlers = false;
    for (i, item) in cx.all.iter().enumerate() {
        for site in &item.sites {
            let Site::Handler { handler, with } = site else {
                continue;
            };
            any_handlers = true;
            if let Some(Target::Body(_, Some(span))) = target(cx, i, handler) {
                if item
                    .frame
                    .closures
                    .iter()
                    .any(|c| c.span == span && !c.free.is_empty())
                {
                    captures.insert(*with);
                }
            }
        }
    }
    if !any_handlers || cx.all.iter().all(|item| item.frame.boundaries.is_empty()) {
        return HashSet::new();
    }
    let mut summaries = HashMap::<Target, Summary>::new();
    let mut edges = Vec::new();
    for (i, item) in cx.all.iter().enumerate() {
        let body = |s| Target::Body(i, enclosing(&item.frame, s));
        for &span in &item.frame.boundaries {
            summaries.entry(body(span)).or_default().launches = true;
        }
        for site in &item.sites {
            let Site::Call {
                call,
                func,
                withs,
                trailing_fn,
                ..
            } = site
            else {
                continue;
            };
            let Some(callee) = target(cx, i, func) else {
                continue;
            };
            let caller = body(call.span);
            let (j, closure) = match callee {
                Target::Body(j, closure) => (j, closure),
                Target::Param(p) => {
                    summaries
                        .entry(caller)
                        .or_default()
                        .invoke(p, withs.iter().copied());
                    continue;
                }
            };
            let mut actual = HashMap::new();
            if let (None, Some(fd), ExprKind::Call { args, .. }) =
                (closure, cx.all[j].fd, &call.kind)
            {
                for (k, arg) in args.iter().enumerate() {
                    let p = match arg.arg_name() {
                        Some(n) => fd.params.iter().position(|p| p.name == n),
                        None => (!arg.is_spread()).then_some(k),
                    };
                    if let Some(p) = p {
                        if let Some(value) = target(cx, i, arg.expr()) {
                            actual.insert(p, value);
                        }
                    }
                }
                if let (Some(span), Some(p)) = (trailing_fn, fd.params.len().checked_sub(1)) {
                    actual.insert(p, Target::Body(i, Some(*span)));
                }
            }
            edges.push(Edge {
                caller,
                callee,
                withs,
                actual,
            });
        }
    }

    // Finite monotone fixed point, including recursive forwarders. Never
    // attach a particular actual's behavior to the generic callee.
    let mut inherited = HashSet::new();
    loop {
        let mut changed = false;
        for edge in &edges {
            let Some(summary) = summaries.get(&edge.callee) else {
                continue;
            };
            let mut launches = summary.launches;
            let mut forwarded = Vec::new();
            for (&p, handlers) in &summary.invoked {
                let value = match edge.callee {
                    // A local closure captures its enclosing function's parameters.
                    Target::Body(_, Some(_)) => Target::Param(p),
                    _ => match edge.actual.get(&p) {
                        Some(t) => *t,
                        None => continue,
                    },
                };
                match value {
                    Target::Param(q) => forwarded.push((q, handlers.clone())),
                    Target::Body(_, _) => {
                        if let Some(actual) = summaries.get(&value) {
                            if actual.launches {
                                inherited.extend(handlers);
                                launches = true;
                            }
                            if matches!(value, Target::Body(_, Some(_))) {
                                for (&q, inner) in &actual.invoked {
                                    forwarded.push((q, handlers.union(inner).copied().collect()));
                                }
                            }
                        }
                    }
                }
            }
            let caller = summaries.entry(edge.caller).or_default();
            if launches {
                inherited.extend(edge.withs);
                changed |= !caller.launches;
                caller.launches = true;
            }
            for (p, installed) in forwarded {
                changed |=
                    caller.invoke(p, installed.into_iter().chain(edge.withs.iter().copied()));
            }
        }
        if !changed {
            // Bind handler environments at invocation, including through
            // forwarders. Keep the existing capture verdict independent.
            loop {
                let mut grew = false;
                for edge in &edges {
                    let mut active = contexts.get(&edge.caller).cloned().unwrap_or_default();
                    active.extend(edge.withs);
                    let dest = contexts.entry(edge.callee).or_default();
                    let n = dest.len();
                    dest.extend(&active);
                    grew |= dest.len() != n;
                    if let Some(summary) = summaries.get(&edge.callee) {
                        for (p, installed) in &summary.invoked {
                            if let Some(t @ Target::Body(..)) = edge.actual.get(p) {
                                let dest = contexts.entry(*t).or_default();
                                let n = dest.len();
                                dest.extend(&active);
                                dest.extend(installed);
                                grew |= dest.len() != n;
                            }
                        }
                    }
                }
                if !grew {
                    break;
                }
            }
            inherited.retain(|id| captures.contains(id));
            return inherited;
        }
    }
}
