//! Plan 172.14 F.2 atom A4 -- sum PLACEMENT: which sums are emitted as an
//! inline `NovaValue_<X>` tag struct instead of a heap `Nova_<X>*`, and the
//! emission that follows from that choice.
//!
//! Split out of `emit_c.rs` per the arch-ratchet rule (`emit_detach.rs` /
//! `variant_ctor_channel.rs` / `variant_ctor_disarm.rs` precedent): a child
//! module of `emit_c` sees `CEmitter`'s private fields, and the ratchet does
//! not measure it, so the mechanism lives here and `emit_c.rs` keeps only the
//! call sites.
//!
//! A4 enables small unit-only sums. D507 and A6 permit Option and Vec to
//! carry the same value representation. A7 adds sums whose variant
//! fields have a known layout, including explicit boxed payloads.
//! Other generic arguments, slices and pointees still pin the representation.
//!
//! `NOVA_KILL_A4=1` restores the previous emission byte for byte.

use std::collections::{HashMap, HashSet};

use super::{CEmitter, RUNTIME_DEFINED_TYPES};
use crate::ast::{Expr, ExprKind, Item, Module, SumVariant, SumVariantKind, TypeDeclKind, TypeRef};

/// A4: sums whose C name appears in HAND-WRITTEN runtime C (`nova_rt/*.h`,
/// `*.c`), so their representation is pinned by code the compiler does not
/// emit. `Decision` is returned by the supervisor callback
/// `_h->on_child_fail(...)` as `Nova_Decision*`; `ScopeOutcome` is built by the
/// scope epilogue; the atomics/once/wait trio is read by the sync primitives.
/// Turning any of them into a value would change a signature the runtime
/// already fixed, and the C compiler would report it far from any sum code.
///
/// Derived, not guessed -- regenerate with:
///
/// ```text
/// grep -rhoE "Nova_[A-Z][A-Za-z0-9_]*" compiler-codegen/nova_rt/*.h compiler-codegen/nova_rt/*.c ///   | sed 's/^Nova_//' | sort -u > /tmp/rt.txt
/// # intersect with the sum names declared in std/src, examples, spec_tests
/// ```
///
/// `Result` and `RuntimeError` are already covered by `RUNTIME_DEFINED_TYPES`;
/// they are listed here too so the set reads as one rule rather than two.
const A4_RUNTIME_ABI_SUMS: &[&str] = &[
    "Decision", "MemOrdering", "OnceState", "Result", "RuntimeError",
    "ScopeOutcome", "WaitResult",
];

/// Layouts selected from the checked compilation unit. Keys are source
/// names; only unambiguous declarations are eligible for this representation.
#[derive(Clone, Default)]
pub struct ValueSumPlan {
    pub(crate) layouts: HashMap<String, (i64, i64)>,
    unit_only: HashSet<String>,
}

impl ValueSumPlan {
    pub(crate) fn option_layout(
        &self, ty: &TypeRef, declarations: &HashMap<String, crate::ast::TypeDecl>,
    ) -> Option<(i64, i64)> {
        let candidates = self.layouts.keys().cloned().collect();
        let mut graph = SumLayoutGraph {
            types: declarations.iter().map(|(name, decl)| (name.as_str(), decl)).collect(),
            candidates: &candidates,
            active: HashSet::new(),
            memo: self.layouts.iter().map(|(name, layout)| (name.clone(), Some(*layout))).collect(),
        };
        graph.layout(ty)
    }
}

impl CEmitter {
    /// Plan 172.14 F.2 atom A4: `NOVA_KILL_A4=1` restores the pre-atom emission
    /// (every sum a heap pointer). The acceptance baseline is taken with this
    /// switch on the SAME binary -- same rule and shape as `NOVA_KILL_744` and
    /// `NOVA_KILL_D55NT`.
    pub(crate) fn a4_value_sums_disabled() -> bool {
        std::env::var("NOVA_KILL_A4").map(|v| v == "1").unwrap_or(false)
    }

    /// A4: collect every type name that appears in a position where turning a sum
    /// into an inline value would change something OTHER than the sum itself --
    /// a generic ARGUMENT (`Option[X]`, `Vec[X]`, `Result[X, _]`, any user
    /// template), a slice element, or behind a pointer.
    ///
    /// Option itself may contain a value sum (D507). Keep walking its
    /// argument because a different container inside Option still pins the ABI.
    fn a4_collect_poisoned_from_typeref(ty: &TypeRef, out: &mut HashSet<String>) {
        match ty {
            TypeRef::Named { path, generics, .. } => {
                for g in generics {
                    if path.last().is_none_or(|name| !matches!(name.as_str(), "Option" | "Vec")) {
                        Self::a4_collect_named_leaves(g, out);
                    }
                    Self::a4_collect_poisoned_from_typeref(g, out);
                }
            }
            // `[]X` lowers to a `Vec` mono whose element storage is the C type of
            // X -- A5's subject, not A4's.
            TypeRef::Array(inner, _) => {
                Self::a4_collect_named_leaves(inner, out);
                Self::a4_collect_poisoned_from_typeref(inner, out);
            }
            // `[N]X` stores X inline too, and `*X` fixes a pointer ABI.
            TypeRef::FixedArray(_, inner, _) | TypeRef::Pointer(inner, _) => {
                Self::a4_collect_named_leaves(inner, out);
                Self::a4_collect_poisoned_from_typeref(inner, out);
            }
            TypeRef::Tuple(items, _) => {
                for it in items {
                    Self::a4_collect_named_leaves(it, out);
                    Self::a4_collect_poisoned_from_typeref(it, out);
                }
            }
            TypeRef::Func { params, return_type, extern_abi, .. } => {
                for ty in params.iter().chain(return_type.iter().map(Box::as_ref)) {
                    if extern_abi.is_some() {
                        Self::a4_collect_named_leaves(ty, out);
                    }
                    Self::a4_collect_poisoned_from_typeref(ty, out);
                }
            }
            TypeRef::Readonly(inner, _)
            | TypeRef::Mut(inner, _)
            | TypeRef::Uninit(inner, _)
            | TypeRef::Ref(inner, _) => Self::a4_collect_poisoned_from_typeref(inner, out),
            TypeRef::Protocol { .. } | TypeRef::Unit(_) => {}
        }
    }

