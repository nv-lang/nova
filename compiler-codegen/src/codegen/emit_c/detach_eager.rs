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
//! boxes it at once (`detach_eager_box`), and the detach site finds the box in
//! `var_boxed` and shares it. Every parent access, before or after the site,
//! goes through the one cell. The lazy site allocation stays for the locals
//! this pass does not name.
//!
//! What the pass names: a `mut` binding declared by a `Stmt::Let` directly in
//! the function's top-level block, read in some `detach { … }` body of that
//! block and not bound there. A name bound ANYWHERE in a nested scope (a loop
//! body, a match arm, a closure parameter) is left alone: `var_boxed` is keyed
//! by name and flat, so a box made for the outer declaration would also take
//! the reads of a shadowing one -- such a name keeps the lazy site box, as
//! before. A `mut` PARAMETER has no declaration site to box at and keeps the
//! lazy box too. A `detach` inside a closure or a handler method captures
//! through that body's own box, never lazily, and is not followed.

use super::CEmitter;
use crate::ast::{
    ArrayElem, Block, ClosureBody, ElseBranch, Expr, ExprKind, FnBody, HandlerMethodBody,
    MapElem, MatchArmBody, Pattern, SelectOp, Stmt, Trailing,
};
use std::collections::HashSet;

/// The mutable locals a `detach` in `block` captures -- the names
/// `detach_eager_box` boxes at their declaration.
pub(super) fn eager_names(block: &Block) -> HashSet<String> {
    let mut walk = Walk { detach: Vec::new(), nested: HashSet::new(), patterns: Vec::new() };
    for stmt in &block.stmts { walk.stmt(stmt); }
    if let Some(t) = &block.trailing { walk.expr(t); }

    let mut free: HashSet<String> = HashSet::new();
    let mut bound_in_detach: HashSet<String> = HashSet::new();
    for b in &walk.detach {
        let mut read = Vec::new();
        CEmitter::collect_idents_block(b, &mut read);
        free.extend(read);
        CEmitter::collect_bound_names_block(b, &mut bound_in_detach);
    }
    for p in &walk.patterns {
        crate::free_idents::collect_pattern_bindings(p, &mut walk.nested);
    }
    // Only a plain `mut` binding declared by a top-level `let` has a
    // declaration site to box at.
    free.retain(|n| {
        !bound_in_detach.contains(n)
            && !walk.nested.contains(n)
            && block.stmts.iter().any(|s| matches!(s,
                Stmt::Let(d) if d.mutable && !d.consume && !d.is_ghost && binds_alone(&d.pattern, n)))
    });
    free
}

fn binds_alone(pat: &Pattern, name: &str) -> bool {
    let mut names = HashSet::new();
    crate::free_idents::collect_pattern_bindings(pat, &mut names);
    names.len() == 1 && names.contains(name)
}

/// One pass over a function's top-level block: the `detach` bodies under it,
/// every name bound in a nested scope, and the patterns standing outside any
/// block (a top-level `for`, `if let`, `match`), which bind in a nested scope
/// as well.
struct Walk<'a> {
    detach: Vec<&'a Block>,
    nested: HashSet<String>,
    patterns: Vec<&'a Pattern>,
}

