//! D511 (plan 300): `#from_items` — items bodies.
//!
//! A block whose declared type is a record marked `#from_items` (or
//! `#from_items(B)`) is an *items body*: every expression statement of the
//! block becomes an item, passed to `push` on a hidden builder. This pass is
//! the expansion D511 §4 describes as text the user could have written.
//!
//! # Where it runs
//!
//! [`crate::check_pipeline::prepare_module_for_check_with`], after
//! `number_exprs` (so every user expression carries an id) and before the
//! caller's own `types::check_module`. Every entry point (`nova check`,
//! `build`, `test`, nova-lsp) goes through `prepare_module_for_check`.
//!
//! # Why two stages
//!
//! Which statements are items depends on their TYPE: a statement of type
//! `()` (`println(x)`, a `-> ()` call) runs as usual, anything else is an
//! item. The type is known only to the type checker, and the checker reads
//! the module. So:
//!
//! 1. **Mark** (stage A): syntactic. The contract is checked here; every
//!    items body gets its hidden builder and its result expression; the
//!    candidate statements are recorded by `ExprId`.
//! 2. **Probe**: one `types::check_module` on a clone. The clone is a valid
//!    program under D40 (the body now ends with the builder), so the check
//!    yields the type of every candidate. Its diagnostics are discarded:
//!    the caller's own check repeats them on the real module.
//! 3. **Resolve** (stage B): a candidate of a type other than `()` becomes
//!    `b.push(e)`; the `cap` hint is set to the real number of items.
//!
//! The probe is paid only by modules with at least one items body.
//! `NOVA_FROM_ITEMS_DEBUG=1` (a compile-time switch) prints every candidate
//! with the type the probe gave it.

use std::collections::HashMap;

use crate::ast::*;
use crate::diag::Diagnostic;
use crate::Span;
use crate::number_exprs::number_unset_exprs;
use crate::types::ResolvedType;

/// The hidden builder's name. `_nv_` is a compiler-reserved prefix (D487),
/// so no user binding can collide with it.
const BUILDER_PREFIX: &str = "_nv_from_items_b_";

fn debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NOVA_FROM_ITEMS_DEBUG").is_ok())
}

fn last(path: &[String]) -> Option<&str> {
    path.last().map(|s| s.as_str())
}

fn named_path(ty: &TypeRef) -> Option<&[String]> {
    match ty {
        TypeRef::Named { path, .. } => Some(path),
        _ => None,
    }
}

fn ex(kind: ExprKind, span: Span) -> Expr {
    Expr { kind, span, id: ExprId::UNSET, debug_only: false }
}

/// The name of a resolved type, for the item diagnostic; `None` for `()`
/// and for a type the checker left open.
fn type_name(rt: &ResolvedType) -> Option<String> {
    Some(match rt {
        ResolvedType::Unit | ResolvedType::Any => return None,
        ResolvedType::Scalar { signed, .. } => if *signed { "int" } else { "uint" }.into(),
        ResolvedType::Float { .. } => "float".into(),
        ResolvedType::Str => "str".into(),
        ResolvedType::Bool => "bool".into(),
        ResolvedType::Never => "never".into(),
        ResolvedType::Ptr => "ptr".into(),
        ResolvedType::TypeParam(n) => n.clone(),
        ResolvedType::TypedPtr(_, t) | ResolvedType::Readonly(t) => return type_name(t),
        ResolvedType::Named { name, .. } => name.clone(),
        ResolvedType::Array(_) | ResolvedType::FixedArray(..) => "array".into(),
        ResolvedType::Tuple(_) => "tuple".into(),
        ResolvedType::Func { .. } => "a function".into(),
        ResolvedType::Raw(_) => "raw".into(),
    })
}

/// `Builder.new(cap: 0)` — the `cap` literal is set in stage B.
fn new_call(builder: &str, ty: &TypeRef, span: Span) -> Expr {
    let func = match ty {
        TypeRef::Named { generics, .. } if !generics.is_empty() => {
            let base = ex(ExprKind::Ident(builder.to_string()), span);
            let obj = ex(ExprKind::TurboFish { base: Box::new(base), type_args: generics.clone() }, span);
            ex(ExprKind::Member { obj: Box::new(obj), name: "new".to_string() }, span)
        }
        _ => ex(ExprKind::Path(vec![builder.to_string(), "new".to_string()]), span),
    };
    ex(ExprKind::Call {
        func: Box::new(func),
        args: vec![CallArg::Named { name: "cap".to_string(), value: ex(ExprKind::IntLit(0), span) }],
        trailing: None,
    }, span)
}

/// Statements whose arms and bodies are items regions of the same builder.
fn is_control(k: &ExprKind) -> bool {
    matches!(k,
        ExprKind::If { .. } | ExprKind::IfLet { .. } | ExprKind::Match { .. }
        | ExprKind::For { .. } | ExprKind::ParallelFor { .. } | ExprKind::While { .. }
        | ExprKind::WhileLet { .. } | ExprKind::Loop { .. })
}

fn builder_group(name: &str) -> Option<usize> {
    name.strip_prefix(BUILDER_PREFIX).and_then(|n| n.parse().ok())
}

// ── what the module declares ────────────────────────────────────────────────

struct ParamSummary {
    name: String,
    has_default: bool,
    is_int: bool,
    ty: TypeRef,
}

struct FnSummary {
    /// without the `@` of an instance method
    name: String,
    owner: Option<String>,
    receiver_args: Vec<TypeRef>,
    static_: bool,
    mutable: bool,
    consume_recv: bool,
    params: Vec<ParamSummary>,
    ret: Option<String>,
    /// result type of the last parameter, when it is a function type
    last_param_ret: Option<TypeRef>,
}