    /// A4: every `Named` name reachable inside `ty`, at any depth.
    fn a4_collect_named_leaves(ty: &TypeRef, out: &mut HashSet<String>) {
        match ty {
            TypeRef::Named { path, generics, .. } => {
                if let Some(n) = path.last() {
                    out.insert(n.clone());
                }
                for g in generics {
                    Self::a4_collect_named_leaves(g, out);
                }
            }
            TypeRef::Array(inner, _)
            | TypeRef::FixedArray(_, inner, _)
            | TypeRef::Pointer(inner, _)
            | TypeRef::Readonly(inner, _)
            | TypeRef::Mut(inner, _)
            | TypeRef::Uninit(inner, _)
            | TypeRef::Ref(inner, _) => Self::a4_collect_named_leaves(inner, out),
            TypeRef::Tuple(items, _) => {
                for it in items {
                    Self::a4_collect_named_leaves(it, out);
                }
            }
            TypeRef::Func { params, return_type, .. } => {
                for p in params {
                    Self::a4_collect_named_leaves(p, out);
                }
                if let Some(r) = return_type {
                    Self::a4_collect_named_leaves(r, out);
                }
            }
            TypeRef::Protocol { .. } | TypeRef::Unit(_) => {}
        }
    }

    /// A4: the same poison rule over a checker-resolved type. Declarations are
    /// walked as syntax above, but EXPRESSIONS are not walked at all -- the
    /// checker already visited every one of them and left the answer in
    /// `resolved_types`, which is both cheaper and broader than re-walking the
    /// AST (a turbofish `Vec[X].new()` or an inferred `Option[X]` local never has
    /// to be found by hand).
    fn a4_collect_poisoned_from_resolved(
        rt: &crate::types::ResolvedType,
        out: &mut HashSet<String>,
    ) {
        use crate::types::ResolvedType as R;
        match rt {
            R::Named { name, args, .. } => {
                for a in args {
                    if !matches!(name.as_str(), "Option" | "Vec") {
                        Self::a4_collect_resolved_leaves(a, out);
                    }
                    Self::a4_collect_poisoned_from_resolved(a, out);
                }
            }
            // `[]X` / `[N]X` store X as an element; a typed pointer pins an ABI.
            R::Array(inner) | R::FixedArray(_, inner) | R::TypedPtr(_, inner) => {
                Self::a4_collect_resolved_leaves(inner, out);
                Self::a4_collect_poisoned_from_resolved(inner, out);
            }
            R::Tuple(items) => {
                for it in items {
                    Self::a4_collect_resolved_leaves(it, out);
                    Self::a4_collect_poisoned_from_resolved(it, out);
                }
            }
            _ => {}
        }
    }

    /// A4: every `Named` name reachable inside a resolved type, at any depth.
    fn a4_collect_resolved_leaves(rt: &crate::types::ResolvedType, out: &mut HashSet<String>) {
        use crate::types::ResolvedType as R;
        if let R::Named { name, args, .. } = rt {
            out.insert(name.clone());
            for a in args {
                Self::a4_collect_resolved_leaves(a, out);
            }
        } else {
            match rt {
                R::Array(inner) | R::FixedArray(_, inner) | R::TypedPtr(_, inner) => {
                    Self::a4_collect_resolved_leaves(inner, out)
                }
                R::Tuple(items) => {
                    for it in items {
                        Self::a4_collect_resolved_leaves(it, out);
                    }
                }
                _ => {}
            }
        }
    }

