//! Plan 172.1 U.4.1 — assign a stable [`ExprId`] to every `Expr` in a module.
//!
//! Runs AFTER parse + import-inlining, BEFORE type-checking. The checker then
//! annotates `ModuleEnv.resolved_types: ExprId → ResolvedType` and codegen READS
//! that annotation across `desugar` instead of re-deriving the type
//! (`infer_expr_c_type`, compiler-conventions §0/§1).
//!
//! Why a dedicated numbering pass (not a span key): parser/desugar synthesize
//! multiple distinct `Expr`s at ONE span (for-invariant wrapper; map-literal
//! lowering), so spans collide and cannot key per-`Expr` annotations. See
//! [`crate::ast::ExprId`].
//!
//! Completeness is compiler-enforced: every `match` over `ExprKind`/`Stmt`/`Item`
//! is exhaustive (no `_` arm), mirroring the authoritative traversal in
//! [`crate::desugar`]. A node left `UNSET` (e.g. spec-only lemma bodies, mirrored
//! from desugar) simply carries no annotation — the producer skips `!is_set()`
//! ids and codegen falls back, so partial numbering is sound, never wrong.

use crate::ast::*;
use std::collections::HashMap;

/// Assign sequential [`ExprId`]s (1..N) to every `Expr` in `module`, in
/// deterministic pre-order, AND seed the per-Expr resolved-type table for the
/// context-free LITERAL kinds (Plan 172.1 U.4.1 part 2 — the trivial producer;
/// the checker annotates non-literal exprs in U.4.2+). Returns `ExprId →
/// ResolvedType` for the seeded literals. Mirrors `desugar::desugar_module`'s
/// reach (`module.items` + `peer_files`).
pub fn number_exprs(module: &mut Module) -> HashMap<ExprId, crate::types::ResolvedType> {
    let mut n = Numberer {
        next: 1, lits: HashMap::new(), only_unset: false,
        visit_only: false, record_defaults: None, empty_record_lits: None, bare_calls: None,
        interrupt_found: false, pack_callees: None, header_payloads: None, aliases: collect_aliases(module),
        own_methods: collect_own_methods(module),
    };
    for item in &mut module.items {
        n.item(item);
    }
    // peer_files carry their own item copies for per-peer name resolution
    // (Plan 42.4); number them too so any consumer reading those copies sees
    // numbered exprs (distinct ids from module.items — distinct Expr instances).
    for pf in &mut module.peer_files {
        for item in &mut pf.items_here {
            n.item(item);
        }
    }
    n.lits
}

/// 172.1.2 (post-normalize, 2026-07-04): нумерует ТОЛЬКО UNSET-узлы
/// (синтетика desugar/callnorm/chain_norm/field_cache), продолжая с
/// max(existing)+1 — существующие id НЕ трогаются (канал стабилен).
pub fn number_unset_exprs(module: &mut Module) -> HashMap<ExprId, crate::types::ResolvedType> {
    // Оффсет 2^30 — гарантированно выше первой нумерации (линейная с 1);
    // коллизии исключены без скана.
    let mut n = Numberer {
        next: 1 << 30, lits: HashMap::new(), only_unset: true,
        visit_only: false, record_defaults: None, empty_record_lits: None, bare_calls: None,
        interrupt_found: false, pack_callees: None, header_payloads: None, aliases: Vec::new(), own_methods: Vec::new(),
    };
    for item in &mut module.items { n.item(item); }
    for pf in &mut module.peer_files {
        for item in &mut pf.items_here { n.item(item); }
    }
    n.lits
}

/// Registry 221.1 (plan 279 P31): the `(receiver type, method name)` pairs the
/// unit declares itself, with the `@` of an instance method dropped.
fn collect_own_methods(module: &Module) -> Vec<(String, String)> {
    let of = |items: &[Item]| -> Vec<(String, String)> {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Fn(f) => f.receiver.as_ref().map(|r| {
                    (r.type_name.clone(), f.name.trim_start_matches('@').to_string())
                }),
                _ => None,
            })
            .collect()
    };
    let mut out = of(&module.items);
    for pf in &module.peer_files {
        out.extend(of(&pf.items_here));
    }
    out
}

