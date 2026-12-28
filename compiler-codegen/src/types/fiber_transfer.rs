//! D503. Intraprocedural may-alias analysis, only for bodies with launch headers.
//! Allocation and binding sites are distinct: assignment replaces a binding,
//! while containment joins objects even after the containing name goes away.
use super::*;
use crate::codegen::CEmitter;

type Sites = HashSet<Span>;

#[derive(Clone, Default, PartialEq)]
struct Flow {
    vars: HashMap<String, Sites>,
    links: HashMap<Span, Sites>,
    external: HashMap<Span, Span>,
    moved: HashMap<Span, Span>,
    owned: HashSet<String>,
    declared: HashMap<String, Span>,
    dead: bool,
}

impl Flow {
    fn group(&self, mut sites: Sites) -> Sites {
        let mut todo: Vec<_> = sites.iter().copied().collect();
        while let Some(site) = todo.pop() {
            if let Some(next) = self.links.get(&site) {
                for &n in next {
                    if sites.insert(n) {
                        todo.push(n);
                    }
                }
            }
        }
        sites
    }

    fn connect(&mut self, sites: &Sites) {
        for &s in sites {
            self.links.entry(s).or_default().extend(sites);
        }
    }

    fn escape(&mut self, sites: &Sites, at: Span) {
        for &s in sites {
            self.external.entry(s).or_insert(at);
        }
    }

    fn join(&mut self, other: Self) {
        if other.dead {
            return;
        }
        if self.dead {
            *self = other;
            return;
        }
        for (n, v) in other.vars {
            self.vars.entry(n).or_default().extend(v);
        }
        for (n, v) in other.links {
            self.links.entry(n).or_default().extend(v);
        }
        for (s, v) in other.external {
            self.external.entry(s).or_insert(v);
        }
        for (s, v) in other.moved {
            self.moved.entry(s).or_insert(v);
        }
        self.owned.retain(|n| other.owned.contains(n));
    }
}

struct LoopEdges {
    entry: Flow,
    exits: Flow,
    continues: Flow,
}

struct Analysis<'a, 'm> {
    loops: Vec<LoopEdges>,
    types: &'a TypeCheckCtx<'m>,
    lin: &'a LinearityRegistry<'a>,
    headers: &'a HashMap<Span, TypeRef>,
    flow: Flow,
    scope: HashMap<String, TypeRef>,
    errors: &'a mut Vec<Diagnostic>,
    reported: Sites,
}

pub(super) fn check(
    module: &Module,
    types: &TypeCheckCtx,
    lin: &LinearityRegistry,
    errors: &mut Vec<Diagnostic>,
) {
    let headers = types.transfer_types.borrow();
    if headers.is_empty() {
        return;
    }
    for item in &module.items {
        let (span, params, block, expr) = match item {
            Item::Fn(f) => match &f.body {
                FnBody::Block(b) => (f.span, f.params.as_slice(), Some(b), None),
                FnBody::Expr(e) => (f.span, f.params.as_slice(), None, Some(e)),
                _ => continue,
            },
            Item::Test(t) => (t.body.span, &[][..], Some(&t.body), None),
            _ => continue,
        };
        if !headers
            .keys()
            .any(|s| s.file_id == span.file_id && s.start >= span.start && s.end <= span.end)
        {
            continue;
        }
        let _file = types.enter_file(span.file_id);
        let mut a = Analysis {
            types,
            lin,
            headers: &headers,
            loops: vec![],
            flow: Flow::default(),
            scope: HashMap::new(),
            errors,
            reported: Sites::new(),
        };
        for p in params {
            a.scope.insert(p.name.clone(), p.ty.clone());
            a.flow.declared.insert(p.name.clone(), p.span);
            let mut sites = Sites::new();
            if !a.independent(&p.ty) {
                sites.insert(p.span);
                a.flow.escape(&sites, p.span);
            }
            if p.consume {
                a.flow.owned.insert(p.name.clone());
            }
            a.flow.vars.insert(p.name.clone(), sites);
        }
        if let Some(b) = block {
            a.block(b);
        }
        if let Some(e) = expr {
            a.expr(e);
        }
    }
}