    /// Select sums with a known value representation. An external signature
    /// or an unsupported container pins the representation for the entire CU.
    pub fn plan_value_sums(
        module: &Module,
        resolved_types: &HashMap<crate::ast::ExprId, crate::types::ResolvedType>,
    ) -> ValueSumPlan {
        if Self::a4_value_sums_disabled() {
            return ValueSumPlan::default();
        }
        let mut poisoned: HashSet<String> = HashSet::new();

        // (a) declarations: fields, variant payloads, newtype/alias targets.
        for item in &module.items {
            match item {
                Item::Type(t) => match &t.kind {
                    TypeDeclKind::Record(fields) => {
                        for f in fields {
                            Self::a4_collect_poisoned_from_typeref(&f.ty, &mut poisoned);
                        }
                    }
                    TypeDeclKind::NamedTuple(fields) => {
                        for f in fields {
                            Self::a4_collect_poisoned_from_typeref(&f.ty, &mut poisoned);
                        }
                    }
                    TypeDeclKind::Sum(variants) => {
                        for v in variants {
                            match &v.kind {
                                crate::ast::SumVariantKind::Unit => {}
                                crate::ast::SumVariantKind::Tuple(tys) => {
                                    for ty in tys {
                                        Self::a4_collect_poisoned_from_typeref(ty, &mut poisoned);
                                    }
                                }
                                crate::ast::SumVariantKind::Record(fields) => {
                                    for f in fields {
                                        Self::a4_collect_poisoned_from_typeref(
                                            &f.ty, &mut poisoned);
                                    }
                                }
                            }
                        }
                    }
                    TypeDeclKind::Newtype(inner) | TypeDeclKind::Alias(inner) => {
                        Self::a4_collect_poisoned_from_typeref(inner, &mut poisoned);
                    }
                    _ => {}
                },
                Item::Fn(f) => {
                    // An `external` signature pins a C ABI we do not own.
                    let is_external = matches!(f.body, crate::ast::FnBody::External);
                    for p in &f.params {
                        Self::a4_collect_poisoned_from_typeref(&p.ty, &mut poisoned);
                        if is_external {
                            Self::a4_collect_named_leaves(&p.ty, &mut poisoned);
                        }
                    }
                    if let Some(r) = &f.return_type {
                        Self::a4_collect_poisoned_from_typeref(r, &mut poisoned);
                        if is_external {
                            Self::a4_collect_named_leaves(r, &mut poisoned);
                        }
                    }
                }
                _ => {}
            }
        }

        // (b) expressions, via the checker's own annotations.
        for rt in resolved_types.values() {
            Self::a4_collect_poisoned_from_resolved(rt, &mut poisoned);
        }

        // (b2) variant-name collisions. When two sums declare the same variant
        // name, the emitter's variant->sum resolution is first-wins and can name
        // the WRONG sum for an expression's C type (`find_variant_compat`, and the
        // `crossmod_samename_method_lastwins` fixture is exactly that shape). While
        // both sums were heap pointers the emitter papered over it with an explicit
        // `(Nova_X*)` cast; an inline value cannot be cast that way, so the latent
        // mis-resolution turns into "assigning to NovaValue_A from NovaValue_B".
        // Fixing the resolution is not this atom's job, so an ambiguous sum stays
        // on the heap.
        {
            let mut variant_owner: HashMap<String, String> = HashMap::new();
            for item in &module.items {
                let Item::Type(t) = item else { continue };
                let TypeDeclKind::Sum(variants) = &t.kind else { continue };
                for v in variants {
                    match variant_owner.get(&v.name) {
                        Some(prev) if prev != &t.name => {
                            poisoned.insert(prev.clone());
                            poisoned.insert(t.name.clone());
                        }
                        Some(_) => {}
                        None => {
                            variant_owner.insert(v.name.clone(), t.name.clone());
                        }
                    }
                }
            }
        }

        // (b3) sums returned by an AMBIGUOUSLY NAMED method. When the same method
        // name is declared on more than one receiver type, the emitter's C-type
        // inference resolves the call's TYPE by the last registration while the
        // CALL itself resolves correctly -- `Node @kind_of() -> NodeKind` next to
        // `Interner @kind_of(int) -> TypeKind` (registry #696, fixture
        // `crossmod_samename_method_lastwins`). The emitted comparison then read
        // `((Nova_TypeKind*)(expr))->tag` on a `Nova_NodeKind*`, which C accepted
        // because the cast was explicit and both were pointers. An inline value
        // cannot be cast that way, so the mis-inference stops being survivable.
        // The mis-inference itself is a live defect and OLDER than this atom; it
        // is not A4's to fix, so the sums it can name stay on the heap.
        {
            let mut recv_of_method: HashMap<&str, HashSet<&str>> = HashMap::new();
            for item in &module.items {
                if let Item::Fn(f) = item {
                    if let Some(rv) = &f.receiver {
                        recv_of_method
                            .entry(f.name.as_str())
                            .or_default()
                            .insert(rv.type_name.as_str());
                    }
                }
            }
            for item in &module.items {
                let Item::Fn(f) = item else { continue };
                if f.receiver.is_none() {
                    continue;
                }
                let ambiguous = recv_of_method
                    .get(f.name.as_str())
                    .map_or(false, |rs| rs.len() > 1);
                if !ambiguous {
                    continue;
                }
                if let Some(rt) = &f.return_type {
                    Self::a4_collect_named_leaves(rt, &mut poisoned);
                }
            }
        }

        let mut definitions = HashMap::new();
        for item in &module.items {
            if let Item::Type(td) = item {
                if td.generics.is_empty()
                    && definitions.insert(td.name.as_str(), td.span).is_some_and(|span| span != td.span)
                {
                    poisoned.insert(td.name.clone());
                }
            }
        }
        let mut candidates = HashSet::new();
        // (c) candidates.
        for item in &module.items {
            let Item::Type(t) = item else { continue };
            let TypeDeclKind::Sum(variants) = &t.kind else { continue };
            if variants.is_empty() {
                continue;
            }
            if !t.generics.is_empty() {
                continue;
            }
            if RUNTIME_DEFINED_TYPES.contains(&t.name.as_str()) {
                continue;
            }
            if A4_RUNTIME_ABI_SUMS.contains(&t.name.as_str()) {
                continue;
            }
            // A colliding simple name is emitted under a module-qualified base;
            // that second naming axis is not worth crossing with a second ABI in
            // the first behaviour-changing atom.
            if poisoned.contains(&t.name) {
                continue;
            }
            if !t.attrs.is_empty()
                && variants.iter().any(|v| !matches!(v.kind, SumVariantKind::Unit))
            {
                continue;
            }
            candidates.insert(t.name.clone());
        }

        let types: HashMap<_, _> = module.items.iter().filter_map(|item| match item {
            Item::Type(td) if td.generics.is_empty() => Some((td.name.as_str(), td)),
            _ => None,
        }).collect();

        loop {
            let mut graph = SumLayoutGraph {
                types: types.clone(),
                candidates: &candidates,
                active: HashSet::new(),
                memo: HashMap::new(),
            };
            let layouts: HashMap<_, _> = candidates.iter()
                .filter_map(|name| graph.named(name).map(|layout| (name.clone(), layout)))
                .collect();
            if layouts.len() == candidates.len() {
                let unit_only = layouts.keys().filter(|name| {
                    let TypeDeclKind::Sum(variants) = &types[name.as_str()].kind else { return false };
                    variants.iter().all(|variant| matches!(variant.kind, SumVariantKind::Unit))
                }).cloned().collect();
                return ValueSumPlan { layouts, unit_only };
            }
            candidates.retain(|name| layouts.contains_key(name));
        }
    }