/// Registry 221.1 (plan 279 P31): the alias declarations a `Module` carries -- its
/// own items and the per-peer copies (`peer_files`). Keyed by the declared name;
/// parameters keep their order for the substitution in `substitute_alias_params`.
fn collect_aliases(module: &Module) -> Vec<(String, Vec<String>, TypeRef)> {
    let of = |items: &[Item]| -> Vec<(String, Vec<String>, TypeRef)> {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Type(t) => match &t.kind {
                    TypeDeclKind::Alias(inner) => Some((
                        t.name.clone(),
                        t.generics.iter().map(|g| g.name.clone()).collect(),
                        inner.clone(),
                    )),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };
    let mut out = of(&module.items);
    for pf in &module.peer_files {
        out.extend(of(&pf.items_here));
    }
    out
}

struct Numberer<'d> {
    /// Next id to hand out. Starts at 1 — `ExprId::UNSET` (0) is reserved for
    /// post-numbering synthesis (desugar/codegen scaffolding).
    next: u32,
    /// Plan 172.1 U.4.1/U.4.2: resolved-type seed for the leaf, bool-operator, and
    /// primitive-arithmetic arms (ExprId → ResolvedType), consumed by codegen via
    /// `infer_expr_c_type` (equivalence-checked in debug).
    lits: HashMap<ExprId, crate::types::ResolvedType>,
    /// 172.1.2: true — присваивать id только UNSET-узлам (post-normalize pass).
    only_unset: bool,
    /// Registry 221.1 (plan 279 P31): every `type X alias Y` of the unit --
    /// (name, parameter names, `Y`). Read by `spell_expected` to spell the
    /// expected type of a bracket-less constructor through its aliases.
    aliases: Vec<(String, Vec<String>, TypeRef)>,
    /// Registry 221.1 (plan 279 P31): every `(receiver type, method)` the unit
    /// declares on its own -- `fn JsonObject.new()`. An alias that declares a
    /// static method under a call's name keeps that call: `JsonObject.new()`
    /// is its own constructor, not `IndexMap[str, JsonValue].new()`.
    own_methods: Vec<(String, String)>,
    /// D521: traversal only. Assign no ids and seed no types.
    visit_only: bool,
    /// D521: the declared defaults a literal omitted, by the literal's id, in
    /// declaration order. Appended after the literal's own fields.
    record_defaults: Option<&'d HashMap<ExprId, Vec<RecordLitField>>>,
    /// D512 as amended by D521: the empty-brace candidates the type check
    /// resolved to a record, by expression id.
    empty_record_lits: Option<&'d HashMap<ExprId, Vec<String>>>,
    /// D521: the calls to a bare name met by the traversal, with the span of
    /// the call. Set by `calls_to_bare_names` only.
    bare_calls: Option<&'d std::cell::RefCell<Vec<(ExprId, String, crate::diag::Span)>>>,
    /// Registry 221.1 №2562 (D523 §2a): the payload each `with Fail` header that
    /// wrote no argument was bound to by its block, by the `with` expression's
    /// id. Set by `write_header_payloads` only.
    header_payloads: Option<&'d HashMap<ExprId, TypeRef>>,
    interrupt_found: bool,
    pack_callees: Option<&'d HashMap<ExprId, String>>,
}

/// D521. The calls to a bare name inside an expression, with each call's
/// identity: a default copied to a construction keeps the ids of its
/// declaration, and the callee channel is keyed by them.
pub fn calls_to_bare_names(value: &Expr, out: &std::cell::RefCell<Vec<(ExprId, String, crate::diag::Span)>>) {
    let mut n = Numberer {
        next: 0, lits: HashMap::new(), only_unset: true,
        aliases: Vec::new(), own_methods: Vec::new(),
        visit_only: true, record_defaults: None,
        empty_record_lits: None, bare_calls: Some(out), header_payloads: None, interrupt_found: false, pack_callees: None,
    };
    let mut copy = value.clone();
    n.expr(&mut copy);
}

/// Conservative search: an interrupt in any nested expression is enough
/// to rule out using the handler as proof of divergence.
pub(crate) fn contains_interrupt(value: &Expr) -> bool {
    let mut n = Numberer {
        next: 0, lits: HashMap::new(), only_unset: true,
        aliases: Vec::new(), own_methods: Vec::new(),
        visit_only: true, record_defaults: None, empty_record_lits: None,
        bare_calls: None, header_payloads: None, pack_callees: None, interrupt_found: false,
    };
    n.expr(&mut value.clone());
    n.interrupt_found
}

/// D521. Append to each record literal the declared defaults it omitted.
///
/// The checker records them by the literal's id ([`number_exprs`] gave one to
/// every node, the default expressions of a declaration included, so a cloned
/// default carries the identity its names were resolved under). A default
/// appended here is visited too: a literal inside it takes its own omitted
/// defaults. A literal inside a declaration is left alone; its copies are
/// expanded where they are constructed. No id is assigned: the numbering after
/// normalization covers the new nodes.
pub fn add_record_lit_defaults(
    module: &mut Module,
    defaults: &HashMap<ExprId, Vec<RecordLitField>>,
    empty_records: &HashMap<ExprId, Vec<String>>,
) {
    if defaults.is_empty() && empty_records.is_empty() {
        return;
    }
    let mut n = Numberer {
        next: 0, lits: HashMap::new(), only_unset: true,
        aliases: Vec::new(), own_methods: Vec::new(),
        visit_only: true, record_defaults: Some(defaults),
        empty_record_lits: Some(empty_records), bare_calls: None, header_payloads: None, interrupt_found: false, pack_callees: None,
    };
    for item in &mut module.items {
        n.item(item);
    }
    for pf in &mut module.peer_files {
        for item in &mut pf.items_here {
            n.item(item);
        }
    }
}

/// Registry 221.1 №2562 (D523 §2a): write into each `with Fail` header that wrote
/// no argument the payload its block named, as the header's argument. Code
/// generation then types the handler's parameter by the header as it does for a
/// written argument; the run time is unchanged -- the header is installed by the
/// effect's name and takes every value that reaches it, as before. Nothing is
/// written when the block named no payload.
pub fn write_header_payloads(module: &mut Module, payloads: &HashMap<ExprId, TypeRef>) {
    if payloads.is_empty() {
        return;
    }
    let mut n = Numberer {
        next: 0, lits: HashMap::new(), only_unset: true,
        aliases: Vec::new(), own_methods: Vec::new(),
        visit_only: true, record_defaults: None, empty_record_lits: None, bare_calls: None,
        header_payloads: Some(payloads), interrupt_found: false, pack_callees: None,
    };
    for item in &mut module.items {
        n.item(item);
    }
    for pf in &mut module.peer_files {
        for item in &mut pf.items_here {
            n.item(item);
        }
    }
}