#[derive(Default)]
struct Info {
    /// marked record name -> builder name (`None`: form 1, the type builds itself)
    marked: Vec<(String, Option<String>)>,
    /// marked records whose contract holds; the others keep ordinary bodies
    valid: Vec<String>,
    consume_types: Vec<String>,
    fns: Vec<FnSummary>,
    spans: Vec<(String, Span)>,
}

impl Info {
    fn collect(module: &Module) -> (Self, Vec<Diagnostic>) {
        let mut info = Info::default();
        for item in module.items.iter() {
            match item {
                Item::Type(t) => {
                    if t.consume {
                        info.consume_types.push(t.name.clone());
                    }
                    for attr in &t.attrs {
                        if let TypeAttr::FromItems(builder) = attr {
                            info.marked.push((t.name.clone(), builder.clone()));
                            info.spans.push((t.name.clone(), t.span));
                        }
                    }
                }
                Item::Fn(f) => info.fns.push(FnSummary {
                    name: f.name.trim_start_matches('@').to_string(),
                    owner: f.receiver.as_ref().map(|r| r.type_name.clone()),
                    receiver_args: f.receiver.as_ref().map(|r| r.generics.clone()).unwrap_or_default(),
                    static_: f.receiver.as_ref().map_or(false, |r| r.kind == ReceiverKind::Static),
                    mutable: f.receiver.as_ref().map_or(false, |r| r.mutable),
                    consume_recv: f.receiver.as_ref().map_or(false, |r| r.consume),
                    params: f.params.iter().map(|p| ParamSummary {
                        name: p.name.clone(),
                        has_default: p.default.is_some(),
                        is_int: named_path(&p.ty).and_then(last) == Some("int"),
                        ty: p.ty.clone(),
                    }).collect(),
                    ret: f.return_type.as_ref().and_then(named_path).and_then(last).map(str::to_string),
                    last_param_ret: f.params.last().and_then(|p| match &p.ty {
                        TypeRef::Func { return_type: Some(r), .. } => {
                            Some((**r).clone())
                        }
                        _ => None,
                    }),
                }),
                _ => {}
            }
        }
        let errors = info.check_contract(module);
        (info, errors)
    }

    /// D511 §3: checked where the type is declared, whether or not the
    /// program has an items body (the D450 rule, registry 221.1 №503 class:
    /// a marker is never ignored silently).
    fn check_contract(&mut self, module: &Module) -> Vec<Diagnostic> {
        let mut errors = Vec::new();
        let type_names: Vec<&str> = module.items.iter().filter_map(|i| match i {
            Item::Type(t) => Some(t.name.as_str()), _ => None }).collect();
        let is_record = |name: &str| module.items.iter().any(|i| matches!(i,
            Item::Type(t) if t.name == name && matches!(t.kind, TypeDeclKind::Record(_))));
        for (r, builder) in self.marked.clone() {
            let b = builder.clone().unwrap_or_else(|| r.clone());
            let span = self.spans.iter().find(|(n, _)| *n == r).map_or(Span::new(0, 0), |(_, s)| *s);
            let fail = |code: &str, msg: String| Some(Diagnostic::new(format!("[{code}] {msg}"), span));
            let members = |name: &str| self.fns.iter()
                .filter(|f| f.owner.as_deref() == Some(b.as_str()) && f.name == name).collect::<Vec<_>>();
            let error: Option<Diagnostic> = (|| {
                if !is_record(r.as_str()) {
                    return fail("E_FROM_ITEMS_TARGET", "`#from_items` applies to a record type declaration only; its argument is a builder type name: `#from_items(BuilderType)`.".into());
                }
                if let Some(bn) = &builder {
                    if !type_names.contains(&bn.as_str()) {
                        return fail("E_FROM_ITEMS_NO_BUILDER", format!(
                            "`#from_items({bn})` on type `{r}`: unknown builder type `{bn}`."));
                    }
                }
                let ctors = members("new");
                let ctor_ok = ctors.iter().all(|f| f.static_) && ctors.len() == 1
                    && ctors[0].params.iter().any(|p| p.name == "cap" && p.has_default && p.is_int)
                    && ctors[0].params.iter().all(|p| p.has_default);
                if !ctor_ok {
                    return fail("E_FROM_ITEMS_NO_CTOR", format!(
                        "type `{r}` is marked `#from_items` but has no static constructor `{b}.new(cap int = ...)` — an items body is collected through exactly ONE static constructor with a named `cap int = d` parameter (a capacity hint). Add the constructor, or remove the `#from_items` attribute."));
                }
                let pushes = members("push");
                if !pushes.iter().any(|f| !f.static_ && f.mutable && !f.consume_recv && f.params.len() == 1) {
                    return fail("E_FROM_ITEMS_NO_PUSH", format!(
                        "type `{r}` is marked `#from_items` but has no `mut @push(x T)` method — one positional parameter on a mutating receiver. Add it, or remove the attribute."));
                }
                if builder.is_some() {
                    let finishes = members("finish");
                    let returns_r = finishes.first().and_then(|f| f.ret.as_deref())
                        .map_or(false, |ret| ret == r.as_str() || (ret == "Self" && b == r));
                    if !(finishes.len() == 1 && !finishes[0].static_ && finishes[0].consume_recv && finishes[0].params.is_empty() && returns_r) {
                        return fail("E_FROM_ITEMS_NO_FINISH", format!(
                            "builder `{b}` (via `#from_items` on `{r}`) must have exactly one `consume @finish() -> {r}`."));
                    }
                }
                None
            })();
            match error {
                Some(d) => errors.push(d),
                None => self.valid.push(r),
            }
        }
        errors
    }