impl Analysis<'_, '_> {
    fn independent(&self, t: &TypeRef) -> bool {
        fn visit(t: &TypeRef, types: &TypeCheckCtx, path: &mut HashSet<String>) -> bool {
            match t.strip_modifiers() {
                TypeRef::Tuple(ts, ..) => ts.iter().all(|t| visit(t, types, path)),
                TypeRef::FixedArray(_, t, ..) => visit(t, types, path),
                TypeRef::Named {
                    path: n, generics, ..
                } if n.len() == 1 => {
                    let name = &n[0];
                    if types.colliding_type_names.contains(name) {
                        return false;
                    }
                    if is_fully_stack_value(t, &types.types) {
                        return true;
                    }
                    let Some(td) = types.types.get(name) else {
                        return false;
                    };
                    if td.generics.len() != generics.len() || !path.insert(name.clone()) {
                        return false;
                    }
                    let subst = td
                        .generics
                        .iter()
                        .map(|g| g.name.clone())
                        .zip(generics.iter().cloned())
                        .collect();
                    let mut field = |t: &TypeRef| visit(&subst_typeref(t, &subst), types, path);
                    let ok = match &td.kind {
                        TypeDeclKind::Record(fs) if td.allocation == AllocKind::Value => {
                            fs.iter().all(|f| field(&f.ty))
                        }
                        TypeDeclKind::Sum(vs) => vs.iter().all(|v| {
                            !v.indirect
                                && match &v.kind {
                                    SumVariantKind::Unit => true,
                                    SumVariantKind::Tuple(ts) => ts.iter().all(&mut field),
                                    SumVariantKind::Record(fs) => fs.iter().all(|f| field(&f.ty)),
                                }
                        }),
                        TypeDeclKind::Alias(t) | TypeDeclKind::Newtype(t) => field(t),
                        _ => false,
                    };
                    path.remove(name);
                    ok
                }
                _ => false,
            }
        }
        visit(t, self.types, &mut HashSet::new())
    }

    fn ty(&self, e: &Expr) -> Option<TypeRef> {
        self.headers
            .get(&e.span)
            .cloned()
            .or_else(|| {
                self.types
                    .resolved_types_buf
                    .borrow()
                    .get(&e.id)
                    .and_then(|rt| TypeCheckCtx::resolved_to_typeref_tp(rt, e.span))
            })
            .or_else(|| self.types.infer_expr_type(e, &self.scope))
    }

    fn reject(&mut self, at: Span, why: &str, cause: Span) {
        if self.reported.insert(at) {
            let message = format!("[E_FIBER_TRANSFER_NOT_ISOLATED] cannot prove exclusive access to this value: {why}");
            self.errors
                .push(Diagnostic::new(message, at).with_note_at(why, cause));
        }
    }

    fn read(&mut self, n: &str, at: Span) -> Sites {
        let Some(s) = self.flow.vars.get(n).cloned() else {
            let sites = Sites::from([at]);
            self.flow.escape(&sites, at);
            return sites;
        };
        if let Some(start) = self
            .flow
            .group(s.clone())
            .iter()
            .find_map(|k| self.flow.moved.get(k))
        {
            if self.reported.insert(at) {
                let mut d = Diagnostic::new(
                    format!("[D131] use of consumed binding `{n}` after fiber transfer"),
                    at,
                )
                .with_note_at("ownership transferred here", *start);
                if let Some(site) = self.flow.declared.get(n) {
                    d = d.with_note_at("binding introduced here", *site);
                } else if let Some(site) = s.iter().min_by_key(|s| s.start) {
                    d = d.with_note_at("related object originated here", *site);
                }
                self.errors.push(d);
            }
        }
        s
    }

    fn refs(&mut self, names: Vec<String>, at: Span) -> Sites {
        let mut out = Sites::new();
        for n in names {
            if self.flow.vars.contains_key(&n) {
                out.extend(self.read(&n, at));
            }
        }
        out
    }