/// D529. Only call sites selected by the checker are renamed. Preserve the
/// argument expressions, their evaluation order and the enclosing spans.
pub(crate) fn write_static_pack_callees(module: &mut Module, callees: &HashMap<ExprId, String>) {
    let mut n = Numberer {
        next: 0, lits: HashMap::new(), only_unset: true,
        aliases: Vec::new(), own_methods: Vec::new(),
        visit_only: true, record_defaults: None, empty_record_lits: None,
        bare_calls: None, header_payloads: None, interrupt_found: false, pack_callees: Some(callees),
    };
    for item in &mut module.items {
        n.item(item);
    }
    for peer in &mut module.peer_files {
        for item in &mut peer.items_here {
            n.item(item);
        }
    }
}

impl Numberer<'_> {
    fn expr(&mut self, e: &mut Expr) {
        if self.visit_only {
            if let Some(name) = self.pack_callees.and_then(|callees| callees.get(&e.id)) {
                if let ExprKind::Call { func, .. } = &mut e.kind {
                    **func = Expr::new(ExprKind::Ident(name.clone()), func.span);
                }
            }
            self.write_header_payload(e);
            self.children(e);
            return;
        }
        if !self.only_unset || !e.id.is_set() {
            e.id = ExprId(self.next);
            self.next += 1;
            self.spell_alias_callee(e);
        }
        // children FIRST: arithmetic/Neg seeding (post-order) reads operand types
        // from `lits`; literals/bool-ops are order-independent.
        self.children(e);
        self.seed_type(e);
    }

    /// Registry 221.1 №2562 (D523 §2a): the `with` whose bare `Fail` header its
    /// block bound to a payload gets that payload as the header's argument.
    fn write_header_payload(&mut self, e: &mut Expr) {
        let Some(payloads) = self.header_payloads else { return };
        let ExprKind::With { bindings, .. } = &mut e.kind else { return };
        if !e.id.is_set() {
            return;
        }
        let Some(payload) = payloads.get(&e.id) else { return };
        for b in bindings.iter_mut() {
            if let TypeRef::Named { path, generics, .. } = &mut b.effect {
                if path.len() == 1 && path[0] == "Fail" && generics.is_empty() {
                    generics.push(payload.clone());
                }
            }
        }
    }

    /// Plan 172.1 U.4.1/U.4.2: record the resolved type of an expr (post-order — so
    /// operand types are already seeded). Mirrors `infer_expr_c_type`'s arms EXACTLY:
    /// - literals: int→`Scalar`, f64→`Float`, bool, str/interp→`Str`,
    ///   char→`Named{"char"}`, unit→`Unit`, `null ptr`→opaque `Ptr`;
    /// - bool operators: comparison/logical `Binary`
    ///   (Eq/Neq/Lt/Le/Gt/Ge/And/Or/Implies/Iff), `Unary` Not, `Is`;
    /// - arithmetic/bitwise/shift `Binary` + `Unary Neg` over primitive operands
    ///   (`promote_arith`; non-primitive/unannotated operand → skip → fallback).
    ///
    /// `As` IS annotated (the cast target is syntactic; lowering equals legacy BY
    /// CONSTRUCTION via U.4.8 — see the arm). `Tuple`/`Block` are a later U.4 slice:
    /// their EXPRESSION-inference (tuple-element concreteness via `is_empty`; block
    /// trailing-`let` binding lookup + pattern-override side-effects) is NOT the same as
    /// the type→C `resolved_type_to_c` lowering, so they need the checker-resolved
    /// element/trailing type (U.4.4) — skipped here → codegen falls back (sound).
    fn seed_type(&mut self, e: &Expr) {
        use crate::types::ResolvedType as R;
        let rt = match &e.kind {
            ExprKind::IntLit(_) => R::Scalar { width: 64, signed: true, wide_default: true },
            ExprKind::FloatLit(_) => R::Float { width: 64 },
            ExprKind::BoolLit(_) => R::Bool,
            ExprKind::StrLit(_) | ExprKind::InterpolatedStr { .. } => R::Str,
            ExprKind::CharLit(_) => R::Named { name: "char".to_string(), module: Vec::new(), args: Vec::new() },
            ExprKind::UnitLit => R::Unit,
            ExprKind::NullPtrLit => R::Ptr,
            // D412 (Plan 186): hex-blob / embed → `[]u8` ≡ Vec[u8] (D239 nominal canon).
            ExprKind::HexBlobLit(_) => R::Named {
                name: "Vec".to_string(),
                module: Vec::new(),
                args: vec![R::Scalar { width: 8, signed: false, wide_default: false }],
            },
            ExprKind::Binary { op, left, right } => match op {
                // bool-producing (result independent of operand types)
                BinOp::Eq | BinOp::Neq | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
                | BinOp::And | BinOp::Or | BinOp::Implies | BinOp::Iff => R::Bool,
                // arithmetic / bitwise / shift: primitive promotion (operands
                // already seeded — post-order). None ⇒ a non-primitive/unannotated
                // operand ⇒ skip → codegen falls back (sound).
                _ => match self.promote_arith(left, right) {
                    Some(rt) => rt,
                    None => return,
                },
            },
            ExprKind::Unary { op: UnOp::Not, .. } => R::Bool,
            // `-x` preserves operand type (legacy: UnOp::Neg → infer(operand)).
            ExprKind::Unary { op: UnOp::Neg, operand } => match self.lits.get(&operand.id) {
                Some(rt) => rt.clone(),
                None => return,
            },
            ExprKind::Is(_, _) => R::Bool,
            // `expr as T` — the C-type IS the cast target T (D54), independent of the
            // operand (context-free). `from_type_ref(T)` is state-free; the consumer
            // lowers it via the SINGLE authoritative `resolved_type_to_c` (U.4.6), which
            // equals the legacy `infer_expr_c_type` As-arm (`type_ref_to_c(T)`) BY
            // CONSTRUCTION — U.4.8 made `type_ref_to_c(T) ≡ resolved_type_to_c(from_type_ref(T))`.
            // So ALL targets are annotatable (the pre-U.4.8 `is_primitive_lowerable` gate,
            // needed only while there was no state-aware lowering, is lifted). A
            // non-lowerable target (removed type / `Self` outside a receiver) lowers to
            // `Err` → the consumer's `if let Ok` skips the assert, never a wrong claim.
            ExprKind::As(_, ty) => crate::types::ResolvedType::from_type_ref(ty),
            // Plan 172.1 U.4.4 (syntactic constructor slice): a turbofish-constructor call
            // `Type[args].ctor()` (ctor ∈ {new,with_capacity,from,default,filled}) has a
            // SYNTACTIC return identity — the type-args live in the turbofish node, so no
            // checker scope is needed. Mirrors the checker's `infer_expr_type` arm
            // (types/mod.rs:8909) EXACTLY: `TypeRef::Named { path:[Type], generics: args }`.
            // Builtin ctors are NOT in the resolved_callees channel (U.4.3 records user /
            // overloaded callees by `FnDecl.span`; builtin static ctors have none), so this
            // fills the U.4.3↔U.4.4 boundary for constructor returns. Generic-LEVEL annotation
            // (args may be type-params); codegen mono-substitutes at lowering, exactly like
            // every other arm. Any other Call shape → `return` (its return type is the
            // resolved_callees channel, U.4.3). A non-lowerable arg lowers to `Err` at the
            // consumer → the `if let Ok` skips the assert (never a wrong claim).
            ExprKind::Call { func, .. } => {
                let ctor_named = match &func.kind {
                    ExprKind::Member { obj, name: ctor }
                        if matches!(
                            ctor.as_str(),
                            "new" | "with_capacity" | "from" | "default" | "filled"
                        ) =>
                    {
                        match &obj.kind {
                            ExprKind::TurboFish { base, type_args } => match &base.kind {
                                ExprKind::Ident(tyname) => Some(TypeRef::Named {
                                    path: vec![tyname.clone()],
                                    generics: type_args.clone(),
                                    span: e.span,
                                }),
                                _ => None,
                            },
                            _ => None,
                        }
                    }
                    _ => None,
                };
                match ctor_named {
                    Some(tr) => crate::types::ResolvedType::from_type_ref(&tr),
                    None => return,
                }
            }
            _ => return,
        };
        self.lits.insert(e.id, rt);
    }

    /// Plan 172.1 U.4.2: primitive arithmetic/bitwise/shift promotion, mirroring
    /// `infer_expr_c_type`'s Binary `_` arm EXACTLY for the primitive case. Both
    /// operands must be already-seeded (⟹ primitive — the producer only annotates
    /// primitives ⟹ the legacy raw-cptr branches never fire); otherwise `None`
    /// (codegen falls back). f64 wins; a typed-int (sized i8..u64 except `i64`, plus
    /// `char` — exactly `is_typed_integer`) beats `int`; else the LEFT type.
    fn promote_arith(&self, left: &Expr, right: &Expr) -> Option<crate::types::ResolvedType> {
        let l = self.lits.get(&left.id)?;
        let r = self.lits.get(&right.id)?;
        Some(promote_arith_rt(l, r))
    }

    /// Expected-type inference for a static generic constructor called with no
    /// type bracket: `HashMap.new()` under the expected type `HashMap[str, int]`
    /// becomes the AST of `HashMap[str, int].new()`, so the checker and codegen
    /// both take the ordinary explicit-bracket path. D72 shows the bracket-less
    /// form as legal (`ro m HashMap[User, str] = HashMap.new()`). Before this,
    /// such a call got no type at all: the checker answered `Compat::Unknown`
    /// for every use of the binding and codegen emitted the erased type.
    ///
    /// Purely syntactic: the expected type must be spelled right at the site
    /// (the annotation of the `let` binding) and the callee must be the
    /// unqualified name of that type. The parser
    /// spells `Type.method(...)` as a call of the two-segment path
    /// `Type.method`; it is rewritten to the explicit form's AST,
    /// `Member { obj: TurboFish { base: Type }, method }`. Anything else is
    /// left untouched.
    fn infer_ctor_type_args(&mut self, value: &mut Expr, expected: &TypeRef) {
        // D239: []T supplies the same constructor arguments as Vec[T].
        let vec;
        let expected = if let TypeRef::Array(elem, span) = expected {
            vec = TypeRef::Named {
                path: vec!["Vec".into()], generics: vec![*elem.clone()], span: *span,
            };
            &vec
        } else { expected };
        let TypeRef::Named { path, generics, .. } = expected else { return };
        let Some(written) = path.last() else { return };
        // Registry 221.1 (plan 279 P31): D52 makes an alias transparent, so the
        // expected type is read through its aliases first. `Keys` (alias `Vec[int]`)
        // and `AA[int]` (alias `Vec[T]`) both spell `Vec` + `[int]`; the callee may
        // name either the alias or the type it expands to. Before this the rewrite
        // was keyed on the written name alone: a `Keys` slot gave no type to
        // `Vec.new()` (E7301 `Vec` vs `Keys`), and `AA.new()` under `AA[int]` was
        // rewritten to `AA[int].new()`, which the checker accepted and the C link
        // refused. A non-alias expected type spells itself, as before.
        let Some((base, type_args)) = self.spell_expected(path, generics) else { return };
        let ExprKind::Call { func, .. } = &mut value.kind else { return };
        let ExprKind::Path(parts) = &func.kind else { return };
        if parts.len() != 2 || (&parts[0] != written && &parts[0] != &base) {
            return;
        }
        let method = parts[1].clone();
        self.rewrite_path_call(func, base, method, type_args);
    }

    /// Registry 221.1 (plan 279 P31): a static call whose receiver is spelled through
    /// an alias is rewritten to the alias target, so the checker and codegen take
    /// the path of a type that declares the method. D52 makes the alias
    /// transparent; before this `Keys.new()` (alias `Vec[int]`) passed `check` and
    /// the C failed (`E_RECV_METHOD_MISMATCH`: `new` was resolved to another
    /// type's method), and so did the explicit `AA[int].new()` (alias `Vec[T]`:
    /// undefined reference). Two shapes, both fixed by the declaration alone --
    /// nothing is guessed:
    /// - the path `Keys.new(...)`: the alias takes no parameters and expands to
    ///   a generic type;
    /// - the explicit receiver `AA[int].new(...)`: the alias's own parameters are
    ///   substituted by the written arguments.
    /// An alias with parameters in the path shape (`AA.new()` with no expected
    /// type) is left alone: the checker's `E_GENERIC_CTOR_UNTYPED` names it.
    fn spell_alias_callee(&mut self, e: &mut Expr) {
        let ExprKind::Call { func, .. } = &mut e.kind else { return };
        // The callee as written: (the alias it names, the arguments written on
        // it, the method's name -- `None` for the explicit receiver, where the
        // method sits in the `Member`).
        let written = match &func.kind {
            ExprKind::Path(parts) if parts.len() == 2 => Some((parts[0].clone(), Vec::new(), Some(parts[1].clone()))),
            ExprKind::Member { obj, .. } => match &obj.kind {
                ExprKind::TurboFish { base, type_args, .. } => match &base.kind {
                    ExprKind::Ident(n) => Some((n.clone(), type_args.clone(), None)),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        let Some((alias, args, method)) = written else { return };
        // The alias's own method of that name wins over the target's:
        // `fn JsonObject.new()` makes `JsonObject.new()` that constructor.
        if self.own_methods.contains(&(alias.clone(), method.clone().unwrap_or_default())) {
            return;
        }
        let Some((base, type_args)) = self.spell_expected(std::slice::from_ref(&alias), &args) else { return };
        if base == alias {
            return;
        }
        match method {
            Some(method) => self.rewrite_path_call(func, base, method, type_args),
            None => {
                let ExprKind::Member { obj, .. } = &mut func.kind else { return };
                let ExprKind::TurboFish { base: recv, type_args: recv_args, .. } = &mut obj.kind else {
                    return;
                };
                recv.kind = ExprKind::Ident(base);
                *recv_args = type_args;
            }
        }
    }

    /// Registry 221.1 (plan 279 P31): the expected type spelled through its
    /// aliases -- `Some((type name, type arguments))` once the chain ends in a
    /// generic instantiation; `None` for a type with no arguments, a reference
    /// whose argument count differs from the declaration, and a chain longer
    /// than eight links (a cycle).
    fn spell_expected(&self, path: &[String], generics: &[TypeRef]) -> Option<(String, Vec<TypeRef>)> {
        let (mut path, mut generics) = (path.to_vec(), generics.to_vec());
        for _ in 0..8 {
            let name = path.last()?;
            let Some((_, params, inner)) = self.aliases.iter().find(|(n, _, _)| n == name) else {
                return (!generics.is_empty()).then(|| (name.clone(), generics));
            };
            if params.len() != generics.len() {
                return None;
            }
            let TypeRef::Named { path: p, generics: g, .. } =
                crate::types::subst_typeref(
                    inner,
                    &params.iter().cloned().zip(generics.iter().cloned()).collect(),
                )
            else {
                return None;
            };
            path = p;
            generics = g;
        }
        None
    }

    /// The call of the two-segment path `Type.method(...)` rewritten to the AST of
    /// the explicit form `Type[args].method(...)`.
    fn rewrite_path_call(&mut self, func: &mut Expr, base_name: String, method: String, type_args: Vec<TypeRef>) {
        let span = func.span;
        let base_id = self.fresh_id();
        func.kind = ExprKind::Member {
            obj: Box::new(Expr {
                kind: ExprKind::TurboFish {
                    base: Box::new(Expr { kind: ExprKind::Ident(base_name), span, id: base_id, debug_only: false }),
                    type_args,
                },
                span,
                id: self.fresh_id(),
                debug_only: false,
            }),
            name: method,
        };
    }

    fn fresh_id(&mut self) -> ExprId {
        let id = ExprId(self.next);
        self.next += 1;
        id
    }

    fn item(&mut self, item: &mut Item) {
        match item {
            Item::Fn(f) => {
                // D102: a default is evaluated at a call, but its names
                // resolve at the declaration. Give it the same identity
                // as a written argument before resolving imported values.
                for p in &mut f.params {
                    if let Some(value) = &mut p.default {
                        self.expr(value);
                    }
                }
                // Contract calls use the same resolved-callee channel as body calls.
                for contract in &mut f.contracts {
                    self.expr(&mut contract.expr);
                    if let Some(message) = &mut contract.message_expr {
                        self.expr(message);
                    }
                }
                match &mut f.body {
                    FnBody::Expr(e) => self.expr(e),
                    FnBody::Block(b) => self.block(b),
                    FnBody::External => {}
                }
            }
            Item::Const(c) => self.expr(&mut c.value),
            Item::Let(l) => self.expr(&mut l.value),
            Item::Test(t) => self.block(&mut t.body),
            Item::Bench(b) => {
                for s in &mut b.setup {
                    self.stmt(s);
                }
                self.block(&mut b.measure_body);
                for s in &mut b.teardown {
                    self.stmt(s);
                }
            }
            Item::Type(t) => {
                for ac in &mut t.assoc_consts { self.expr(&mut ac.value) }
                // D521: as with a parameter default above, a field default is
                // evaluated at a construction and its names resolve at the
                // declaration.
                if !self.visit_only {
                    if let TypeDeclKind::Record(fields) = &mut t.kind {
                        for field in fields.iter_mut() {
                            if let Some(value) = &mut field.default {
                                self.expr(value);
                            }
                        }
                    }
                }
                if let TypeDeclKind::Protocol { methods, .. } = &mut t.kind {
                    for m in methods.iter_mut().filter(|m| m.items_builder.is_some()) {
                        if let Some(body) = &mut m.default_body { self.block(body) }
                    }
                }
            }
            Item::Lemma(_) => {}
        }
    }

    fn block(&mut self, b: &mut Block) {
        for s in &mut b.stmts {
            self.stmt(s);
        }
        if let Some(t) = &mut b.trailing {
            self.expr(t);
        }
    }

    fn stmt(&mut self, s: &mut Stmt) {
        match s {
            Stmt::Let(d) => {
                if !self.only_unset {
                    if let Some(ann) = d.ty.clone() {
                        self.infer_ctor_type_args(&mut d.value, &ann);
                    }
                }
                self.expr(&mut d.value)
            }
            Stmt::Const(d) => self.expr(&mut d.value),
            Stmt::Expr(e) => self.expr(e),
            Stmt::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            Stmt::Return { value, .. } | Stmt::Break { value, .. } => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            Stmt::Throw { value, .. } => self.expr(value),
            Stmt::ConsumeReceiver(_) | Stmt::Continue(_) => {}
            Stmt::Defer { body, .. } => self.expr(body),
            Stmt::ConsumeScope { init, body, .. } => {
                self.expr(init);
                self.block(body);
            }
            Stmt::AssertStatic { expr, .. } | Stmt::Assume { expr, .. } => self.expr(expr),
            // Spec-only proof statements (lemma bodies) — mirror desugar's skip.
            Stmt::Apply { .. } | Stmt::Calc { .. } | Stmt::Reveal { .. } => {}
            Stmt::TupleAssign { lhs, rhs, .. } => {
                for e in lhs {
                    self.expr(e);
                }
                for e in rhs {
                    self.expr(e);
                }
            }
        }
    }

    fn children(&mut self, e: &mut Expr) {
        if let (Some(out), ExprKind::Call { func, .. }) = (&self.bare_calls, &e.kind) {
            if let ExprKind::Ident(name) = &func.kind {
                out.borrow_mut().push((e.id, name.clone(), e.span));
            }
        }
        match &mut e.kind {
            ExprKind::MapLit { elems, .. } => {
                for me in elems.iter_mut() {
                    match me {
                        MapElem::Pair(k, v) => {
                            self.expr(k);
                            self.expr(v);
                        }
                        MapElem::Spread(e) => self.expr(e),
                    }
                }
            }
            ExprKind::ArrayLit(elems) => {
                for el in elems.iter_mut() {
                    match el {
                        ArrayElem::Item(x) | ArrayElem::Spread(x) => self.expr(x),
                    }
                }
            }
            ExprKind::TupleLit(elems) => {
                for x in elems.iter_mut() {
                    self.expr(x);
                }
            }
            ExprKind::RecordLit { fields, .. } => {
                for f in fields.iter_mut() {
                    if let Some(v) = &mut f.value {
                        self.expr(v);
                    } else if !self.visit_only && (!self.only_unset || !f.shorthand_id.is_set()) {
                        f.shorthand_id = self.fresh_id();
                    }
                }
                if let Some(extra) = self.record_defaults.and_then(|d| d.get(&e.id)).cloned() {
                    // A copy of a default shares the id of its declaration,
                    // so a literal met again already carries the field.
                    let fresh: Vec<_> = extra.into_iter()
                        .filter(|f| !fields.iter().any(|g| g.name == f.name))
                        .collect();
                    let written = fields.len();
                    fields.extend(fresh);
                    for f in fields[written..].iter_mut() {
                        if let Some(v) = &mut f.value {
                            self.expr(v);
                        }
                    }
                }
            }
            ExprKind::Call { func, args, trailing } => {
                // D512 as amended by D521: an empty-brace candidate that the
                // type check resolved to a record becomes the record literal.
                if let Some(path) = self.empty_record_lits.and_then(|m| m.get(&e.id)).cloned() {
                    let omitted = self.record_defaults
                        .and_then(|d| d.get(&e.id)).cloned().unwrap_or_default();
                    e.kind = ExprKind::RecordLit {
                        type_name: Some(path),
                        fields: omitted,
                        inferred_map_v: None,
                        inferred_target_type: None,
                    };
                    self.expr(e);
                    return;
                }
                self.expr(func);
                for a in args.iter_mut() {
                    match a {
                        CallArg::Item(x) | CallArg::Spread(x) => self.expr(x),
                        CallArg::Named { value, .. } => self.expr(value),
                    }
                }
                if let Some(t) = trailing {
                    self.trailing(t);
                }
            }
            ExprKind::TurboFish { base, .. } => self.expr(base),
            ExprKind::Try(x) | ExprKind::Bang(x) | ExprKind::RefArg(x) => self.expr(x),
            ExprKind::Coalesce(a, b) => {
                self.expr(a);
                self.expr(b);
            }
            ExprKind::As(x, _) | ExprKind::Is(x, _) => self.expr(x),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Unary { operand, .. } => self.expr(operand),
            ExprKind::Member { obj, .. } => self.expr(obj),
            // D483: the `p*.` deref place renumbers through its root.
            ExprKind::PtrDeref { obj, .. } => self.expr(obj),
            ExprKind::Index { obj, index } => {
                self.expr(obj);
                self.expr(index);
            }
            ExprKind::If { cond, then, else_ } => {
                self.expr(cond);
                self.block(then);
                if let Some(eb) = else_ {
                    match eb {
                        ElseBranch::Block(b) => self.block(b),
                        ElseBranch::If(x) => self.expr(x),
                    }
                }
            }
            ExprKind::IfLet { scrutinee, then, else_, .. } => {
                self.expr(scrutinee);
                self.block(then);
                if let Some(eb) = else_ {
                    match eb {
                        ElseBranch::Block(b) => self.block(b),
                        ElseBranch::If(x) => self.expr(x),
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                self.expr(scrutinee);
                for arm in arms.iter_mut() {
                    if let Some(g) = &mut arm.guard {
                        self.expr(g);
                    }
                    match &mut arm.body {
                        MatchArmBody::Expr(x) => self.expr(x),
                        MatchArmBody::Block(b) => self.block(b),
                    }
                }
            }
            ExprKind::For { iter, body, .. } | ExprKind::ParallelFor { iter, body, .. } => {
                self.expr(iter);
                self.block(body);
            }
            ExprKind::While { cond, body, .. } => {
                self.expr(cond);
                self.block(body);
            }
            ExprKind::WhileLet { scrutinee, body, .. } => {
                self.expr(scrutinee);
                self.block(body);
            }
            ExprKind::Loop { body, .. } => self.block(body),
            ExprKind::Block(b) => self.block(b),
            ExprKind::Spawn(x) => self.expr(x),
            ExprKind::Detach(b) | ExprKind::Blocking(b) => self.block(b),
            ExprKind::Supervised { body, cancel, deadline, on_timeout } => {
                self.block(body);
                if let Some(c) = cancel {
                    self.expr(c);
                }
                if let Some(_dl) = deadline {
                    let _dl_e = &mut _dl.expr;
                    self.expr(_dl_e);
                }
                if let Some(oh) = on_timeout {
                    self.expr(oh);
                }
            }
            ExprKind::Forbid { body, .. } | ExprKind::Realtime { body, .. } => {
                self.block(body);
            }
            ExprKind::Throw(x) => self.expr(x),
            ExprKind::Interrupt(opt) => {
                self.interrupt_found = true;
                if let Some(x) = opt {
                    self.expr(x);
                }
            }
            // [E_COALESCE_RETURN_FALLBACK]: checker-rejected before this pass.
            ExprKind::CoalesceReturnFallback(opt) => {
                if let Some(x) = opt {
                    self.expr(x);
                }
            }
            ExprKind::Range { start, end, .. } => {
                if let Some(s) = start {
                    self.expr(s);
                }
                if let Some(en) = end {
                    self.expr(en);
                }
            }
            ExprKind::InterpolatedStr { parts } => {
                for p in parts.iter_mut() {
                    if let InterpStrPart::Expr { expr: x, spec: _ } = p {
                        self.expr(x);
                    }
                }
            }
            ExprKind::TaggedTemplate { args, .. } => {
                for x in args.iter_mut() {
                    self.expr(x);
                }
            }
            ExprKind::Lambda { body, .. } => self.expr(body),
            ExprKind::ClosureLight { body, .. } => match body {
                ClosureBody::Expr(x) => self.expr(x),
                ClosureBody::Block(b) => self.block(b),
            },
            ExprKind::ClosureFull(sb) => match &mut sb.body {
                FnBody::Expr(x) => self.expr(x),
                FnBody::Block(b) => self.block(b),
                FnBody::External => {}
            },
            ExprKind::With { bindings, body } => {
                for b in bindings.iter_mut() {
                    self.expr(&mut b.handler);
                }
                self.block(body);
            }
            ExprKind::HandlerLit { methods, .. } | ExprKind::ProtocolLit { methods, .. } => {
                for m in methods.iter_mut() {
                    match &mut m.body {
                        HandlerMethodBody::Expr(x) => self.expr(x),
                        HandlerMethodBody::Block(b) => self.block(b),
                    }
                }
            }
            ExprKind::Select { arms } => {
                for arm in arms.iter_mut() {
                    match &mut arm.op {
                        SelectOp::Recv { chan, .. } => self.expr(chan),
                        SelectOp::Send { chan, value } => {
                            self.expr(chan);
                            self.expr(value);
                        }
                        SelectOp::Default => {}
                    }
                    if let Some(g) = &mut arm.guard {
                        self.expr(g);
                    }
                    self.block(&mut arm.body);
                }
            }
            ExprKind::Forall { range, body, .. } | ExprKind::Exists { range, body, .. } => {
                self.expr(range);
                self.expr(body);
            }
            // Leaves — no sub-expressions.
            ExprKind::Ident(_)
            | ExprKind::Path(_)
            | ExprKind::SelfAccess
            | ExprKind::IntLit(_)
            | ExprKind::FloatLit(_)
            | ExprKind::BoolLit(_)
            | ExprKind::StrLit(_)
            | ExprKind::CharLit(_)
            | ExprKind::UnitLit
            | ExprKind::HexBlobLit(_) | ExprKind::NullPtrLit => {}
        }
    }

    fn trailing(&mut self, t: &mut Trailing) {
        match t {
            Trailing::Block(b) => self.block(b),
            Trailing::LegacyBlockWithParams(tb) => self.block(&mut tb.body),
            Trailing::Fn(sb) => match &mut sb.body {
                FnBody::Expr(x) => self.expr(x),
                FnBody::Block(b) => self.block(b),
                FnBody::External => {}
            },
        }
    }
}

// ── Plan 172.1 U.4.2: primitive predicates mirroring infer_expr_c_type's
// promotion tests, in ResolvedType terms (verified against primitive_name_to_c). ──

/// `f64` — the legacy `lt == "nova_f64"` test.
fn is_f64(rt: &crate::types::ResolvedType) -> bool {
    matches!(rt, crate::types::ResolvedType::Float { width: 64 })
}

/// `int` — the wide-default signed 64-bit (legacy `== "nova_int"`).
fn is_nova_int(rt: &crate::types::ResolvedType) -> bool {
    matches!(
        rt,
        crate::types::ResolvedType::Scalar { width: 64, signed: true, wide_default: true }
    )
}

/// Mirrors `infer_expr_c_type::is_typed_integer` EXACTLY in ResolvedType terms:
/// the sized int C-typedefs {u8..u64, i8..i32} PLUS `char` PLUS `uint` (`nova_uint`)
/// — i.e. every sized scalar EXCEPT `i64` (whose C-type `int64_t` is absent from that
/// set) and the wide signed `int` (`nova_int`). Plan 172.1 RANK 1: `uint` MUST be in
/// the set so it beats the wide-default `int` in mixed arithmetic (`1 + uint_n` → uint,
/// not int) — legacy `is_typed_integer` already lists `nova_uint` (Plan 172.1-K2); the
/// former `wide_default:false`-only gate wrongly excluded it (only `int` is excluded).
fn is_typed_int(rt: &crate::types::ResolvedType) -> bool {
    use crate::types::ResolvedType as R;
    match rt {
        R::Scalar { width, signed, wide_default: false } => !(*width == 64 && *signed),
        // `uint` = Scalar{64, unsigned, wide_default:true} — typed 64-bit unsigned.
        R::Scalar { width: 64, signed: false, wide_default: true } => true,
        R::Named { name, args, .. } if args.is_empty() && name.as_str() == "char" => true,
        _ => false,
    }
}

/// Plan 172.1.1 (RANK 1 — named-priority int-de-collapse): the SINGLE canonical
/// primitive arith/bitwise/shift promotion on `ResolvedType`. Shared by the seed
/// (`SeedPass::promote_arith`) and the checker Binary-arm (`f1_expr` in
/// `types/mod.rs`) so BOTH produce the same result and neither re-derives a second
/// rule (§0 — one source, no drift; the legacy consumer `infer_expr_c_type`'s Binary
/// `_` arm mirrors this on C-strings and is the fallback). Rule: f64 wins; a
/// typed/sized int (i8..u64 except i64, plus `char` — `is_typed_int`) beats wide
/// `int`/`uint`; else the LEFT type. Caller guarantees both operands are
/// numeric-promotable (non-numeric → caller declines so operator-overload `@plus`
/// returns are not mis-annotated).
pub(crate) fn promote_arith_rt(
    l: &crate::types::ResolvedType,
    r: &crate::types::ResolvedType,
) -> crate::types::ResolvedType {
    use crate::types::ResolvedType as R;
    if is_f64(l) || is_f64(r) {
        return R::Float { width: 64 };
    }
    if is_typed_int(l) && is_nova_int(r) {
        return l.clone();
    }
    if is_typed_int(r) && is_nova_int(l) {
        return r.clone();
    }
    l.clone()
}