    /// `(record, builder)` for a declared type `View` / `ui.View`, when it is
    /// marked and its contract holds.
    fn builder_of(&self, ty: &TypeRef) -> Option<(String, String)> {
        let name = last(named_path(ty)?)?;
        if !self.valid.iter().any(|v| v == name) {
            return None;
        }
        let (_, builder) = self.marked.iter().find(|(r, _)| r == name)?;
        Some((name.to_string(), builder.clone().unwrap_or_else(|| name.to_string())))
    }

    /// D511 §5: the block bodies of the contract members stay ordinary under
    /// D40 — they say HOW the value is built, and as items bodies they would
    /// call themselves.
    fn is_contract_member(&self, f: &FnDecl) -> bool {
        let Some(recv) = &f.receiver else { return false };
        if !matches!(f.name.trim_start_matches('@'), "new" | "push" | "finish") {
            return false;
        }
        self.marked.iter().any(|(r, b)| *r == recv.type_name || b.as_deref() == Some(recv.type_name.as_str()))
    }

    fn is_consume(&self, name: &str) -> bool {
        self.consume_types.iter().any(|t| t == name)
    }

    /// The one concrete type every one-argument `push` of the builder
    /// accepts, when they all agree; `None` when a `push` is generic — then
    /// the ordinary call diagnostic decides.
    fn push_accepts(&self, ty: &TypeRef) -> Option<String> {
        let TypeRef::Named { path, generics, .. } = ty else { return None };
        let builder = last(path)?;
        let mut agreed: Option<String> = None;
        for f in self.fns.iter().filter(|f|
            f.owner.as_deref() == Some(builder) && f.name == "push" && !f.static_ && f.params.len() == 1)
        {
            let param = named_path(&f.params[0].ty)?;
            // Substitute the receiver's own parameter, not the first type
            // argument of the record. Complex shapes stay with the checker.
            let name = if let Some(i) = f.receiver_args.iter().position(|arg|
                named_path(arg) == Some(param))
            {
                last(named_path(generics.get(i)?)?)?
            } else {
                last(param)?
            }.to_string();
            match &agreed {
                None => agreed = Some(name),
                Some(a) if *a == name => {}
                Some(_) => return None,
            }
        }
        agreed
    }
}

// ── traversal context ───────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct Ctx {
    /// the items body whose items the statements of this block are
    region: Option<usize>,
    /// inside an items body: `return` is rejected here
    in_items: bool,
    /// directly inside an ordinary block (`consume X = e { … }`, `with`,
    /// `unsafe`) of an items body: a non-`()` statement is reported, not dropped
    ordinary: bool,
}

impl Ctx {
    fn plain() -> Self {
        Ctx { region: None, in_items: false, ordinary: false }
    }
    /// A nested expression of the same block: not a statement any more.
    fn inside(self) -> Self {
        Ctx { region: None, in_items: self.in_items, ordinary: false }
    }
    /// The body of an ordinary block nested in this one.
    fn ordinary(self) -> Self {
        Ctx { region: None, in_items: self.in_items, ordinary: self.in_items }
    }
}

struct Group {
    /// the record the body is collected into
    result: String,
    /// the builder's type, as written on the declaration the body belongs to
    ty: TypeRef,
}

/// One expression statement the probe has to classify.
#[derive(Clone, Copy)]
struct Cand {
    id: ExprId,
    /// the checker left the type open, and the statement is a call whose
    /// every same-named declaration returns nothing: a `()` statement
    unit_by_shape: bool,
    /// the items body the statement is an item of; `None` for a statement
    /// directly inside an ordinary block of some items body
    group: Option<usize>,
}

trait Visit {
    /// The block body of a named function. `true`: fully handled.
    fn fn_block(&mut self, f: &mut FnDecl) -> bool;
    /// A binding declaration (an item or a statement). `true`: fully handled.
    fn let_decl(&mut self, d: &mut LetDecl) -> bool;
    /// Called after the statements and the result of a block were walked.
    fn post_block(&mut self, _b: &mut Block, _ctx: Ctx) {}
    /// `true`: the statement is fully handled.
    fn stmt(&mut self, s: &mut Stmt, ctx: Ctx) -> bool;
    /// `true`: the expression is fully handled.
    fn expr(&mut self, e: &mut Expr) -> bool;
    /// A function-like body inside an expression: `fn(...) -> R { … }` and
    /// the typed trailing `fn`. `true`: fully handled.
    fn sig(&mut self, sb: &mut FnSigBody) -> bool;
    /// The single expression of a `match` arm (`p => e`) inside an items
    /// region: an arm without braces is an arm with one statement.
    fn arm_value(&mut self, _e: &mut Expr, _ctx: Ctx) {}
}