impl<'a> Walk<'a> {
    /// A statement of the function's top-level block: its `let` IS the
    /// declaration a box is made at, so only the value is walked.
    fn stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Let(d) => self.expr(&d.value),
            other => self.stmt_in(other),
        }
    }

    /// A statement of a nested block: a `let` here binds in that block
    /// (already recorded by `block`), its value is walked like any other.
    fn stmt_in(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Let(d) => self.expr(&d.value),
            Stmt::Expr(e) => self.expr(e),
            Stmt::Assign { target, value, .. } => { self.expr(target); self.expr(value); }
            Stmt::TupleAssign { lhs, rhs, .. } => {
                for e in lhs.iter().chain(rhs) { self.expr(e); }
            }
            Stmt::Return { value, .. } => { if let Some(v) = value { self.expr(v); } }
            Stmt::Throw { value, .. } | Stmt::AssertStatic { expr: value, .. }
            | Stmt::Assume { expr: value, .. } => self.expr(value),
            Stmt::Defer { body, .. } => self.expr(body),
            Stmt::ConsumeScope { init, body, .. } => { self.expr(init); self.block(body); }
            Stmt::Apply { args, .. } => { for a in args { self.expr(a); } }
            _ => {}
        }
    }

    /// A nested block: every name bound anywhere under it is a nested
    /// declaration, and a `detach` inside it (a loop body is the carrier of
    /// №2058) captures the top-level locals like any other.
    fn block(&mut self, b: &'a Block) {
        CEmitter::collect_bound_names_block(b, &mut self.nested);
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

    fn fn_value(&mut self, params: impl Iterator<Item = &'a str>, body: &'a Expr) {
        self.nested.extend(params.map(str::to_string));
        // An expression-bodied closure carries no block of its own; the
        // `detach` in it captures through the closure's box, so it is not
        // followed either. Only nested blocks matter, and only their names.
        let mut inner = Walk { detach: Vec::new(), nested: HashSet::new(), patterns: Vec::new() };
        inner.expr(body);
        self.nested.extend(inner.nested);
    }

    fn handler(&mut self, methods: &'a [crate::ast::HandlerMethod]) {
        for m in methods {
            self.nested.extend(m.params.iter().map(|p| p.name.clone()));
            match &m.body {
                HandlerMethodBody::Expr(e) => self.fn_value(std::iter::empty(), e),
                HandlerMethodBody::Block(b) => self.block(b),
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
            Index { obj, index } => { self.expr(obj); self.expr(index); }
            Call { func, args, trailing } => {
                self.expr(func);
                for a in args { self.expr(a.expr()); }
                if let Some(t) = trailing {
                    match t {
                        Trailing::Block(b) => self.block(b),
                        Trailing::Fn(f) => {
                            self.nested.extend(f.params.iter().map(|p| p.name.clone()));
                            match &f.body {
                                FnBody::Expr(x) => self.fn_value(std::iter::empty(), x),
                                FnBody::Block(b) => self.block(b),
                                _ => {}
                            }
                        }
                        Trailing::LegacyBlockWithParams(tb) => {
                            self.nested.extend(tb.params.iter().map(|p| p.name.clone()));
                            self.block(&tb.body);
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
                self.patterns.push(pattern);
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
                self.patterns.push(pattern);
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
                    self.patterns.push(&arm.pattern);
                    if let Some(g) = &arm.guard { self.expr(g); }
                    match &arm.body {
                        MatchArmBody::Expr(x) => self.expr(x),
                        MatchArmBody::Block(b) => self.block(b),
                    }
                }
            }
            For { pattern, iter, body, invariants, decreases, .. } => {
                self.patterns.push(pattern);
                self.expr(iter);
                for x in invariants { self.expr(x); }
                if let Some(d) = decreases { self.expr(d); }
                self.block(body);
            }
            ParallelFor { pattern, iter, body, .. } => {
                self.patterns.push(pattern);
                self.expr(iter);
                self.block(body);
            }
            Select { arms } => {
                for arm in arms {
                    match &arm.op {
                        SelectOp::Recv { chan, .. } => self.expr(chan),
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
                    ClosureBody::Block(b) => { self.nested.extend(names.map(str::to_string)); self.block(b); }
                }
            }
            ClosureFull(f) => {
                self.nested.extend(f.params.iter().map(|p| p.name.clone()));
                match &f.body {
                    FnBody::Expr(x) => self.fn_value(std::iter::empty(), x),
                    FnBody::Block(b) => self.block(b),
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
    pub(super) fn detach_eager_box(&mut self, name: &str, ty: &str) -> bool {
        if !self.eager_detach_boxes.contains(name) || self.var_boxed.contains_key(name) {
            return false;
        }
        let bv = format!("_nova_ebox_{}", Self::mangle_field_name(name));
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