    // Pattern bindings live only in their arm (and are fresh per iteration).
    fn pattern(
        &mut self,
        pattern: &Pattern,
        source: &Sites,
        span: Span,
        visit: impl FnOnce(&mut Self) -> Sites,
    ) -> Sites {
        let saved = self.flow.clone();
        let names = pattern_capture_names(pattern);
        for (n, _, owned) in &names {
            self.flow.declared.insert(n.clone(), span);
            self.flow.vars.insert(n.clone(), source.clone());
            if *owned {
                self.flow.owned.insert(n.clone());
            } else {
                self.flow.owned.remove(n);
            }
        }
        let result = visit(self);
        for (n, ..) in names {
            if let Some(old) = saved.vars.get(&n) {
                self.flow.vars.insert(n.clone(), old.clone());
            } else {
                self.flow.vars.remove(&n);
            }
            if let Some(old) = saved.declared.get(&n) {
                self.flow.declared.insert(n.clone(), *old);
            } else {
                self.flow.declared.remove(&n);
            }
            if saved.owned.contains(&n) {
                self.flow.owned.insert(n);
            } else {
                self.flow.owned.remove(&n);
            }
        }
        result
    }

    fn block(&mut self, b: &Block) {
        self.block_value(b);
    }

    fn block_value(&mut self, b: &Block) -> Sites {
        let scope = self.scope.clone();
        let declared = self.flow.declared.clone();
        let mut locals = HashMap::new();
        for st in &b.stmts {
            if self.flow.dead {
                break;
            }
            match st {
                Stmt::Let(d) => {
                    let ty = d.ty.clone().or_else(|| self.ty(&d.value));
                    let sites = self.expr(&d.value);
                    for (n, _, consume) in pattern_capture_names(&d.pattern) {
                        locals.entry(n.clone()).or_insert_with(|| {
                            (
                                self.flow.vars.get(&n).cloned(),
                                self.flow.owned.contains(&n),
                            )
                        });
                        if let Some(t) = &ty {
                            self.scope.insert(n.clone(), t.clone());
                        }
                        self.flow.declared.insert(n.clone(), d.span);
                        self.flow.vars.insert(n.clone(), sites.clone());
                        if d.consume || consume {
                            self.flow.owned.insert(n);
                        } else {
                            self.flow.owned.remove(&n);
                        }
                    }
                }
                Stmt::Assign {
                    target, value, op, ..
                } => {
                    let mut s = self.expr(value);
                    if !matches!(op, AssignOp::Assign) {
                        s.extend(self.expr(target));
                    }
                    if let ExprKind::Ident(n) = &target.kind {
                        if self.flow.vars.contains_key(n) {
                            self.flow.vars.insert(n.clone(), s);
                        } else {
                            self.flow.escape(&s, target.span);
                        }
                    } else {
                        s.extend(self.expr(target));
                        self.flow.connect(&s);
                    }
                }
                Stmt::Expr(e) => {
                    self.expr(e);
                }
                Stmt::Const(d) => {
                    self.expr(&d.value);
                }
                Stmt::Return { value, .. } => {
                    if let Some(v) = value {
                        self.expr(v);
                    }
                    self.flow.dead = true;
                    break;
                }
                Stmt::Throw { value, .. } => {
                    self.expr(value);
                    self.flow.dead = true;
                    break;
                }
                Stmt::Break { .. } | Stmt::Continue(_) => {
                    if let Stmt::Break { value: Some(v), .. } = st { self.expr(v); }
                    if let Some(edges) = self.loops.last_mut() {
                        let mut edge = self.flow.clone();
                        // Only bindings live at the loop head cross its edges.
                        edge.vars.retain(|n, _| edges.entry.vars.contains_key(n));
                        for (n, v) in &edges.entry.vars {
                            if edge.declared.get(n) != edges.entry.declared.get(n) {
                                edge.vars.insert(n.clone(), v.clone());
                            }
                        }
                        edge.declared = edges.entry.declared.clone();
                        if matches!(st, Stmt::Break { .. }) {
                            edges.exits.join(edge);
                        } else {
                            edges.continues.join(edge);
                        }
                    }
                    self.flow.dead = true;
                    break;
                }
                Stmt::ConsumeScope { init, body, .. } => {
                    self.expr(init);
                    self.block(body);
                }
                Stmt::Defer { body, .. } => {
                    self.unknown(body);
                }
                Stmt::TupleAssign { lhs, rhs, .. } => {
                    for e in lhs.iter().chain(rhs) {
                        self.unknown(e);
                    }
                }
                Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => {
                    self.expr(expr);
                }
                _ => {}
            }
        }
        let result = b
            .trailing
            .as_ref()
            .filter(|_| !self.flow.dead)
            .map(|t| self.expr(t))
            .unwrap_or_default();
        for (n, (old, owned)) in locals {
            if let Some(v) = old {
                self.flow.vars.insert(n.clone(), v);
            } else {
                self.flow.vars.remove(&n);
            }
            if owned {
                self.flow.owned.insert(n);
            } else {
                self.flow.owned.remove(&n);
            }
        }
        self.scope = scope;
        self.flow.declared = declared;
        result
    }