/// `Some(seed)` when the module was changed: the expression ids were issued
/// anew, and `seed` is their literal-type seed (see the end of this function).
pub fn lower_module(module: &mut Module) -> (Option<HashMap<ExprId, ResolvedType>>, Vec<Diagnostic>) {
    let (info, mut errors) = Info::collect(module);
    if info.valid.is_empty() {
        return (None, errors);
    }
    let mut mark = Mark { info: &info, groups: Vec::new(), cands: Vec::new(), errors: Vec::new() };
    for item in module.items.iter_mut() {
        item_walk(&mut mark, item);
    }
    errors.append(&mut mark.errors);
    if mark.groups.is_empty() {
        return (None, errors);
    }
    let mut probe = module.clone();
    number_unset_exprs(&mut probe);
    let probe_result = crate::types::check_module_with_expr_types(&probe);
    if debug() {
        for d in probe_result.as_ref().err().into_iter().flatten() {
            eprintln!("from_items: probe says: {}", d.message);
        }
    }
    let env = probe_result.ok();
    let resolved = env.as_ref().map(|e| e.resolved_types.clone()).unwrap_or_default();
    let by_span = env.map(|e| e.all_expr_types).unwrap_or_default();
    let debug = debug();
    for c in &mark.cands {
        if debug {
            eprintln!("from_items: cand {:?} group {:?} id={:?} all={:?}", c.id, c.group,
                resolved.get(&c.id), by_span.get(&c.id));
        }
    }
    let mut fix = Fix {
        info: &info, resolved, by_span, cands: &mark.cands, groups: &mark.groups,
        caps: vec![0; mark.groups.len()], errors: Vec::new(), pushed: 0,
    };
    for item in module.items.iter_mut() {
        item_walk(&mut fix, item);
    }
    errors.append(&mut fix.errors);
    // The new statements carry no id yet. The whole module is numbered
    // again, in one dense sequence: the ids codegen orders by must follow
    // the order of the tree. (`number_unset_exprs` would continue from 2^30,
    // and a call site numbered after every user expression takes the type
    // of another one — measured: a `VecIter` local typed as its element.)
    // Returns the literal seed of that numbering, for the caller to hand to
    // the checker in place of the seed of the first run.
    let seed = if fix.pushed > 0 {
        Some(crate::number_exprs::number_exprs(module))
    } else {
        None
    };
    (seed, errors)
}

// ── stage A: mark ───────────────────────────────────────────────────────────

struct Mark<'a> {
    info: &'a Info,
    groups: Vec<Group>,
    cands: Vec<Cand>,
    errors: Vec<Diagnostic>,
}

impl<'a> Mark<'a> {
    /// Turn `block` into an items body collected into the marked type `result`
    /// (as written on a declaration).
    fn region(&mut self, block: &mut Block, result: &TypeRef) -> bool {
        let Some((r, builder)) = self.info.builder_of(result) else { return false };
        // Form 2 is what the attribute says -- `#from_items(R)` on `R`
        // itself included: then `R` has `consume @finish() -> R`.
        let form2 = self.info.marked.iter().find(|(n, _)| *n == r).and_then(|(_, b)| b.as_ref()).is_some();
        let ty = if form2 {
            TypeRef::Named { path: vec![builder.clone()], generics: Vec::new(), span: block.span }
        } else {
            result.clone()
        };
        let group = self.groups.len();
        self.groups.push(Group { result: r, ty: ty.clone() });
        let consume = self.info.is_consume(&builder);
        w_block(self, block, Ctx { region: Some(group), in_items: true, ordinary: false });
        let name = format!("{BUILDER_PREFIX}{group}");
        let bspan = Span { start: block.span.start, end: block.span.start, file_id: block.span.file_id };
        let _ = &bspan;
        block.stmts.insert(0, Stmt::Let(LetDecl {
            thread_storage: None,
            mutable: !consume,
            pattern: Pattern::Ident { name, span: block.span, is_mut: !consume, is_consume: consume },
            ty: Some(ty.clone()),
            value: new_call(&builder, &ty, bspan),
            span: bspan,
            is_ghost: false,
            consume,
        }));
        let ident = ex(ExprKind::Ident(format!("{BUILDER_PREFIX}{group}")), bspan);
        block.trailing = Some(if form2 {
            let func = ex(ExprKind::Member { obj: Box::new(ident), name: "finish".into() }, bspan);
            Box::new(ex(ExprKind::Call { func: Box::new(func), args: Vec::new(), trailing: None }, bspan))
        } else {
            Box::new(ident)
        });
        true
    }

    /// The checker's type channels do not cover every expression in
    /// statement position (a record literal with no expected type, a call
    /// with a trailing block). For those the shape decides: a call whose
    /// every same-named declaration has no result is a `()` statement —
    /// `println(x)`, a `-> ()` function, a builtin. Anything else is
    /// treated as an item, and the caller's own check judges the `push`.
    /// The failure mode of a wrong guess is a loud call error, never a
    /// silently dropped value.
    fn unit_by_shape(&self, e: &Expr) -> bool {
        let ExprKind::Call { func, .. } = &e.kind else { return false };
        let type_of = |obj: &Expr| match &obj.kind {
            ExprKind::Ident(n) => Some(n.clone()),
            ExprKind::TurboFish { base, .. } => match &base.kind {
                ExprKind::Ident(n) => Some(n.clone()),
                _ => None,
            },
            _ => None,
        };
        let (name, owner): (String, Option<String>) = match &func.kind {
            ExprKind::Path(p) if p.len() == 2 => (p[1].clone(), Some(p[0].clone())),
            ExprKind::Path(p) if p.len() == 1 => (p[0].clone(), None),
            ExprKind::Ident(n) => (n.clone(), None),
            // A static call through a type name; an instance call has no owner.
            ExprKind::Member { obj, name } => (name.clone(), type_of(obj)),
            _ => return false,
        };
        let name = name.trim_start_matches('@').to_string();
        // A free name is compared with free functions only: a method of the
        // same name elsewhere (`skip` on an iterator) says nothing about it.
        self.info.fns.iter()
            .filter(|f| f.name == name && match &owner {
                Some(o) => f.owner.as_ref() == Some(o),
                None => f.owner.is_none(),
            })
            .all(|f| f.ret.is_none())
    }