    pub fn set_value_sum_plan(&mut self, plan: ValueSumPlan) {
        self.value_sum_plan = Some(plan);
    }

    pub(super) fn apply_value_sum_plan(&mut self, plan: &ValueSumPlan) {
        self.value_sum_names = plan.layouts.keys().cloned().collect();
        self.value_sum_layouts = plan.layouts.iter()
            .filter(|(name, _)| !plan.unit_only.contains(*name))
            .map(|(name, layout)| (format!("NovaValue_{name}"), *layout))
            .collect();
        if std::env::var("NOVA_DETECT_A4").is_ok_and(|value| value == "1") {
            let mut names: Vec<_> = self.value_sum_names.iter().map(String::as_str).collect();
            names.sort_unstable();
            eprintln!("[a4-valuesum] eligible={} names={}", names.len(), names.join(","));
        }
    }

    fn variant_fields(variant: &SumVariant) -> Vec<(String, &TypeRef)> {
        match &variant.kind {
            SumVariantKind::Unit => Vec::new(),
            SumVariantKind::Tuple(types) => types.iter().enumerate()
                .map(|(index, ty)| (format!("_{index}"), ty))
                .collect(),
            SumVariantKind::Record(fields) => fields.iter()
                .map(|field| (Self::mangle_field_name(&field.name), &field.ty))
                .collect(),
        }
    }

    fn variant_has_fields(variant: &SumVariant) -> bool {
        match &variant.kind {
            SumVariantKind::Unit => false,
            SumVariantKind::Tuple(fields) => !fields.is_empty(),
            SumVariantKind::Record(fields) => !fields.is_empty(),
        }
    }

    fn indirect_payload_name(sum: &str, variant: &str) -> String {
        format!("NovaSumPayload_{sum}_{}", Self::mangle_field_name(variant))
    }

    /// Pull Option definitions required by sum payloads into the same graph.
    /// Their helper declarations and definitions stay in the original buffers.
    pub(super) fn register_sum_option_dependencies(&mut self) {
        let mut work: Vec<_> = self.pending_value_nodes.iter()
            .filter(|(name, _, _)| self.value_sum_layouts.contains_key(name)
                || name.starts_with("NovaSumPayload_"))
            .flat_map(|(_, fields, _)| fields.iter().cloned())
            .collect();
        let mut seen = HashSet::new();
        while let Some(c_type) = work.pop() {
            let Some(name) = c_type.strip_prefix("NovaOpt_") else { continue };
            if !seen.insert(c_type.clone()) {
                continue;
            }
            let inner = self.novaopt_value_types.borrow().get(name).cloned();
            let Some(inner) = inner else { continue };
            let needle = format!("typedef struct {c_type} {{");
            let take = |text: &mut String| -> Option<String> {
                let start = text.find(&needle)?;
                let end = start + text[start..].find('\n')? + 1;
                Some(text.drain(start..end).collect())
            };
            let definition = take(&mut self.novaopt_typedefs_buf.borrow_mut())
                .or_else(|| take(&mut self.novaopt_vr_typedefs_buf.borrow_mut()))
                .or_else(|| self.pending_value_nodes.iter_mut().find_map(|(_, _, text)| take(text)));
            if let Some(definition) = definition {
                self.pending_value_nodes.push((c_type, vec![inner.clone()], definition));
                work.push(inner);
            }
        }
    }

