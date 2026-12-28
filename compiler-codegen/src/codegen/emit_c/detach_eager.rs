//! Registry 221.1 №2058: eager promotion of a mutable local that a `detach`
//! captures. The box is made at the variable's DECLARATION, not at the
//! `detach` site.
//!
//! Before: the first `detach { … }` capturing a mutable local made its heap box
//! at its own site (lazily, `if (!bv) { alloc; *bv = x }`, `emit_detach.rs`),
//! and every parent access emitted AFTER that site was redirected to the box
//! through `var_boxed`. Accesses emitted before the site kept the plain local,
//! so with a loop the reads and the writes of one variable landed on two cells
//! (`n.fetch_add(1)` before the site, `n.fetch_add(10)` in the detached body:
//! `after n=41`, not 44 -- the carrier `m15_plain_atomic_w.nv`).
//!
//! Now: before a function body is emitted, `eager_names` names the mutable
//! locals a `detach` in that body captures; the `Stmt::Let` that declares one
//! boxes it at once (`box_captured_local`), and the detach site finds the box in
//! `var_boxed` and shares it. Every parent access, before or after the site,
//! goes through the one cell. The lazy site allocation stays for the locals
//! this pass does not name.
//!
//! What the pass names: a `mut` binding declared by a `Stmt::Let` anywhere in
//! the block's own scope -- its top level or a nested block (a `with` body, a
//! loop body) --, read in some `detach { … }` body under it and not bound
//! there, and bound exactly ONCE in that scope. `var_boxed` is keyed by name
//! and flat, so a box made for one declaration would also take the reads of a
//! shadowing one: a name bound twice keeps the lazy site box, as before; so
//! does a name bound in another C function nested here (a closure, a handler
//! method), and a `mut` PARAMETER, which has no declaration to box at. A
//! `detach` inside a closure or a handler method captures through that body's
//! own box, never lazily, and is not followed.
//!
//! Registry 221.1 (X5b, 2026-12-11): before, only a top-level `let` was
//! named. A `let mut c` inside a nested block with a `detach` under it (the
//! `with` body of the flagship `aggregator`; the top level of a `spawn` body,
//! which `emit_spawn` now runs through the same pass) kept the lazy box at
//! the `detach` site: the reads and writes emitted before the site stayed on
//! the local, the detached body worked on one copy taken at the site -- two
//! counters. In a loop the box was also declared inside the body, out of
//! scope for the reads after it.

use super::CEmitter;

fn d_name(pat: &Pattern) -> String {
    let mut names = HashSet::new();
    crate::free_idents::collect_pattern_bindings(pat, &mut names);
    names.into_iter().next().unwrap_or_default()
}
use crate::ast::{
    ArrayElem, Block, ClosureBody, ElseBranch, Expr, ExprKind, FnBody, HandlerMethodBody,
    MapElem, MatchArmBody, Pattern, SelectOp, Stmt, Trailing,
};
use std::collections::{HashMap, HashSet};

/// The mutable locals a `detach` in `block` captures -- the names
/// `box_captured_local` boxes at their declaration.
pub(super) fn eager_names(block: &Block) -> HashSet<String> {
    let mut walk = Walk { detach: Vec::new(), foreign: HashSet::new(), count: HashMap::new(), lets: HashSet::new() };
    for stmt in &block.stmts { walk.stmt(stmt); }
    if let Some(t) = &block.trailing { walk.expr(t); }

    let mut free: HashSet<String> = HashSet::new();
    let mut bound_in_detach: HashSet<String> = HashSet::new();
    for b in &walk.detach {
        let mut read = Vec::new();
        CEmitter::collect_idents_block(b, &mut read);
        // D503 snapshots and moves need only the value at launch.
        let moved = CEmitter::consume_moved_captures(b);
        free.extend(read.into_iter().filter(|n| !moved.contains(n)));
        CEmitter::collect_bound_names_block(b, &mut bound_in_detach);
    }
    // Only a plain `mut` binding declared by a `let` of this scope has a
    // declaration site to box at, and only when nothing else here binds
    // the same name (`var_boxed` is flat).
    free.retain(|n| {
        !bound_in_detach.contains(n)
            && !walk.foreign.contains(n)
            && walk.count.get(n) == Some(&1)
            && walk.lets.contains(n)
    });
    free
}