    /// A slot (D511 §2 item 3): the parameterless block after `)` of a call
    /// (D43), when the callee is the one free function of that name and its
    /// last parameter is a function returning a marked type.
    fn slot(&mut self, call_func: &Expr, block: &mut Block) -> bool {
        let name = match &call_func.kind {
            ExprKind::Ident(n) => Some(n.clone()),
            ExprKind::Path(p) if p.len() == 1 => Some(p[0].clone()),
            _ => None,
        };
        let Some(name) = name else { return false };
        let mut callees = self.info.fns.iter().filter(|f| f.owner.is_none() && f.name == name);
        let (callee, ambiguous) = (callees.next(), callees.next().is_some());
        if ambiguous {
            return false;
        }
        let Some(ret) = callee.and_then(|f| f.last_param_ret.clone()) else { return false };
        self.region(block, &ret)
    }
}

impl<'a> Visit for Mark<'a> {
    fn fn_block(&mut self, f: &mut FnDecl) -> bool {
        let Some(ret) = &f.return_type else { return false };
        if self.info.is_contract_member(f) || self.info.builder_of(ret).is_none() {
            return false;
        }
        let ret = ret.clone();
        let FnBody::Block(b) = &mut f.body else { return false };
        let ret = ret.clone();
        self.region(b, &ret);
        true
    }

    fn let_decl(&mut self, d: &mut LetDecl) -> bool {
        let (Some(ty), ExprKind::Block(_)) = (&d.ty, &d.value.kind) else { return false };
        if self.info.builder_of(ty).is_none() {
            return false;
        }
        let ty = ty.clone();
        let ExprKind::Block(b) = &mut d.value.kind else { unreachable!() };
        self.region(b, &ty);
        true
    }

    /// The result expression of an items region is an item like any other,
    /// unless it is a control structure (its arms share the builder). It
    /// becomes a statement; the value of the body is the builder (§4 item 4).
    fn post_block(&mut self, b: &mut Block, ctx: Ctx) {
        let Some(group) = ctx.region else { return };
        if let Some(tail) = b.trailing.take() {
            if !is_control(&tail.kind) && !matches!(tail.kind, ExprKind::Block(_)) {
                self.cands.push(Cand { id: tail.id, unit_by_shape: self.unit_by_shape(&tail), group: Some(group) });
            }
            b.stmts.push(Stmt::Expr(*tail));
        }
    }

    fn stmt(&mut self, s: &mut Stmt, ctx: Ctx) -> bool {
        match s {
            Stmt::Expr(e) => match &e.kind {
                // Arms and loop bodies are items regions: walked with this context.
                k if is_control(k) => false,
                // A plain nested block is part of the same region; an
                // `unsafe` one stays ordinary and is judged like a `with`.
                ExprKind::Block(b) if !b.is_unsafe => false,
                // Nested functions own their `return`s and their bodies.
                ExprKind::Lambda { .. } | ExprKind::ClosureLight { .. } | ExprKind::ClosureFull(_)
                | ExprKind::HandlerLit { .. } => false,
                _ => {
                    if ctx.region.is_some() || ctx.ordinary {
                        self.cands.push(Cand { id: e.id, unit_by_shape: self.unit_by_shape(e), group: ctx.region });
                    }
                    // A candidate may still hold an items body (a slot call,
                    // a typed initializer).
                    w_expr(self, e, ctx.inside());
                    true
                }
            },
            Stmt::Let(d) => self.let_decl(d),
            Stmt::Return { span, .. } => {
                if ctx.in_items {
                    self.errors.push(Diagnostic::new(
                        "[E_FROM_ITEMS_RETURN] `return <expr>` is not allowed in an items body: the value of the body is all pushed items. Use `if`/`else`, or an expression body `=> expr`.",
                        *span));
                }
                false
            }
            _ => false,
        }
    }

    fn expr(&mut self, e: &mut Expr) -> bool {
        if let ExprKind::Call { trailing, .. } = &mut e.kind {
            if let Some(Trailing::Block(_)) = trailing.as_mut() {
                let ExprKind::Call { func, trailing, .. } = &mut e.kind else { unreachable!() };
                let Some(Trailing::Block(b)) = trailing.as_mut() else { unreachable!() };
                return self.slot(func, b);
            }
        }
        false
    }

    fn arm_value(&mut self, e: &mut Expr, ctx: Ctx) {
        // A control structure as the arm is a statement, not an item: its
        // own arms carry the items.
        if is_control(&e.kind) {
            return;
        }
        if let Some(group) = ctx.region {
            self.cands.push(Cand { id: e.id, unit_by_shape: self.unit_by_shape(e), group: Some(group) });
        }
    }

    fn sig(&mut self, sb: &mut FnSigBody) -> bool {
        if let (Some(ret), FnBody::Block(b)) = (&sb.return_type, &mut sb.body) {
            if self.info.builder_of(ret).is_some() {
                let ret = ret.clone();
                self.region(b, &ret);
                return true;
            }
        }
        false
    }
}

// ── stage B: resolve ────────────────────────────────────────────────────────

struct Fix<'a> {
    info: &'a Info,
    resolved: HashMap<ExprId, ResolvedType>,
    /// the checker's type of every walked expression (`ModuleEnv::all_expr_types`)
    by_span: HashMap<ExprId, TypeRef>,
    cands: &'a [Cand],
    groups: &'a [Group],
    caps: Vec<i64>,
    errors: Vec<Diagnostic>,
    pushed: usize,
}

impl<'a> Fix<'a> {
    fn cand(&self, id: ExprId) -> Option<Cand> {
        self.cands.iter().copied().find(|c| c.id == id)
    }