    pub(super) fn emit_named_sum_payload_argument(
        &mut self, expr: &Expr, sum: &str, variant_key: &str, field: &str,
    ) -> Result<String, String> {
        let target = self.value_sum_names.contains(sum)
            .then(|| self.record_variant_field_types.get(&format!("{variant_key}::{field}")))
            .flatten()
            .cloned();
        self.emit_sum_payload_argument(expr, target.as_deref())
    }

    pub(super) fn emit_sum_payload_argument(
        &mut self, expr: &Expr, target: Option<&str>,
    ) -> Result<String, String> {
        if let Some((suffix, inner)) = target.and_then(|ty| {
            Some((ty.strip_prefix("NovaOpt_")?, self.pattern_option_payload(ty)?))
        }) {
            let is_option_member = |expr: &Expr, variant: &str| match &expr.kind {
                ExprKind::Ident(name) => name == variant && !self.var_types.contains_key(name),
                ExprKind::Path(parts) => parts.len() == 2 && parts[0] == "Option" && parts[1] == variant,
                ExprKind::Member { obj, name } =>
                    name == variant && matches!(&obj.kind, ExprKind::Ident(name) if name == "Option"),
                _ => false,
            };
            let resolves_to_option = self.resolved_variant_ctors.get(&expr.id)
                .is_none_or(|(sum, _)| sum == "Option");
            if resolves_to_option && is_option_member(expr, "None") {
                return Ok(self.option_none_expr(suffix));
            }
            if let ExprKind::Call { func, args, .. } = &expr.kind {
                if resolves_to_option && args.len() == 1 && is_option_member(func, "Some")
                    && !self.resolved_callees.contains_key(&expr.id)
                {
                    let value = self.emit_sum_payload_argument(args[0].expr(), Some(&inner))?;
                    return Ok(self.option_some_expr(suffix, &value));
                }
            }
        }
        self.emit_expr(expr)
    }

    pub(super) fn pattern_option_payload(&self, c_type: &str) -> Option<String> {
        let name = c_type.strip_prefix("NovaOpt_")?;
        self.novaopt_value_types.borrow().get(name).cloned()
    }

    pub(super) fn nested_pattern_option_payload(&self, c_type: &str) -> Option<String> {
        if Self::a4_value_sums_disabled() {
            return c_type.strip_prefix("NovaOpt_").map(str::to_owned);
        }
        self.pattern_option_payload(c_type)
            .or_else(|| c_type.strip_prefix("NovaOpt_").map(str::to_owned))
    }

    pub(super) fn value_sum_pattern_field(&self, sum: &str, variant: &str, field: usize) -> Option<String> {
        if !self.value_sum_names.contains(sum) {
            return None;
        }
        self.sum_schemas.get(sum)?.get(variant)?.get(field).cloned()
    }