fn binds_alone(pat: &Pattern, name: &str) -> bool {
    let mut names = HashSet::new();
    crate::free_idents::collect_pattern_bindings(pat, &mut names);
    names.len() == 1 && names.contains(name)
}

/// One pass over a block that is a C function's body (a function, a `spawn`
/// body): the `detach` bodies under it, the names a `let` of this scope
/// declares, how many times each name is bound in this scope, and the names
/// bound in a function nested here (another C function).
struct Walk<'a> {
    detach: Vec<&'a Block>,
    foreign: HashSet<String>,
    count: HashMap<String, usize>,
    lets: HashSet<String>,
}

impl<'a> Walk<'a> {
    /// A statement of a block of this scope: its `let` is a declaration a
    /// box can be made at.
    fn stmt(&mut self, stmt: &'a Stmt) {
        self.stmt_in(stmt)
    }

    /// A statement of this scope: a `let` here binds in this block.
    fn stmt_in(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Let(d) => {
                if d.mutable && !d.consume && !d.is_ghost {
                    let name = d_name(&d.pattern);
                    if binds_alone(&d.pattern, &name) { self.lets.insert(name); }
                }
                self.pattern(&d.pattern);
                self.expr(&d.value)
            }
            Stmt::Const(d) => { self.bind(&d.name); self.expr(&d.value) }
            Stmt::Expr(e) => self.expr(e),
            Stmt::Assign { target, value, .. } => { self.expr(target); self.expr(value); }
            Stmt::TupleAssign { lhs, rhs, .. } => {
                for e in lhs.iter().chain(rhs) { self.expr(e); }
            }
            Stmt::Return { value, .. } | Stmt::Break { value, .. } => { if let Some(v) = value { self.expr(v); } }
            Stmt::Throw { value, .. } | Stmt::AssertStatic { expr: value, .. }
            | Stmt::Assume { expr: value, .. } => self.expr(value),
            Stmt::Defer { outcome_binding, body, .. } => {
                if let Some(o) = outcome_binding { self.bind(o); }
                self.expr(body)
            }
            Stmt::ConsumeScope { binding, init, body, .. } => {
                // The re-give form (`detach consume x` desugared with init
                // `x`) reads the OUTER `x`; only a real binding binds here.
                let regive = matches!(&init.kind, ExprKind::Ident(n) if n == binding);
                if !regive { self.bind(binding); }
                self.expr(init);
                self.block(body);
            }
            Stmt::Apply { args, .. } => { for a in args { self.expr(a); } }
            _ => {}
        }
    }

    /// A nested block of the same scope: its statements bind and read like
    /// the top-level ones; a `detach` inside it captures like any other.
    fn block(&mut self, b: &'a Block) {
        for s in &b.stmts { self.stmt_in(s); }
        if let Some(t) = &b.trailing { self.expr(t); }
    }

    fn else_(&mut self, else_: &'a Option<ElseBranch>) {
        match else_ {
            Some(ElseBranch::Block(b)) => self.block(b),
            Some(ElseBranch::If(e)) => self.expr(e),
            None => {}
        }
    }

    /// One binding of this scope: `var_boxed` is keyed by name, so what
    /// matters is how many places bind the name.
    fn bind(&mut self, name: &str) {
        *self.count.entry(name.to_string()).or_insert(0) += 1;
    }

    fn pattern(&mut self, pat: &'a Pattern) {
        let mut names = HashSet::new();
        crate::free_idents::collect_pattern_bindings(pat, &mut names);
        for n in names { self.bind(&n); }
    }

    /// The body of another C function (a closure, a handler method, a
    /// trailing `fn`): its `let`s are not declarations of this scope and its
    /// `detach`s capture through its own box. Its names are remembered so
    /// that a same-named local here is left to the lazy box.
    /// An expression-bodied closure: no block of its own. The `detach` in
    /// it captures through the closure's box, so it is not followed either;
    /// every name bound under the expression belongs to that other function.
    fn fn_value(&mut self, params: impl Iterator<Item = &'a str>, body: &'a Expr) {
        self.foreign_fn(params, body)
    }

    fn foreign_fn(&mut self, params: impl Iterator<Item = &'a str>, body: &'a Expr) {
        self.foreign.extend(params.map(str::to_string));
        CEmitter::collect_bound_names_expr(body, &mut self.foreign);
    }

    fn foreign_block(&mut self, params: impl Iterator<Item = &'a str>, b: &'a Block) {
        self.foreign.extend(params.map(str::to_string));
        CEmitter::collect_bound_names_block(b, &mut self.foreign);
    }

    fn handler(&mut self, methods: &'a [crate::ast::HandlerMethod]) {
        for m in methods {
            let params = m.params.iter().map(|p| p.name.as_str());
            match &m.body {
                HandlerMethodBody::Expr(e) => self.foreign_fn(params, e),
                HandlerMethodBody::Block(b) => self.foreign_block(params, b),
            }
        }
    }

    fn expr(&mut self, e: &'a Expr) {
        use ExprKind::*;
        match &e.kind {
            IntLit(_) | FloatLit(_) | StrLit(_) | HexBlobLit(_) | BoolLit(_) | UnitLit
            | CharLit(_) | NullPtrLit | Ident(_) | Path(_) | SelfAccess | Interrupt(None)
            | CoalesceReturnFallback(None) => {}
            InterpolatedStr { parts } => {
                for p in parts {
                    if let crate::ast::InterpStrPart::Expr { expr, .. } = p { self.expr(expr); }
                }
            }
            ArrayLit(elems) => {
                for el in elems {
                    match el { ArrayElem::Item(x) | ArrayElem::Spread(x) => self.expr(x) }
                }
            }
            MapLit { elems, .. } => {
                for el in elems {
                    match el {
                        MapElem::Pair(k, v) => { self.expr(k); self.expr(v); }
                        MapElem::Spread(x) => self.expr(x),
                    }
                }
            }
            RecordLit { fields, .. } => {
                for f in fields { if let Some(v) = &f.value { self.expr(v); } }
            }
            TupleLit(items) => { for x in items { self.expr(x); } }
            Member { obj, .. } | TurboFish { base: obj, .. } | RefArg(obj) | Try(obj) | Bang(obj)
            | As(obj, _) | Is(obj, _) | Throw(obj) | Unary { operand: obj, .. } => self.expr(obj),
            // D483: the `p*.` deref place walks through its root.
            PtrDeref { obj, .. } => self.expr(obj),
            Index { obj, index } => { self.expr(obj); self.expr(index); }
            Call { func, args, trailing } => {
                self.expr(func);
                for a in args { self.expr(a.expr()); }
                if let Some(t) = trailing {
                    match t {
                        Trailing::Block(b) => self.block(b),
                        Trailing::Fn(f) => {
                            let params = f.params.iter().map(|p| p.name.as_str());
                            match &f.body {
                                FnBody::Expr(x) => self.foreign_fn(params, x),
                                FnBody::Block(b) => self.foreign_block(params, b),
                                _ => {}
                            }
                        }
                        Trailing::LegacyBlockWithParams(tb) => {
                            self.foreign_block(tb.params.iter().map(|p| p.name.as_str()), &tb.body);
                        }
                    }
                }
            }
            Binary { left, right, .. } | Coalesce(left, right) => { self.expr(left); self.expr(right); }
            CoalesceReturnFallback(Some(left)) => self.expr(left),
            Range { start, end, .. } => {
                if let Some(s) = start { self.expr(s); }
                if let Some(x) = end { self.expr(x); }
            }
            If { cond, then, else_ } => { self.expr(cond); self.block(then); self.else_(else_); }
            IfLet { pattern, scrutinee, guard, then, else_, .. } => {
                self.pattern(pattern);
                self.expr(scrutinee);
                if let Some(g) = guard { self.expr(g); }
                self.block(then);
                self.else_(else_);
            }
            While { cond, body, invariants, decreases } => {
                self.expr(cond);
                for x in invariants { self.expr(x); }
                if let Some(d) = decreases { self.expr(d); }
                self.block(body);
            }
            WhileLet { pattern, scrutinee, guard, body, invariants, decreases } => {
                self.pattern(pattern);
                self.expr(scrutinee);
                if let Some(g) = guard { self.expr(g); }
                for x in invariants { self.expr(x); }
                if let Some(d) = decreases { self.expr(d); }
                self.block(body);
            }
            Loop { body, invariants, decreases } => {
                for x in invariants { self.expr(x); }
                if let Some(d) = decreases { self.expr(d); }
                self.block(body);
            }
            Match { scrutinee, arms } => {
                self.expr(scrutinee);
                for arm in arms {
                    self.pattern(&arm.pattern);
                    if let Some(g) = &arm.guard { self.expr(g); }
                    match &arm.body {
                        MatchArmBody::Expr(x) => self.expr(x),
                        MatchArmBody::Block(b) => self.block(b),
                    }
                }
            }
            For { pattern, iter, body, invariants, decreases, .. } => {
                self.pattern(pattern);
                self.expr(iter);
                for x in invariants { self.expr(x); }
                if let Some(d) = decreases { self.expr(d); }
                self.block(body);
            }
            ParallelFor { pattern, iter, body, .. } => {
                self.pattern(pattern);
                self.expr(iter);
                self.block(body);
            }
            Select { arms } => {
                for arm in arms {
                    match &arm.op {
                        SelectOp::Recv { chan, binding, .. } => {
                            self.expr(chan);
                            if let Some(b) = binding { self.bind(b); }
                        }
                        SelectOp::Send { chan, value } => { self.expr(chan); self.expr(value); }
                        SelectOp::Default => {}
                    }
                    if let Some(g) = &arm.guard { self.expr(g); }
                    self.block(&arm.body);
                }
            }
            Lambda { params, body, .. } => {
                self.fn_value(params.iter().map(|p| p.name.as_str()), body);
            }
            ClosureLight { params, body } => {
                let names = params.iter().map(|p| p.name.as_str());
                match body {
                    ClosureBody::Expr(x) => self.fn_value(names, x),
                    ClosureBody::Block(b) => self.foreign_block(names, b),
                }
            }
            ClosureFull(f) => {
                let params = f.params.iter().map(|p| p.name.as_str());
                match &f.body {
                    FnBody::Expr(x) => self.foreign_fn(params, x),
                    FnBody::Block(b) => self.foreign_block(params, b),
                    _ => {}
                }
            }
            With { bindings, body } => {
                for b in bindings { self.expr(&b.handler); }
                self.block(body);
            }
            HandlerLit { methods, .. } | ProtocolLit { methods, .. } => self.handler(methods),
            Interrupt(Some(x)) => self.expr(x),
            Forbid { body, .. } | Realtime { body, .. } | Block(body) | Blocking(body) => {
                self.block(body);
            }
            Detach(body) => self.detach.push(body),
            Supervised { body, cancel, deadline, on_timeout } => {
                self.block(body);
                if let Some(c) = cancel { self.expr(c); }
                if let Some(d) = deadline { self.expr(&d.expr); }
                if let Some(o) = on_timeout { self.expr(o); }
            }
            Forall { range, body, .. } | Exists { range, body, .. } => { self.expr(range); self.expr(body); }
            Spawn(body) => self.expr(body),
            TaggedTemplate { tag, args, .. } => {
                self.expr(tag);
                for a in args { self.expr(a); }
            }
        }
    }

}

impl CEmitter {
    /// №2058: box the freshly declared mutable local `name` (C type `ty`) when
    /// `eager_names` named it. Called right after its declaration line: the
    /// local holds the value, the box copies it. Returns whether a box was made.
    pub(super) fn box_captured_local(&mut self, name: &str, ty: &str, inout: bool) -> bool {
        if !(inout || self.eager_detach_boxes.contains(name)) || self.var_boxed.contains_key(name) {
            return false;
        }
        let bv = format!("_nova_ebox_{}", self.fresh_tmp());
        // The declaration goes to the function's top (#240, #1559); with no
        // anchor `hoist_box_decl` declares it here, initialised right below.
        self.hoist_box_decl(ty, &bv);
        let local = Self::mangle_field_name(name);
        self.line(&format!("{bv} = ({ty}*)nova_alloc(sizeof({ty}));", bv = bv, ty = ty));
        self.line(&format!("*{bv} = {local};", bv = bv, local = local));
        self.var_boxed.insert(name.to_string(), bv);
        true
    }
}