    fn wrap(&mut self, e: &mut Expr, g: usize) {
        let span = e.span;
        let recv = ex(ExprKind::Ident(format!("{BUILDER_PREFIX}{g}")), span);
        let func = ex(ExprKind::Member { obj: Box::new(recv), name: "push".into() }, span);
        let arg = std::mem::replace(e, ex(ExprKind::UnitLit, span));
        e.kind = ExprKind::Call { func: Box::new(func), args: vec![CallArg::Item(arg)], trailing: None };
        e.id = ExprId::UNSET;
        self.caps[g] += 1;
        self.pushed += 1;
    }

    fn ty_name(&self, c: Cand) -> Option<String> {
        if let Some(rt) = self.resolved.get(&c.id) {
            return type_name(rt);
        }
        let ty = self.by_span.get(&c.id)?.strip_modifiers();
        match ty {
            TypeRef::Unit(_) => None,
            TypeRef::Named { path, .. } => last(path).map(str::to_string),
            _ => Some("a value".into()),
        }
    }

    /// D511 §5: a statement with a value directly inside an ordinary block
    /// (`consume X = e { … }`, `with`, `unsafe`) of an items body.
    fn ordinary_error(&mut self, e: &Expr, ty: &str) {
        self.errors.push(Diagnostic::new(format!(
            "[E_FROM_ITEMS_ITEM_TYPE] this statement has type `{ty}` and is not an item: it stands directly in an ordinary block of an items body (`#from_items`), which cannot add items. Make it `()`, or bind it: `ro _ = expr`."),
            e.span));
    }

    /// Classify one candidate and turn an item into `push`. `true`: the
    /// expression was a candidate (nested items bodies are resolved inside
    /// whatever it became).
    fn resolve(&mut self, e: &mut Expr) -> bool {
        let Some(c) = self.cand(e.id) else { return false };
        let Some(ty) = self.ty_name(c) else {
            // Type unknown to the checker's channels: the shape decides
            // (`Mark::unit_by_shape`).
            if c.unit_by_shape { return false }
            let Some(g) = c.group else {
                self.ordinary_error(e, "a value");
                w_expr(self, e, Ctx::plain());
                return true;
            };
            self.wrap(e, g);
            w_expr(self, e, Ctx::plain());
            return true;
        };
        let Some(g) = c.group else {
            self.ordinary_error(e, &ty);
            w_expr(self, e, Ctx::plain());
            return true;
        };
        let group = &self.groups[g];
        // D511 §5: a `with` block (`unsafe { … }` included) stays ordinary —
        // its value is not an item, and it cannot add one.
        if matches!(e.kind, ExprKind::With { .. })
            || matches!(&e.kind, ExprKind::Block(b) if b.is_unsafe)
        {
            self.ordinary_error(e, &ty);
            w_expr(self, e, Ctx::plain());
            return true;
        }
        if self.info.push_accepts(&group.ty).map_or(false, |accepted| accepted != ty) {
            self.item_type_error(e, &group.result, &ty);
            w_expr(self, e, Ctx::plain());
            return true;
        }
        self.wrap(e, g);
        w_expr(self, e, Ctx::plain());
        true
    }

    fn item_type_error(&mut self, e: &Expr, result: &str, ty: &str) {
        self.errors.push(Diagnostic::new(format!(
            "[E_FROM_ITEMS_ITEM_TYPE] this statement has type `{ty}` and is not an item: the body is collected into `{result}` (`#from_items`). Make it `{result}`, or bind it: `ro _ = expr`."),
            e.span));
    }
}

impl<'a> Visit for Fix<'a> {
    fn fn_block(&mut self, f: &mut FnDecl) -> bool {
        match &mut f.body {
            FnBody::Block(b) => w_block(self, b, Ctx::plain()),
            _ => return false,
        }
        true
    }

    fn let_decl(&mut self, d: &mut LetDecl) -> bool {
        match &mut d.value.kind {
            ExprKind::Block(b) => w_block(self, b, Ctx::plain()),
            _ => return false,
        }
        true
    }

    fn post_block(&mut self, b: &mut Block, _ctx: Ctx) {
        // A block stage A turned into an items body starts with its hidden
        // builder: set the `cap` hint to the number of items just found.
        let group = match b.stmts.first() {
            Some(Stmt::Let(LetDecl { pattern: Pattern::Ident { name, .. }, .. })) => builder_group(name),
            _ => None,
        };
        let Some(g) = group else { return };
        if let Some(Stmt::Let(LetDecl { value, .. })) = b.stmts.first_mut() {
            if let ExprKind::Call { args, .. } = &mut value.kind {
                if let Some(CallArg::Named { value, .. }) = args.first_mut() {
                    value.kind = ExprKind::IntLit(self.caps[g]);
                }
            }
        }
    }

    fn stmt(&mut self, s: &mut Stmt, _ctx: Ctx) -> bool {
        let Stmt::Expr(e) = s else { return false };
        self.resolve(e)
    }

    fn arm_value(&mut self, e: &mut Expr, _ctx: Ctx) {
        self.resolve(e);
    }

    fn expr(&mut self, _e: &mut Expr) -> bool {
        false
    }

    fn sig(&mut self, _sb: &mut FnSigBody) -> bool {
        false
    }
}

// ── shared traversal ────────────────────────────────────────────────────────