    fn launch(&mut self, mut b: &Block) {
        let before = self.flow.clone();
        let initial_errors = self.errors.len();
        let mut moves = HashMap::new();
        let mut sources = HashMap::new();
        let mut invalidate = Vec::new();
        let mut children = Vec::new();
        while let [Stmt::ConsumeScope {
            transfer: Some(mode),
            init,
            binding,
            body,
            ..
        }] = b.stmts.as_slice()
        {
            let ty = self.ty(init);
            let name = if let ExprKind::Ident(n) = &init.kind {
                Some(n)
            } else {
                None
            };
            let owned = name.is_some_and(|n| {
                self.flow.owned.contains(n)
                    && ty
                        .as_ref()
                        .and_then(typeref_flat_name)
                        .is_some_and(|t| self.lin.is_must_consume_name(&t))
            }) || ty
                .as_ref()
                .is_some_and(|t| self.lin.cleanup_effects_for("", Some(t)).is_some());
            if let Some(n) = name {
                if let Some(first) = sources.insert(n, init.span) {
                    self.reject(init.span, "binding already listed", first);
                }
            }
            let snapshot = ty.as_ref().is_some_and(|t| self.independent(t));
            let sites = self.expr(init);
            let mut group = self.flow.group(sites);
            // D131 already tracks each resource independently, including
            // distinct owners destructured from a split or obtained from
            // the same receiver. Its call operands are not co-owners.
            if owned {
                group.clear();
                if let Some(n) = name {
                    // A cleanup-capable local may lack a D133 obligation.
                    // Give its move a distinct binding site, even when two
                    // resources came from the same destructuring initializer.
                    if !self.flow.owned.contains(n) {
                        invalidate.push((n.clone(), init.span));
                    }
                }
            }
            if !owned && !matches!(init.kind, ExprKind::Ident(_)) {
                let mut operands = Vec::new();
                CEmitter::collect_idents_expr(init, &mut operands);
                let refs = self.refs(operands, init.span);
                if (snapshot && !refs.is_empty()) || !refs.is_subset(&group) {
                    self.reject(init.span, "initializer captures mutable storage", init.span);
                }
            }
            if !owned && snapshot {
                group.clear();
                if *mode == FiberTransfer::Named {
                    if let Some(n) = name {
                        invalidate.push((n.clone(), init.span));
                    }
                }
            } else if !owned {
                if group.is_empty() || group.iter().any(|k| self.flow.external.contains_key(k)) {
                    let cause = group
                        .iter()
                        .filter_map(|s| self.flow.external.get(s))
                        .min_by_key(|s| s.start)
                        .copied()
                        .unwrap_or(init.span);
                    self.reject(
                        init.span,
                        "external reference or unverified operation",
                        cause,
                    );
                }
            }
            for site in group {
                if let Some(first) = moves.insert(site, init.span) {
                    self.reject(init.span, "same mutable group already listed", first);
                }
            }
            children.push((binding.clone(), ty, owned, init.span));
            b = body;
        }
        let mut free = HashSet::new();
        crate::free_idents::collect_truly_free_idents_block(b, &mut HashSet::new(), &mut free);
        let mut names: Vec<_> = free.into_iter().collect();
        names.retain(|n| !children.iter().any(|(c, ..)| c == n));
        for n in &names {
            if let Some(at) = sources.get(n) {
                if invalidate.iter().any(|(source, _)| source == n) || self.flow.owned.contains(n) {
                    self.reject(*at, "child also captures the source binding", b.span);
                }
            }
        }
        let refs = self.refs(names, b.span);
        for site in self.flow.group(refs.clone()) {
            if let Some(at) = moves.get(&site) {
                self.reject(*at, "child also captures this group", b.span);
            }
        }
        if self.errors.len() != initial_errors {
            self.flow = before;
            return;
        }
        for (n, at) in invalidate {
            self.flow.vars.insert(n, Sites::from([at]));
            moves.insert(at, at);
        }
        self.flow.escape(&refs, b.span);
        self.flow.moved.extend(moves);
        let parent = self.flow.clone();
        let scope = self.scope.clone();
        for (n, ty, owned, at) in children {
            if let Some(t) = ty {
                self.scope.insert(n.clone(), t);
            }
            if owned {
                self.flow.owned.insert(n.clone());
            }
            self.flow.declared.insert(n.clone(), at);
            self.flow.vars.insert(n, Sites::from([at]));
            self.flow.moved.remove(&at);
            self.flow.external.remove(&at);
        }
        self.block(b);
        self.flow = parent;
        self.scope = scope;
    }

