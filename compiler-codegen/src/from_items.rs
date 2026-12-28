//! D511 and D516: `#from_items` on records and protocol method requirements.
//!
//! A block whose declared type is a record marked `#from_items` (or
//! `#from_items(B)`) is an *items body*: every expression statement of the
//! block becomes an item, passed to `push` on a hidden builder. This pass is
//! the expansion D511 §4 describes as text the user could have written.
//! A D516 requirement supplies the same explicit builder for its own
//! implementing block without marking the result type.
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
//! 1. **Mark** (stage A): overloaded slots first consult the D84 call targets.
//!    The contract is checked here and every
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

mod requirements;
use std::collections::HashMap;
use requirements::{Inheritance, Rule};
use crate::ast::*;
use crate::diag::Diagnostic;
use crate::Span;
use crate::number_exprs::number_unset_exprs;
use crate::types::ResolvedType;

pub(crate) fn target_error(span: Span) -> Diagnostic {
    Diagnostic::new("[E_FROM_ITEMS_TARGET] Use #from_items or #from_items(Builder) on a record, or #from_items(Builder) on a protocol method requirement.", span)
}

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
    variadic: bool,
    is_int: bool,
    ty: TypeRef,
}

struct FnSummary {
    span: Span,
    /// without the `@` of an instance method
    name: String,
    owner: Option<String>,
    /// Index of the receiver parameter used directly as the item type.
    push_item_param: Option<usize>,
    static_: bool,
    mutable: bool,
    consume_recv: bool,
    params: Vec<ParamSummary>,
    ret: Option<String>,
    return_type: Option<TypeRef>,
}

/// D511 §3: bind by the push receiver's parameter order, not by a
/// conventional name such as T or by the record declaration's spelling.
fn push_item_param(f: &FnDecl) -> Option<usize> {
    if f.name.trim_start_matches('@') != "push" {
        return None;
    }
    let [param] = f.params.as_slice() else { return None };
    let TypeRef::Named { path, generics, .. } = &param.ty else { return None };
    if path.len() != 1 || !generics.is_empty() {
        return None;
    }
    f.receiver.as_ref()?.generics.iter().position(|p| named_path(p) == Some(path))
}

impl FnSummary {
    fn slot_result(&self) -> Option<&TypeRef> {
        match &self.params.last()?.ty {
            TypeRef::Func { params, return_type, .. } if params.is_empty() => return_type.as_deref(),
            _ => None,
        }
    }

    fn is_ctor(&self) -> bool {
        self.static_ && self.params.iter().any(|p| p.name == "cap" && p.is_int)
            && self.params.iter().all(|p| p.has_default && !p.variadic)
    }

    fn is_push(&self) -> bool {
        !self.static_ && self.mutable && !self.consume_recv
            && matches!(&self.params[..], [p] if !p.has_default && !p.variadic)
    }

    fn is_finish(&self) -> bool {
        !self.static_ && self.consume_recv && self.params.is_empty()
    }
}