fn item_walk(v: &mut impl Visit, item: &mut Item) {
    match item {
        Item::Fn(f) => {
            if v.fn_block(f) { return }
            match &mut f.body {
                FnBody::Expr(e) => w_expr(v, e, Ctx::plain()),
                FnBody::Block(b) => w_block(v, b, Ctx::plain()),
                FnBody::External => {}
            }
        }
        Item::Let(d) => { if !v.let_decl(d) { w_expr(v, &mut d.value, Ctx::plain()) } }
        Item::Const(c) => w_expr(v, &mut c.value, Ctx::plain()),
        Item::Test(t) => w_block(v, &mut t.body, Ctx::plain()),
        Item::Bench(b) => {
            for s in b.setup.iter_mut() { w_stmt(v, s, Ctx::plain()) }
            w_block(v, &mut b.measure_body, Ctx::plain());
            for s in b.teardown.iter_mut() { w_stmt(v, s, Ctx::plain()) }
        }
        Item::Lemma(LemmaDecl { body, .. }) => match body {
            FnBody::Expr(e) => w_expr(v, e, Ctx::plain()),
            FnBody::Block(b) => w_block(v, b, Ctx::plain()),
            FnBody::External => {}
        },
        Item::Type(t) => for ac in &mut t.assoc_consts { w_expr(v, &mut ac.value, Ctx::plain()) },
    }
}

fn w_stmt(v: &mut impl Visit, s: &mut Stmt, ctx: Ctx) {
    if v.stmt(s, ctx) { return }
    match s {
        Stmt::Let(d) => { if !v.let_decl(d) { w_expr(v, &mut d.value, ctx.inside()) } }
        Stmt::Const(d) => w_expr(v, &mut d.value, ctx.inside()),
        Stmt::Expr(e) => w_expr(v, e, ctx),
        Stmt::Assign { target, value, .. } => { w_expr(v, target, ctx.inside()); w_expr(v, value, ctx.inside()) }
        Stmt::TupleAssign { lhs, rhs, .. } => {
            for e in lhs.iter_mut().chain(rhs.iter_mut()) { w_expr(v, e, ctx.inside()) }
        }
        Stmt::Return { value, .. } => if let Some(x) = value { w_expr(v, x, ctx.inside()) },
        Stmt::Throw { value, .. } => w_expr(v, value, ctx.inside()),
        Stmt::Defer { body, .. } => w_expr(v, body, ctx.inside()),
        Stmt::ConsumeScope { init, body, .. } => {
            w_expr(v, init, ctx.inside());
            w_block(v, body, ctx.ordinary());
        }
        Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => w_expr(v, expr, ctx.inside()),
        Stmt::Break { value, .. } => if let Some(x) = value { w_expr(v, x, ctx.inside()) },
        Stmt::Continue(_) => {}
        Stmt::Apply { args, .. } => for e in args.iter_mut() { w_expr(v, e, ctx.inside()) },
        Stmt::Calc { steps, .. } => for st in steps.iter_mut() { w_expr(v, &mut st.expr, ctx.inside()) },
        Stmt::ConsumeReceiver(_) | Stmt::Reveal { .. } => {}
    }
}

fn w_block(v: &mut impl Visit, b: &mut Block, ctx: Ctx) {
    let ctx = if b.is_unsafe { ctx.ordinary() } else { ctx };
    for s in b.stmts.iter_mut() { w_stmt(v, s, ctx) }
    if let Some(t) = b.trailing.as_mut() { w_expr(v, t, ctx) }
    v.post_block(b, ctx);
}