    pub(super) fn value_sum_schema_name<'a>(&self, c_type: &'a str) -> Option<&'a str> {
        c_type.trim_end_matches('*').trim().strip_prefix("NovaValue_")
            .filter(|name| self.value_sum_names.contains(*name))
    }

    pub(super) fn pattern_sum_schema_name<'a>(&self, c_type: &'a str) -> &'a str {
        self.value_sum_schema_name(c_type)
            .unwrap_or_else(|| Self::debt_strip_nova_prefix_or_empty(c_type.trim_end_matches('*').trim()))
    }

    pub(super) fn sum_match_payload_field(
        &self, sum: &str, c_type: &str, sum_name: &str, variant: &str, field: &str,
    ) -> String {
        if self.value_sum_names.contains(sum_name) && !c_type.ends_with('*') {
            return self.sum_payload_field(sum, &self.a4_sum_c_type(sum_name), variant, field);
        }
        self.sum_payload_field(sum, c_type, variant, field)
    }

    pub(super) fn sum_payload_field(
        &self, sum: &str, c_type: &str, variant: &str, field: &str,
    ) -> String {
        let type_name = c_type.strip_prefix("NovaValue_");
        let sum_access = if type_name.is_some() && !c_type.ends_with('*') { "." } else { "->" };
        let payload_access = if type_name.is_some_and(|name| self.indirect_sum_variants
            .contains(&(name.to_string(), variant.to_string()))) { "->" } else { "." };
        let variant = Self::mangle_field_name(variant);
        format!("{sum}{sum_access}payload.{variant}{payload_access}{field}")
    }

    /// A4: forward-decl + `type_aliases` registration for an eligible sum.
    /// Returns `false` when the sum is not eligible, so the caller falls through
    /// to the ordinary `Nova_X` forward decl.
    ///
    /// Registering the alias HERE is what makes every later pass agree:
    /// `resolved_named_to_c` consults `type_aliases` first, so the sum lowers to
    /// `NovaValue_X` everywhere, and because that name carries the `NovaValue_`
    /// prefix, `is_value_type` recognises it and the `.`-versus-`->` oracle flips
    /// for free at its seven consumers.
    pub(super) fn a4_fwd_decl_value_sum(&mut self, t: &crate::ast::TypeDecl, fb: &str) -> bool {
        if !self.value_sum_names.contains(&t.name) {
            return false;
        }
        let TypeDeclKind::Sum(variants) = &t.kind else { return false };
        // A by-value field needs the complete definition here. A7 only uses
        // this early path when every field type is in the prelude.
        let mut decl = String::new();
        decl.push_str("typedef enum {
");
        for v in variants {
            match v.discriminant {
                Some(d) => decl.push_str(&format!("    NOVA_TAG_{}_{} = {},
", fb, v.name, d)),
                None => decl.push_str(&format!("    NOVA_TAG_{}_{},
", fb, v.name)),
            }
        }
        decl.push_str(&format!("}} Nova_{}_Tag;
", fb));
        decl.push_str(&format!("typedef struct NovaValue_{0} NovaValue_{0};
", fb));
        if !self.value_sum_layouts.contains_key(&format!("NovaValue_{fb}")) {
            decl.push_str(&format!(
                "struct NovaValue_{} {{ Nova_{}_Tag tag; }};\n", fb, fb));
        }
        self.user_type_fwd_decls.push_str(&decl);
        self.type_aliases
            .insert(t.name.clone(), format!("NovaValue_{}", fb));
        true
    }

    /// A4: a bare unit-variant used where the expected type is erased. A HEAP
    /// sum's constructor returns a pointer, which this site boxes into `nova_int`;
    /// a VALUE sum's returns a struct, and casting a struct to an integer is not
    /// C. Emit the call unboxed in that case.
    pub(super) fn a4_unit_variant_ctor(
        &self,
        sum_key: &str,
        ctor_prefix: &str,
        variant: &str,
    ) -> String {
        if self.value_sum_names.contains(sum_key) {
            return format!("nova_make_{}_{}()", ctor_prefix, variant);
        }
        format!("(nova_int)(intptr_t)nova_make_{}_{}()", ctor_prefix, variant)
    }

    /// A4: the C type of a sum VALUE, for the C-type inference paths that used
    /// to hardcode `Nova_<X>*`. An eligible sum is an inline struct with no star;
    /// everything else keeps the heap-pointer spelling byte for byte.
    ///
    /// These paths matter more than they look. A `let` with no annotation takes
    /// its declared C type from the inferred type of its right-hand side, and
    /// `callnorm` rewrites every call into exactly such lets
    /// (`__nova_arg_src<k>`), so a stale `Nova_X*` here surfaces as an
    /// "unknown type name" on an argument temp far from any sum code.
    pub(super) fn a4_sum_c_type(&self, sum_name: &str) -> String {
        if self.value_sum_names.contains(sum_name) {
            return format!("NovaValue_{}", sum_name);
        }
        format!("Nova_{}*", sum_name)
    }

    /// A4: `sum as int` yields the DISCRIMINANT (D52, spec 02-types.md:331).
    /// The pointer form re-casts and reads `->tag`; an inline value sum reads
    /// `.tag` off the value with no cast at all. Without this the value form
    /// falls through to a plain C cast of a struct to an integer, which is not
    /// C -- caught by `d52_sumint`'s `D52Red as int == 0`.
    pub(super) fn a4_sum_as_int_cast(
        &self,
        inner_c_ty: &str,
        target_c: &str,
        v: &str,
    ) -> Option<String> {
        let bare = inner_c_ty.strip_prefix("NovaValue_")?;
        if inner_c_ty.ends_with('*') || !self.value_sum_names.contains(bare) {
            return None;
        }
        if !matches!(target_c,
            "nova_int" | "int64_t" | "int32_t" | "int16_t" | "int8_t"
            | "nova_uint" | "uint64_t" | "uint32_t" | "uint16_t" | "nova_byte" | "uint8_t")
        {
            return None;
        }
        Some(format!("(({})(({}).tag))", target_c, v))
    }

    /// Value sum equality uses the common payload comparison when needed.
    pub(super) fn a4_value_sum_eq(&self, cty: &str, l: &str, r: &str) -> Option<String> {
        let bare = cty.strip_prefix("NovaValue_")?;
        if cty.ends_with('*') || !self.value_sum_names.contains(bare) {
            return None;
        }
        if self.value_sum_layouts.contains_key(cty) {
            if self.struct_eq_stack.borrow().contains(&bare.to_string()) {
                return Some(self.emit_named_struct_eq_call(bare, l, r));
            }
            self.struct_eq_stack.borrow_mut().push(bare.to_string());
            let comparison = self.structural_eq_body_for_ptr(bare, cty, l, r, 0);
            self.struct_eq_stack.borrow_mut().pop();
            return Some(comparison);
        }
        Some(format!("(({}).tag == ({}).tag)", l, r))
    }

    /// A4: is this match scrutinee an inline value sum, so its tag is read with
    /// `.`? Both the Nova-level name and the already-lowered C type are consulted
    /// because the scrutinee arrives by either route depending on the arm.
    pub(super) fn a4_is_value_sum_scrutinee(&self, type_name: &str, scr_ty: &str) -> bool {
        self.value_sum_names.contains(type_name)
            || (scr_ty.starts_with("NovaValue_") && !scr_ty.ends_with('*'))
    }

    /// Emit constructors for the value layout declared in the forward pass.
    pub(super) fn emit_value_sum_type(&mut self, name: &str, variants: &[SumVariant]) -> Result<bool, String> {
        if !self.value_sum_names.contains(name) {
            return Ok(false);
        }
        let mut schema = HashMap::new();
        let c_name = format!("NovaValue_{name}");
        let mut definition = format!("struct {c_name} {{ Nova_{name}_Tag tag; union {{\n");
        let mut dependencies = Vec::new();
        for v in variants {
            let fields: Vec<_> = Self::variant_fields(v).into_iter()
                .map(|(field, ty)| self.type_ref_to_c(ty).map(|c_type| (field, c_type)))
                .collect::<Result<_, _>>()?;
            if !fields.is_empty() {
                let member = Self::mangle_field_name(&v.name);
                let mut payload_definition = String::new();
                for (field, c_type) in &fields {
                    payload_definition.push_str(&format!("        {c_type} {field};\n"));
                }
                let field_types = fields.iter().map(|(_, c_type)| c_type.clone());
                if v.indirect {
                    let payload = Self::indirect_payload_name(name, &v.name);
                    self.indirect_sum_variants.insert((name.to_string(), v.name.clone()));
                    definition.push_str(&format!("    struct {payload} *{member};\n"));
                    self.pending_value_nodes.push((
                        payload.clone(), field_types.collect(),
                        format!("struct {payload} {{\n{payload_definition}}};\n"),
                    ));
                } else {
                    definition.push_str(&format!("    struct {{\n{payload_definition}    }} {member};\n"));
                    dependencies.extend(field_types);
                }
            }
            let args = fields.iter().enumerate().map(|(i, (_, t))| format!("{t} _{i}"))
                .collect::<Vec<_>>().join(", ");
            let params = if args.is_empty() { "void" } else { &args };
            let var = &v.name;
            self.line(&format!(
                "{storage}{c_name} nova_make_{name}_{var}({params}) {{",
                storage = self.top_level_storage()
            ));
            self.indent += 1;
            self.line(&format!("{c_name} _r;"));
            self.line(&format!("_r.tag = NOVA_TAG_{name}_{var};"));
            if v.indirect && !fields.is_empty() {
                let member = format!("_r.payload.{}", Self::mangle_field_name(var));
                self.line(&format!("{member} = nova_alloc(sizeof(*{member}));"));
            }
            for (i, (field, _)) in fields.iter().enumerate() {
                let target = self.sum_payload_field("_r", &c_name, var, field);
                self.line(&format!("{target} = _{i};"));
            }
            self.line("return _r;");
            self.indent -= 1;
            self.line("}");
            self.line("");
            if let SumVariantKind::Record(record) = &v.kind {
                self.record_variant_field_order.insert(
                    format!("{name}::{var}"), record.iter().map(|f| f.name.clone()).collect(),
                );
                for (field, (_, c_type)) in record.iter().zip(&fields) {
                    self.record_variant_field_types.insert(
                        format!("{name}::{var}::{}", field.name), c_type.to_string(),
                    );
                }
            }
            schema.insert(var.clone(), fields.into_iter().map(|(_, c)| c).collect());
        }
        if self.value_sum_layouts.contains_key(&c_name) {
            definition.push_str("} payload; };\n");
            self.pending_value_nodes.push((c_name.clone(), dependencies, definition));
        }
        let variant_order: Vec<String> = variants.iter().map(|v| v.name.clone()).collect();
        self.sum_schema_registry.register_user_sum(
            name, &schema, &c_name,
            crate::codegen::sum_schema_registry::SumAbi::ValueTagPayload, &variant_order,
        );
        self.sum_schemas.insert(name.to_string(), schema);
        Ok(true)
    }
}

/// The by-value edges used to determine the layout before signatures are
/// lowered. Pointer fields and indirect variants do not depend on pointee size.
struct SumLayoutGraph<'a> {
    types: HashMap<&'a str, &'a crate::ast::TypeDecl>,
    candidates: &'a HashSet<String>,
    active: HashSet<String>,
    memo: HashMap<String, Option<(i64, i64)>>,
}

impl SumLayoutGraph<'_> {
    fn align(size: i64, alignment: i64) -> Option<i64> {
        Some(size.checked_add(alignment - 1)? / alignment * alignment)
    }

    fn fields<'a>(&mut self, fields: impl IntoIterator<Item = &'a TypeRef>) -> Option<(i64, i64)> {
        let (mut size, mut alignment) = (0_i64, 1);
        for field in fields {
            let (field_size, field_align) = self.layout(field)?;
            size = Self::align(size, field_align)?.checked_add(field_size)?;
            alignment = alignment.max(field_align);
        }
        Some((Self::align(size, alignment)?, alignment))
    }

    fn layout(&mut self, ty: &TypeRef) -> Option<(i64, i64)> {
        match ty {
            TypeRef::Named { path, generics, .. }
                if path.len() == 1 && path[0] == "Option" && generics.len() == 1 =>
            {
                let inner = &generics[0];
                if self.option_uses_null(inner, &mut HashSet::new())? {
                    CEmitter::c_leaf_size_align("void*")
                } else {
                    let (size, alignment) = self.layout(inner)?;
                    let (tag_size, tag_align) = CEmitter::c_leaf_size_align("int32_t")?;
                    let offset = Self::align(tag_size, alignment)?;
                    let alignment = alignment.max(tag_align);
                    Some((Self::align(offset.checked_add(size)?, alignment)?, alignment))
                }
            }
            TypeRef::Named { path, generics, .. } if path.len() == 1 && generics.is_empty() => {
                self.named(&path[0])
            }
            TypeRef::Array(..) | TypeRef::Pointer(..) | TypeRef::Ref(..) => {
                CEmitter::c_leaf_size_align("void*")
            }
            TypeRef::Tuple(items, _) if !items.is_empty() => self.fields(items),
            TypeRef::FixedArray(n, elem, _) if *n > 0 => {
                let (size, alignment) = self.layout(elem)?;
                Some((size.checked_mul(i64::try_from(*n).ok()?)?, alignment))
            }
            TypeRef::Readonly(inner, _) | TypeRef::Mut(inner, _) | TypeRef::Uninit(inner, _) => {
                self.layout(inner)
            }
            _ => None,
        }
    }

    fn option_uses_null(&self, ty: &TypeRef, seen: &mut HashSet<String>) -> Option<bool> {
        match ty {
            TypeRef::Pointer(..) | TypeRef::Ref(..) | TypeRef::Array(..) => Some(true),
            TypeRef::Readonly(inner, _) | TypeRef::Mut(inner, _) | TypeRef::Uninit(inner, _) => {
                self.option_uses_null(inner, seen)
            }
            TypeRef::Tuple(..) | TypeRef::FixedArray(..) => Some(false),
            TypeRef::Named { path, generics, .. } if path.len() == 1 => {
                let name = &path[0];
                if name == "Option" || CEmitter::primitive_name_to_c(name).is_some() {
                    return Some(false);
                }
                let decl = self.types.get(name.as_str())?;
                if !generics.is_empty() || !seen.insert(name.clone()) {
                    return None;
                }
                match &decl.kind {
                    TypeDeclKind::Sum(_) => Some(!self.candidates.contains(name)),
                    TypeDeclKind::Record(_) => Some(decl.allocation.is_heap()),
                    TypeDeclKind::NamedTuple(_) => Some(false),
                    TypeDeclKind::Alias(inner) | TypeDeclKind::Newtype(inner) => self.option_uses_null(inner, seen),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn named(&mut self, name: &str) -> Option<(i64, i64)> {
        if let Some(c_type) = CEmitter::primitive_name_to_c(name) {
            return CEmitter::c_leaf_size_align(c_type);
        }
        if let Some(layout) = self.memo.get(name) {
            return *layout;
        }
        let decl = *self.types.get(name)?;
        if !decl.generics.is_empty() || !self.active.insert(name.to_string()) {
            return None;
        }
        let result = match &decl.kind {
            TypeDeclKind::Sum(variants) if self.candidates.contains(name) => self.sum(variants),
            TypeDeclKind::Sum(_) => CEmitter::c_leaf_size_align("void*"),
            TypeDeclKind::Record(_) if decl.allocation.is_heap() => CEmitter::c_leaf_size_align("void*"),
            TypeDeclKind::Record(fields) if !fields.is_empty() => {
                self.fields(fields.iter().map(|field| &field.ty))
            }
            TypeDeclKind::NamedTuple(fields) if !fields.is_empty() => {
                self.fields(fields.iter().map(|field| &field.ty))
            }
            TypeDeclKind::Alias(ty) | TypeDeclKind::Newtype(ty) => self.layout(ty),
            _ => None,
        };
        self.active.remove(name);
        self.memo.insert(name.to_string(), result);
        result
    }

    fn sum(&mut self, variants: &[SumVariant]) -> Option<(i64, i64)> {
        if variants.iter().all(|variant| matches!(variant.kind, SumVariantKind::Unit)) {
            // The unfenced unit-only path emits a native C enum even if a
            // discriminant needs more than a signed 32-bit tag.
            let (mut next, mut min, mut max) = (0_i128, 0_i128, 0_i128);
            for variant in variants {
                let tag = variant.discriminant.map(i128::from).unwrap_or(next);
                min = min.min(tag);
                max = max.max(tag);
                next = tag + 1;
            }
            let fits_c_int = i32::try_from(min).is_ok() && i32::try_from(max).is_ok();
            let fits_c_uint = min == 0 && u32::try_from(max).is_ok();
            return Some(if fits_c_int || fits_c_uint { (4, 4) } else { (8, 8) });
        }
        let (tag_size, tag_align) = CEmitter::c_leaf_size_align("int32_t")?;
        let (mut union_size, mut union_align) = (0, 1);
        let mut next_discriminant = 0;
        for variant in variants {
            let discriminant = i32::try_from(variant.discriminant.unwrap_or(next_discriminant)).ok()?;
            next_discriminant = i64::from(discriminant) + 1;
            if matches!(variant.kind, SumVariantKind::Unit) {
                continue;
            }
            if !CEmitter::variant_has_fields(variant) {
                return None;
            }
            let (size, alignment) = if variant.indirect {
                CEmitter::c_leaf_size_align("void*")?
            } else {
                self.fields(CEmitter::variant_fields(variant).into_iter().map(|(_, ty)| ty))?
            };
            union_size = union_size.max(size);
            union_align = union_align.max(alignment);
        }
        let alignment = tag_align.max(union_align);
        let size = Self::align(tag_size, union_align)?.checked_add(union_size)?;
        Some((Self::align(size, alignment)?, alignment))
    }
}