    fn unknown(&mut self, e: &Expr) -> Sites {
        let mut names = vec![];
        CEmitter::collect_idents_expr(e, &mut names);
        let mut s = self.refs(names, e.span);
        s.insert(e.span);
        self.flow.escape(&s, e.span);
        s
    }

    // Only audited standard declarations qualify. In particular Vec.new(ptr,...)
    // borrows storage, unlike the zero/one-argument capacity constructor.
    fn standard(&self, e: &Expr, obj: &Expr, name: &str, count: usize) -> bool {
        let constructor = matches!(name, "of" | "new");
        let Some(ty) =
            self.ty(if constructor { e } else { obj })
                .and_then(|t| match t.strip_modifiers() {
                    TypeRef::Array(..) => Some("Vec".to_string()),
                    _ => typeref_flat_name(&t),
                })
        else {
            return false;
        };
        let file = match (ty.as_str(), name, count) {
            ("Vec", "new", 0..=1) | ("Vec", "of", _) | ("Vec", "len", 0) => {
                "collections/vec/core.nv"
            }
            ("Vec", "push", 1) => "collections/vec/mutate.nv",
            ("HashMap", "new", 0..=1) | ("HashMap", "len", 0) => "collections/hash_map/core.nv",
            _ => return false,
        };
        let chosen = self.types.resolved_callees.borrow().get(&e.id).copied();
        let Some(decls) = self.types.method_overloads(&ty, name) else {
            return false;
        };
        let mut applicable = decls
            .iter()
            .filter(|d| {
                chosen.map_or(true, |s| s == d.span) && (name != "new" || d.params.len() == 1)
            })
            .peekable();
        applicable.peek().is_some()
            && applicable.all(|d| {
                self.types
                    .file_paths
                    .get(&d.span.file_id)
                    .is_some_and(|p| p.ends_with(std::path::Path::new("std/src").join(file)))
            })
    }

    fn call(&mut self, e: &Expr, func: &Expr, args: &[CallArg]) -> Sites {
        let mut s = Sites::new();
        for a in args {
            s.extend(self.expr(a.expr()));
        }
        if let ExprKind::Member { obj, name } = &func.kind {
            if self.standard(e, obj, name, args.len()) {
                match name.as_str() {
                    "len" => {
                        self.expr(obj);
                        return Sites::new();
                    }
                    "push" => s.extend(self.expr(obj)),
                    _ => {
                        s.insert(e.span);
                    }
                }
                self.flow.connect(&s);
                return s;
            }
            s.extend(self.expr(obj));
        }
        self.flow.escape(&s, e.span);
        s.extend(self.unknown(e));
        s
    }