fn w_expr(v: &mut impl Visit, e: &mut Expr, ctx: Ctx) {
    if v.expr(e) { return }
    let inner = ctx.inside();
    match &mut e.kind {
        ExprKind::MapLit { elems, .. } => for me in elems.iter_mut() {
            match me {
                MapElem::Pair(k, val) => { w_expr(v, k, inner); w_expr(v, val, inner) }
                MapElem::Spread(x) => w_expr(v, x, inner),
            }
        },
        ExprKind::ArrayLit(elems) => for el in elems.iter_mut() {
            match el { ArrayElem::Item(x) | ArrayElem::Spread(x) => w_expr(v, x, inner) }
        },
        ExprKind::TupleLit(elems) => for x in elems.iter_mut() { w_expr(v, x, inner) },
        ExprKind::RecordLit { fields, .. } => for f in fields.iter_mut() {
            if let Some(val) = &mut f.value { w_expr(v, val, inner) }
        },
        ExprKind::Call { func, args, trailing } => {
            w_expr(v, func, inner);
            for a in args.iter_mut() {
                match a {
                    CallArg::Item(x) | CallArg::Spread(x) => w_expr(v, x, inner),
                    CallArg::Named { value, .. } => w_expr(v, value, inner),
                }
            }
            if let Some(t) = trailing.as_mut() { w_trailing(v, t) }
        }
        ExprKind::TurboFish { base, .. } => w_expr(v, base, inner),
        ExprKind::Try(x) | ExprKind::Bang(x) | ExprKind::RefArg(x) => w_expr(v, x, inner),
        ExprKind::Coalesce(a, b) => { w_expr(v, a, inner); w_expr(v, b, inner) }
        ExprKind::As(x, _) | ExprKind::Is(x, _) => w_expr(v, x, inner),
        ExprKind::Binary { left, right, .. } => { w_expr(v, left, inner); w_expr(v, right, inner) }
        ExprKind::Unary { operand, .. } => w_expr(v, operand, inner),
        ExprKind::Member { obj, .. } => w_expr(v, obj, inner),
        ExprKind::Index { obj, index } => { w_expr(v, obj, inner); w_expr(v, index, inner) }
        ExprKind::If { cond, then, else_ } => {
            w_expr(v, cond, inner);
            w_block(v, then, ctx);
            if let Some(eb) = else_ { w_else(v, eb, ctx) }
        }
        ExprKind::IfLet { scrutinee, guard, then, else_, .. } => {
            w_expr(v, scrutinee, inner);
            if let Some(g) = guard { w_expr(v, g, inner) }
            w_block(v, then, ctx);
            if let Some(eb) = else_ { w_else(v, eb, ctx) }
        }
        ExprKind::Match { scrutinee, arms } => {
            w_expr(v, scrutinee, inner);
            for arm in arms.iter_mut() {
                if let Some(g) = &mut arm.guard { w_expr(v, g, inner) }
                match &mut arm.body {
                    MatchArmBody::Expr(x) => {
                        // A control structure as the arm (`p => match q { … }`)
                        // is walked like a statement: its arms share the builder.
                        let control = is_control(&x.kind);
                        v.arm_value(x, ctx);
                        w_expr(v, x, if control { ctx } else { inner });
                    }
                    MatchArmBody::Block(b) => w_block(v, b, ctx),
                }
            }
        }
        ExprKind::For { iter, body, .. } | ExprKind::ParallelFor { iter, body, .. } => {
            w_expr(v, iter, inner);
            w_block(v, body, ctx);
        }
        ExprKind::While { cond, body, .. } => { w_expr(v, cond, inner); w_block(v, body, ctx) }
        ExprKind::WhileLet { scrutinee, body, .. } => { w_expr(v, scrutinee, inner); w_block(v, body, ctx) }
        ExprKind::Loop { body, .. } => w_block(v, body, ctx),
        ExprKind::Block(b) => w_block(v, b, ctx),
        ExprKind::Spawn(x) => w_expr(v, x, inner),
        ExprKind::Detach(b) | ExprKind::Blocking(b) => w_block(v, b, Ctx::plain()),
        ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
            w_block(v, body, Ctx::plain());
            if let Some(c) = cancel { w_expr(v, c, inner) }
            if let Some(d) = deadline { w_expr(v, &mut d.expr, inner) }
            if let Some(o) = on_timeout { w_expr(v, o, inner) }
        }
        ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => w_block(v, body, ctx),
        ExprKind::Throw(x) => w_expr(v, x, inner),
        ExprKind::Interrupt(opt) => if let Some(x) = opt { w_expr(v, x, inner) },
        ExprKind::CoalesceReturnFallback(opt) => if let Some(x) = opt { w_expr(v, x, inner) },
        ExprKind::Range { start, end, .. } => {
            if let Some(s) = start { w_expr(v, s, inner) }
            if let Some(en) = end { w_expr(v, en, inner) }
        }
        ExprKind::InterpolatedStr { parts } => for p in parts.iter_mut() {
            if let InterpStrPart::Expr { expr: x, .. } = p { w_expr(v, x, inner) }
        },
        ExprKind::TaggedTemplate { args, .. } => for x in args.iter_mut() { w_expr(v, x, inner) },
        ExprKind::Lambda { body, .. } => w_expr(v, body, Ctx::plain()),
        ExprKind::ClosureLight { body, .. } => w_closure_body(v, body, Ctx::plain()),
        ExprKind::ClosureFull(sb) => w_sig(v, sb),
        ExprKind::With { bindings, body } => {
            for b in bindings.iter_mut() { w_expr(v, &mut b.handler, inner) }
            w_block(v, body, ctx.ordinary());
        }
        ExprKind::HandlerLit { methods, .. } | ExprKind::ProtocolLit { methods, .. } => {
            for m in methods.iter_mut() {
                match &mut m.body {
                    HandlerMethodBody::Expr(x) => w_expr(v, x, Ctx::plain()),
                    HandlerMethodBody::Block(b) => w_block(v, b, Ctx::plain()),
                }
            }
        }
        ExprKind::Select { arms } => for arm in arms.iter_mut() {
            match &mut arm.op {
                SelectOp::Recv { chan, .. } => w_expr(v, chan, inner),
                SelectOp::Send { chan, value } => { w_expr(v, chan, inner); w_expr(v, value, inner) }
                SelectOp::Default => {}
            }
            if let Some(g) = &mut arm.guard { w_expr(v, g, inner) }
            w_block(v, &mut arm.body, Ctx::plain());
        }
        ExprKind::Forall { body, .. } | ExprKind::Exists { body, .. } => w_expr(v, body, inner),
        ExprKind::Ident(_) | ExprKind::Path(_) | ExprKind::SelfAccess | ExprKind::IntLit(_)
        | ExprKind::FloatLit(_) | ExprKind::BoolLit(_) | ExprKind::StrLit(_) | ExprKind::CharLit(_)
        | ExprKind::UnitLit | ExprKind::HexBlobLit(_) | ExprKind::NullPtrLit => {}
    }
}

fn w_else(v: &mut impl Visit, eb: &mut ElseBranch, ctx: Ctx) {
    match eb {
        ElseBranch::Block(b) => w_block(v, b, ctx),
        ElseBranch::If(x) => w_expr(v, x, ctx),
    }
}

fn w_closure_body(v: &mut impl Visit, body: &mut ClosureBody, ctx: Ctx) {
    match body {
        ClosureBody::Expr(x) => w_expr(v, x, ctx),
        ClosureBody::Block(b) => w_block(v, b, ctx),
    }
}

fn w_trailing(v: &mut impl Visit, t: &mut Trailing) {
    match t {
        // The block after `)` is a closure body (D43); it is an items body
        // only through `Visit::expr`, which has already handled a slot.
        Trailing::Block(b) => w_block(v, b, Ctx::plain()),
        Trailing::LegacyBlockWithParams(tb) => w_block(v, &mut tb.body, Ctx::plain()),
        Trailing::Fn(sb) => w_sig(v, sb),
    }
}

fn w_sig(v: &mut impl Visit, sb: &mut FnSigBody) {
    if v.sig(sb) { return }
    match &mut sb.body {
        FnBody::Expr(x) => w_expr(v, x, Ctx::plain()),
        FnBody::Block(b) => w_block(v, b, Ctx::plain()),
        FnBody::External => {}
    }
}