#[derive(Default)]
struct Info {
    inherited: Inheritance,
    /// marked record name -> builder name (`None`: form 1, the type builds itself)
    marked: Vec<(String, Option<String>, Span)>,
    /// marked records whose contract holds; the others keep ordinary bodies
    valid: Vec<String>,
    consume_types: Vec<String>,
    fns: Vec<FnSummary>,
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
                            info.marked.push((t.name.clone(), builder.clone(), t.span));
                        }
                    }
                }
                Item::Fn(f) => info.fns.push(FnSummary {
                    span: f.span,
                    name: f.name.trim_start_matches('@').to_string(),
                    owner: f.receiver.as_ref().map(|r| r.type_name.clone()),
                    push_item_param: push_item_param(f),
                    static_: f.receiver.as_ref().map_or(false, |r| r.kind == ReceiverKind::Static),
                    mutable: f.receiver.as_ref().map_or(false, |r| r.mutable),
                    consume_recv: f.receiver.as_ref().map_or(false, |r| r.consume),
                    params: f.params.iter().map(|p| ParamSummary {
                        name: p.name.clone(),
                        has_default: p.default.is_some(),
                        variadic: p.is_variadic,
                        is_int: named_path(&p.ty).and_then(last) == Some("int"),
                        ty: p.ty.clone(),
                    }).collect(),
                    return_type: f.return_type.clone(),
                    ret: f.return_type.as_ref().and_then(named_path).and_then(last).map(str::to_string),
                }),
                _ => {}
            }
        }
        let mut errors = info.check_contract(module);
        info.inherited = Inheritance::collect(module, &info, &mut errors);
        (info, errors)
    }

    /// D511 §3: checked where the type is declared, whether or not the
    /// program has an items body (the D450 rule, registry 221.1 №503 class:
    /// a marker is never ignored silently).
    fn check_contract(&mut self, module: &Module) -> Vec<Diagnostic> {
        let mut errors = Vec::new();
        let type_names: Vec<&str> = module.items.iter().filter_map(|i| match i {
            Item::Type(t) => Some(t.name.as_str()), _ => None }).collect();
        // #2634: peers in a folder share a declaration namespace. A second
        // module may independently implement the same builder spelling.
        let owner = |span: Span| module.peer_files.iter()
            .find(|p| p.file_id == span.file_id)
            .map_or(module.name.as_slice(), |p| p.module_name.as_slice());
        for (r, builder, span) in self.marked.clone() {
            let b = builder.clone().unwrap_or_else(|| r.clone());
            let local_builder = module.items.iter().any(|i| matches!(i,
                Item::Type(t) if t.name == b && owner(t.span) == owner(span)));
            let fail = |code: &str, msg: String| Some(Diagnostic::new(format!("[{code}] {msg}"), span));
            let members = |name: &str| self.fns.iter()
                .filter(|f| f.owner.as_deref() == Some(b.as_str()) && f.name == name)
                .filter(|f| !local_builder || owner(f.span) == owner(span)).collect::<Vec<_>>();
            let error: Option<Diagnostic> = (|| {
                if !module.items.iter().any(|i| matches!(i, Item::Type(t)
                    if t.span == span && matches!(t.kind, TypeDeclKind::Record(_)))) {
                    return Some(target_error(span));
                }
                if let Some(bn) = &builder {
                    if !type_names.contains(&bn.as_str()) {
                        return fail("E_FROM_ITEMS_NO_BUILDER", format!(
                            "`#from_items({bn})` on type `{r}`: unknown builder type `{bn}`."));
                    }
                }
                let ctors = members("new");
                let ctor_ok = matches!(&ctors[..], [ctor] if ctor.is_ctor());
                if !ctor_ok {
                    return fail("E_FROM_ITEMS_NO_CTOR", format!(
                        "type `{r}` is marked `#from_items` but has no static constructor `{b}.new(cap int = ...)` — an items body is collected through exactly ONE static constructor with a named `cap int = d` parameter (a capacity hint). Add the constructor, or remove the `#from_items` attribute."));
                }
                let pushes = members("push");
                if !pushes.iter().any(|f| f.is_push()) {
                    return fail("E_FROM_ITEMS_NO_PUSH", format!(
                        "type `{r}` is marked `#from_items` but has no `mut @push(x T)` method — one positional parameter on a mutating receiver. Add it, or remove the attribute."));
                }
                if builder.is_some() {
                    let finishes = members("finish");
                    let returns_r = finishes.first().and_then(|f| f.ret.as_deref())
                        .map_or(false, |ret| ret == r.as_str() || (ret == "Self" && b == r));
                    if !(finishes.len() == 1 && finishes[0].is_finish() && returns_r) {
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
        let (_, builder, _) = self.marked.iter().find(|(r, _, _)| r == name)?;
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
        self.inherited.contract_types.contains(&recv.type_name)
            || self.marked.iter().any(|(r, b, _)| *r == recv.type_name || b.as_deref() == Some(recv.type_name.as_str()))
    }

    fn is_consume(&self, name: &str) -> bool {
        self.consume_types.iter().any(|t| t == name)
    }

    /// The one concrete type every one-argument `push` of the builder
    /// accepts after receiver substitution. If there is no single named
    /// type to compare, leave the decision to ordinary call checking.
    fn push_accepts(&self, ty: &TypeRef) -> Option<String> {
        let TypeRef::Named { path, generics, .. } = ty else { return None };
        let builder = last(path)?;
        let mut agreed: Option<String> = None;
        for f in self.fns.iter().filter(|f|
            f.owner.as_deref() == Some(builder) && f.name == "push" && !f.static_ && f.params.len() == 1)
        {
            let item = match f.push_item_param {
                Some(i) => generics.get(i)?,
                None => &f.params[0].ty,
            };
            let name = last(named_path(item)?)?.to_string();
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
pub(crate) struct Ctx {
    /// the items body whose items the statements of this block are
    region: Option<usize>,
    /// inside an items body: `return` is rejected here
    in_items: bool,
    /// directly inside an ordinary block (`consume X = e { … }`, `with`,
    /// `unsafe`) of an items body: a non-`()` statement is reported, not dropped
    ordinary: bool,
}

impl Ctx {
    pub(crate) fn plain() -> Self {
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
    /// Common item type after applying this builder's receiver arguments.
    accepted: Option<String>,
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

pub(crate) trait Visit {
    /// The block body of a named function. `true`: fully handled.
    fn fn_block(&mut self, f: &mut FnDecl) -> bool;
    fn protocol_block(&mut self, _proto: &str, _name: &str, _arity: usize, _block: &mut Block) -> bool { false }
    /// A binding declaration (an item or a statement). `true`: fully handled.
    fn let_decl(&mut self, d: &mut LetDecl) -> bool;
    /// D532: lexical scope for local bindings that shadow descriptors.
    fn pre_block(&mut self) {}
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
    if info.valid.is_empty() && info.inherited.rules.is_empty() {
        return (None, errors);
    }
    // A name alone suffices only for a unique free declaration. Pay for
    // the pre-expansion walk only if a marked slot has a namesake.
    let mut counts = HashMap::new();
    for f in info.fns.iter().filter(|f| f.owner.is_none()) {
        *counts.entry(&f.name).or_insert(0usize) += 1;
    }
    let overloaded = info.fns.iter().any(|f| f.owner.is_none() && counts[&f.name] > 1
        && f.slot_result().and_then(|ty| info.builder_of(ty)).is_some());
    let callees = if overloaded { crate::types::resolve_items_callees(module) } else { HashMap::new() };
    let mut mark = Mark { info: &info, callees, groups: Vec::new(), cands: Vec::new(), errors: Vec::new() };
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
        resolved, by_span, cands: &mark.cands, groups: &mark.groups,
        caps: vec![0; mark.groups.len()], errors: Vec::new(),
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
    // Even an empty region added a constructor and possibly a finish call.
    if !info.inherited.rules.is_empty() {
        requirements::sync_defaults(module);
    }
    (Some(crate::number_exprs::number_exprs(module)), errors)
}

// ── stage A: mark ───────────────────────────────────────────────────────────

struct Mark<'a> {
    callees: HashMap<ExprId, Span>,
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
        let form2 = self.info.marked.iter().find(|(n, _, _)| *n == r).and_then(|(_, b, _)| b.as_ref()).is_some();
        self.collect_region(block, r, builder, (!form2).then_some(result))
    }

    fn inherited_region(&mut self, block: &mut Block, rule: &Rule) -> bool {
        self.collect_region(block, rule.result.clone(), rule.builder.clone(), None)
    }

    fn collect_region(&mut self, block: &mut Block, r: String, builder: String, implicit: Option<&TypeRef>) -> bool {
        let form2 = implicit.is_none();
        let ty = implicit.cloned().unwrap_or_else(|| TypeRef::Named {
            path: vec![builder.clone()], generics: Vec::new(), span: block.span,
        });
        let group = self.groups.len();
        self.groups.push(Group { result: r, accepted: self.info.push_accepts(&ty) });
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

    // #2637: when the probe lacks a type for factory().method(x), a
    // free function of the same name cannot establish that method's result.
    // Require agreement on the factory result and inspect only its methods.
    fn factory_method_is_unit(&self, obj: &Expr, name: &str) -> Option<bool> {
        let ExprKind::Call { func, .. } = &obj.kind else { return None };
        let ExprKind::Ident(factory) = &func.unwrap_turbofish().kind else { return None };
        let mut factories = self.info.fns.iter().filter(|f| {
            f.owner.is_none() && &f.name == factory
        });
        let owner = factories.next()?.ret.as_ref()?;
        if !factories.all(|f| f.ret.as_ref() == Some(owner)) { return None }
        let mut methods = self.info.fns.iter().filter(|f| {
            f.owner.as_ref() == Some(owner) && !f.static_ && f.name == name.trim_start_matches('@')
        }).peekable();
        methods.peek()?;
        Some(methods.all(|f| {
            f.return_type.as_ref().is_none_or(|t| matches!(t.strip_modifiers(), TypeRef::Unit(_)))
        }))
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
            ExprKind::Member { obj, name } => {
                if let Some(unit) = self.factory_method_is_unit(obj, name) {
                    return unit;
                }
                (name.clone(), type_of(obj))
            }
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

    /// Keep the complete result type, including type arguments. The
    /// explicit arguments select the declaration before the body is built.
    fn slot(&self, id: ExprId, func: &Expr) -> Option<TypeRef> {
        let name = match &func.unwrap_turbofish().kind {
            ExprKind::Ident(n) => n,
            ExprKind::Path(p) if p.len() == 1 => &p[0],
            _ => return None,
        };
        let mut candidates = self.info.fns.iter().filter(|f| f.owner.is_none() && &f.name == name);
        let callee = if let Some(span) = self.callees.get(&id) {
            candidates.find(|f| f.span == *span)?
        } else {
            let only = candidates.next()?;
            if candidates.next().is_some() { return None; }
            only
        };
        let ty = callee.slot_result()?;
        self.info.builder_of(ty)?;
        Some(ty.clone())
    }
}

impl<'a> Visit for Mark<'a> {
    fn fn_block(&mut self, f: &mut FnDecl) -> bool {
        if self.info.is_contract_member(f) { return false }
        let FnBody::Block(b) = &mut f.body else { return false };
        if let Some(rule) = self.info.inherited.methods.get(&f.span) {
            return self.inherited_region(b, rule);
        }
        f.return_type.as_ref().is_some_and(|ret| self.region(b, ret))
    }

    fn protocol_block(&mut self, proto: &str, name: &str, arity: usize, b: &mut Block) -> bool {
        let Some(rule) = self.info.inherited.lookup(proto, name, arity) else { return false };
        self.inherited_region(b, rule)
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
        if let ExprKind::Call { func, args, trailing: Some(Trailing::Block(b)) } = &mut e.kind {
            let Some(ty) = self.slot(e.id, func) else { return false };
            // Handling the block consumes the visit. A nested slot can
            // also occur in an explicit argument of this call.
            w_expr(self, func, Ctx::plain());
            for arg in args {
                match arg {
                    CallArg::Item(x) | CallArg::Spread(x) | CallArg::Named { value: x, .. } =>
                        w_expr(self, x, Ctx::plain()),
                }
            }
            return self.region(b, &ty);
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
    resolved: HashMap<ExprId, ResolvedType>,
    /// the checker's type of every walked expression (`ModuleEnv::all_expr_types`)
    by_span: HashMap<ExprId, TypeRef>,
    cands: &'a [Cand],
    groups: &'a [Group],
    caps: Vec<i64>,
    errors: Vec<Diagnostic>,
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
        // A with statement in an items region opens an ordinary body.
        // The body's tail determines the with value in expression position.
        // Its own statements are checked by the walk of that ordinary body.
        if c.group.is_some() && matches!(e.kind, ExprKind::With { .. }) {
            return false;
        }
        // D511 §5: a statement in an ordinary scope, and the scope
        // itself, cannot contribute to the enclosing collection. In
        // particular a unit block has no type name, just like an open
        // probe. Neither may fall through to the synthetic push.
        let ordinary_block = matches!(e.kind, ExprKind::With { .. })
            || matches!(&e.kind, ExprKind::Block(b) if b.is_unsafe);
        if ordinary_block {
            if let Some(ty) = self.ty_name(c) {
                self.ordinary_error(e, &ty);
            }
            return false; // still walk the body and its nested slots
        }
        if matches!(self.resolved.get(&c.id), Some(ResolvedType::Unit))
            || self.by_span.get(&c.id).is_some_and(|t| matches!(t.strip_modifiers(), TypeRef::Unit(_)))
        {
            return false;
        }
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
        if group.accepted.as_deref().is_some_and(|accepted| accepted != ty) {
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

pub(crate) fn item_walk(v: &mut impl Visit, item: &mut Item) {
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
        Item::Type(t) => {
            for ac in &mut t.assoc_consts { w_expr(v, &mut ac.value, Ctx::plain()) }
            if let TypeDeclKind::Protocol { methods, .. } = &mut t.kind {
                for m in methods {
                    let (Some(attr), Some(body)) = (&m.items_builder, &mut m.default_body) else { continue };
                    if !attr.expression_default && !v.protocol_block(&t.name, &m.name, m.params.len(), body) {
                        w_block(v, body, Ctx::plain());
                    }
                }
            }
        }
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
        Stmt::Return { value, .. } | Stmt::Break { value, .. } => if let Some(x) = value { w_expr(v, x, ctx.inside()) },
        Stmt::Throw { value, .. } => w_expr(v, value, ctx.inside()),
        Stmt::Defer { body, .. } => w_expr(v, body, ctx.inside()),
        Stmt::ConsumeScope { init, body, .. } => {
            w_expr(v, init, ctx.inside());
            w_block(v, body, ctx.ordinary());
        }
        Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => w_expr(v, expr, ctx.inside()),
        Stmt::ConsumeReceiver(_) | Stmt::Continue(_) => {}
        Stmt::Apply { args, .. } => for e in args.iter_mut() { w_expr(v, e, ctx.inside()) },
        Stmt::Calc { steps, .. } => for st in steps.iter_mut() { w_expr(v, &mut st.expr, ctx.inside()) },
        Stmt::Reveal { .. } => {}
    }
}

pub(crate) fn w_block(v: &mut impl Visit, b: &mut Block, ctx: Ctx) {
    v.pre_block();
    let ctx = if b.is_unsafe { ctx.ordinary() } else { ctx };
    for s in b.stmts.iter_mut() { w_stmt(v, s, ctx) }
    if let Some(t) = b.trailing.as_mut() { w_expr(v, t, ctx) }
    v.post_block(b, ctx);
}

pub(crate) fn w_expr(v: &mut impl Visit, e: &mut Expr, ctx: Ctx) {
    if v.expr(e) { return }
    w_expr_children(v, e, ctx)
}

pub(crate) fn w_expr_children(v: &mut impl Visit, e: &mut Expr, ctx: Ctx) {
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
        // D483: the `p*.` deref place visits through its root.
        ExprKind::PtrDeref { obj, .. } => w_expr(v, obj, inner),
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
        ExprKind::ProtocolLit { proto_name, methods } => {
            for m in methods {
                match &mut m.body {
                    HandlerMethodBody::Expr(x) => w_expr(v, x, Ctx::plain()),
                    HandlerMethodBody::Block(b) => {
                        if !v.protocol_block(last(proto_name).unwrap_or(""), &m.name, m.params.len(), b) {
                            w_block(v, b, Ctx::plain());
                        }
                    }
                }
            }
        }
        ExprKind::HandlerLit { methods, .. } => {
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