    fn expr(&mut self, e: &Expr) -> Sites {
        use ExprKind::*;
        let s = match &e.kind {
            Ident(n) => {
                if !self.flow.vars.contains_key(n)
                    && self.ty(e).is_some_and(|t| self.independent(&t))
                {
                    return Sites::new();
                }
                return self.read(n, e.span);
            }
            IntLit(_) | StrLit(_) | BoolLit(_) | FloatLit(_) | CharLit(_) | UnitLit => {
                return Sites::new()
            }
            Call {
                func,
                args,
                trailing: None,
            } => self.call(e, func, args),
            RecordLit { fields, .. } => {
                let mut s = Sites::from([e.span]);
                for f in fields {
                    s.extend(match &f.value {
                        Some(v) => self.expr(v),
                        None => self.read(&f.name, e.span),
                    });
                }
                self.flow.connect(&s);
                s
            }
            ArrayLit(xs) => {
                let mut s = Sites::from([e.span]);
                for x in xs {
                    let (ArrayElem::Item(v) | ArrayElem::Spread(v)) = x;
                    s.extend(self.expr(v));
                }
                self.flow.connect(&s);
                s
            }
            MapLit { elems, .. } => {
                let mut s = Sites::from([e.span]);
                for elem in elems {
                    match elem {
                        MapElem::Pair(k, v) => {
                            s.extend(self.expr(k));
                            s.extend(self.expr(v));
                        }
                        MapElem::Spread(v) => s.extend(self.expr(v)),
                    }
                }
                self.flow.connect(&s);
                s
            }
            TupleLit(xs) => {
                let mut s = Sites::from([e.span]);
                for x in xs {
                    s.extend(self.expr(x));
                }
                self.flow.connect(&s);
                s
            }
            Member { obj, .. } => self.expr(obj),
            Index { obj, index } => {
                self.expr(index);
                self.expr(obj)
            }
            Binary { left, right, .. } => {
                let mut operands = self.expr(left);
                operands.extend(self.expr(right));
                self.flow.escape(&operands, e.span);
                operands
            }
            Spawn(x) => {
                if let Block(b) = &x.kind {
                    self.launch(b);
                } else {
                    self.unknown(x);
                }
                return Sites::new();
            }
            Detach(b) => {
                self.launch(b);
                return Sites::new();
            }
            Supervised {
                body,
                cancel,
                deadline,
                on_timeout,
            } => {
                if let Some(x) = cancel {
                    self.expr(x);
                }
                if let Some(x) = deadline {
                    self.expr(&x.expr);
                }
                if let Some(x) = on_timeout {
                    self.unknown(x);
                }
                self.block_value(body)
            }
            With { bindings, body } => {
                for b in bindings {
                    self.unknown(&b.handler);
                }
                self.block_value(body)
            }
            Block(b) | Forbid { body: b, .. } | Realtime { body: b, .. } => self.block_value(b),
            If { cond, then, else_ }
            | IfLet {
                scrutinee: cond,
                then,
                else_,
                ..
            } => {
                let source = self.expr(cond);
                let before = self.flow.clone();
                let mut out = if let IfLet { pattern, guard, .. } = &e.kind {
                    self.pattern(pattern, &source, cond.span, |a| {
                        if let Some(g) = guard {
                            a.expr(g);
                        }
                        a.block_value(then)
                    })
                } else {
                    self.block_value(then)
                };
                let yes = std::mem::replace(&mut self.flow, before);
                match else_ {
                    Some(ElseBranch::Block(b)) => out.extend(self.block_value(b)),
                    Some(ElseBranch::If(x)) => {
                        out.extend(self.expr(x));
                    }
                    _ => {}
                }
                self.flow.join(yes);
                out
            }
            Match { scrutinee, arms } => {
                let source = self.expr(scrutinee);
                let before = self.flow.clone();
                let mut out = Sites::new();
                let mut merged = Flow {
                    dead: true,
                    ..Default::default()
                };
                for a in arms {
                    self.flow = before.clone();
                    out.extend(
                        self.pattern(&a.pattern, &source, scrutinee.span, |analysis| {
                            if let Some(g) = &a.guard {
                                analysis.expr(g);
                            }
                            match &a.body {
                                MatchArmBody::Expr(x) => analysis.expr(x),
                                MatchArmBody::Block(b) => analysis.block_value(b),
                            }
                        }),
                    );
                    merged.join(self.flow.clone());
                }
                self.flow = merged;
                out
            }
            While { body, .. } | For { body, .. } | WhileLet { body, .. } | Loop { body, .. } => {
                let iter_sites = if let For { iter, .. } = &e.kind {
                    if matches!(iter.kind, Range { .. }) {
                        self.expr(iter);
                        Sites::new()
                    } else {
                        self.expr(iter)
                    }
                } else {
                    Sites::new()
                };
                let none = Flow {
                    dead: true,
                    ..Default::default()
                };
                self.loops.push(LoopEdges {
                    entry: self.flow.clone(),
                    exits: none.clone(),
                    continues: none.clone(),
                });
                loop {
                    let before = self.flow.clone();
                    match &e.kind {
                        WhileLet {
                            scrutinee,
                            pattern,
                            guard,
                            ..
                        } => {
                            let source = self.expr(scrutinee);
                            self.pattern(pattern, &source, scrutinee.span, |a| {
                                if let Some(g) = guard {
                                    a.expr(g);
                                }
                                a.block_value(body)
                            });
                        }
                        For { pattern, iter, .. } => {
                            self.pattern(pattern, &iter_sites, iter.span, |a| a.block_value(body));
                        }
                        _ => {
                            if let While { cond, .. } = &e.kind {
                                self.expr(cond);
                            }
                            self.block(body);
                        }
                    }
                    let edges = self.loops.last_mut().unwrap();
                    self.flow
                        .join(std::mem::replace(&mut edges.continues, none.clone()));
                    // Iteration-local allocation sites are fresh unless reachable
                    // from a binding surviving the back edge.
                    let live = self
                        .flow
                        .group(self.flow.vars.values().flatten().copied().collect());
                    self.flow.moved.retain(|site, _| live.contains(site));
                    self.flow.join(before.clone());
                    if self.flow == before {
                        break;
                    }
                }
                let edges = self.loops.pop().unwrap();
                if matches!(e.kind, Loop { .. }) {
                    self.flow = edges.exits;
                } else {
                    self.flow.join(edges.exits);
                }
                return Sites::new();
            }
            Try(x) | Bang(x) | As(x, _) => self.expr(x),
            Coalesce(a, b) => {
                let mut s = self.expr(a);
                s.extend(self.expr(b));
                s
            }
            Select { arms } => {
                let before = self.flow.clone();
                let mut merged = before.clone();
                for arm in arms {
                    self.flow = before.clone();
                    match &arm.op {
                        SelectOp::Recv { chan, .. } => {
                            self.expr(chan);
                        }
                        SelectOp::Send { chan, value } => {
                            self.expr(chan);
                            self.unknown(value);
                        }
                        SelectOp::Default => {}
                    }
                    if let Some(g) = &arm.guard {
                        self.expr(g);
                    }
                    self.block(&arm.body);
                    merged.join(self.flow.clone());
                }
                self.flow = merged;
                Sites::new()
            }
            Lambda { body, .. } => {
                let s = self.unknown(e);
                let saved = self.flow.clone();
                self.expr(body);
                self.flow = saved;
                s
            }
            ClosureLight { body, .. } => {
                let s = self.unknown(e);
                let saved = self.flow.clone();
                match body {
                    ClosureBody::Expr(x) => {
                        self.expr(x);
                    }
                    ClosureBody::Block(b) => self.block(b),
                }
                self.flow = saved;
                s
            }
            _ => self.unknown(e),
        };
        if self.ty(e).is_some_and(|t| self.independent(&t)) {
            Sites::new()
        } else {
            s
        }
    }
}
