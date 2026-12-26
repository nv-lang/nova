//! D531 and D532. Resolve field and variant descriptors after D511, before the ordinary expression
//! pass. Every generated read is an ordinary member on its original receiver.
use super::*;
use crate::ast::*;
use crate::from_items::{item_walk, w_block, w_expr, Ctx, Visit};
use std::collections::HashMap;

use std::borrow::Cow;

// In expression position one bracketed argument parses as Index. Recover
// the type spelling only in a field source, after excluding value bindings.
fn written_type(e: &Expr) -> Option<TypeRef> {
    let (base, generics) = match &e.kind {
        ExprKind::Index { obj, index } => (obj.as_ref(), vec![written_type(index)?]),
        ExprKind::TurboFish { base, type_args } => (base.as_ref(), type_args.clone()),
        _ => (e, vec![]),
    };
    let path = match &base.kind {
        ExprKind::Ident(n) => vec![n.clone()],
        ExprKind::Path(p) => p.clone(),
        ExprKind::Member { obj, name } => {
            let TypeRef::Named {
                mut path, generics, ..
            } = written_type(obj)?
            else {
                return None;
            };
            if !generics.is_empty() {
                return None;
            }
            path.push(name.clone());
            path
        }
        _ => return None,
    };
    Some(TypeRef::Named {
        path,
        generics,
        span: e.span,
    })
}

fn source(e: &Expr) -> Option<(Cow<'_, Expr>, bool)> {
    // The parser represents Type.member as a path, unlike obj.member.
    if let ExprKind::Path(parts) = &e.kind {
        if parts.len() > 1 && matches!(parts.last()?.as_str(), "fields" | "variants") {
            return Some((
                Cow::Owned(Expr::new(
                    ExprKind::Path(parts[..parts.len() - 1].to_vec()),
                    e.span,
                )),
                false,
            ));
        }
    }
    let (base, "fields" | "variants") = member_of(e)? else {
        return None;
    };
    if let Some((id, "type")) = member_of(base) {
        Some((Cow::Borrowed(id), true))
    } else {
        Some((Cow::Borrowed(base), false))
    }
}

// Only type paths can denote the metadata source. A field on a value
// (including a method with this spelling) keeps its ordinary meaning.
fn variant_base(expr: &Expr) -> Option<TypeRef> {
    let candidate = match &expr.kind {
        ExprKind::Member { name, .. } => name == "variants",
        ExprKind::Path(parts) => parts.last().is_some_and(|p| p == "variants"),
        _ => false,
    };
    if !candidate {
        return None;
    }
    let (base, false) = source(expr)? else {
        return None;
    };
    let ty = written_type(&base)?;
    if matches!(&ty, TypeRef::Named{path,..} if path.last()?.starts_with(char::is_uppercase)) {
        Some(ty)
    } else {
        None
    }
}

#[derive(Default)]
struct Scan(bool);
impl Visit for Scan {
    fn fn_block(&mut self, _: &mut FnDecl) -> bool {
        self.0
    }
    fn sig(&mut self, _: &mut FnSigBody) -> bool {
        self.0
    }
    fn stmt(&mut self, _: &mut Stmt, _: Ctx) -> bool {
        self.0
    }
    fn let_decl(&mut self, _: &mut LetDecl) -> bool {
        self.0
    }
    fn expr(&mut self, e: &mut Expr) -> bool {
        if let ExprKind::For { iter, .. } = &e.kind {
            self.0 |= source(iter).is_some();
        } else {
            self.0 |= variant_base(e).is_some();
        }
        self.0
    }
}

pub(crate) fn lower(module: &mut Module) -> Result<bool, Vec<Diagnostic>> {
    let mut scan = Scan::default();
    for item in &mut module.items {
        item_walk(&mut scan, item);
    }
    if !scan.0 {
        return Ok(false);
    }
    // Resolve names before expansion drops zero-trip bodies or replaces
    // calls with private specializations.
    let mut names = Vec::new();
    NameResCtx::build(module).check_module(module, &mut names);
    if !names.is_empty() {
        return Err(names);
    }
    let snapshot = module.clone();
    let mut templates: HashMap<String, Vec<&FnDecl>> = HashMap::new();
    let mut template_spans = std::collections::HashSet::new();
    for (item, original) in module.items.iter_mut().zip(snapshot.items.iter()) {
        let Item::Fn(f) = original else { continue };
        if f.generics.is_empty() || f.receiver.is_some() {
            continue;
        }
        let mut find = Scan::default();
        item_walk(&mut find, item);
        if find.0 {
            templates.entry(f.name.clone()).or_default().push(f);
            template_spans.insert(f.span);
        }
    }
    let mut sig = crate::sig_registry::SigRegistry::build_base(&snapshot);
    for builtin in crate::codegen::external_registry::builtin_sig_modules() {
        sig.merge_module_fns(builtin);
    }
    let arena = FnDeclArena::new();
    let mut ctx = TypeCheckCtx::build(&snapshot, &arena, &sig);
    ctx.record_expr_types = true;
    // This probe provides source types and access context. The unexpanded
    // loop is not executable yet; final checking runs on the expanded unit.
    ctx.check_module(&snapshot, &mut Vec::new());
    let mut pass = Traversal {
        ctx: &ctx,
        vars: HashMap::new(),
        bindings: vec![],
        shadowed: vec![],
        errors: vec![],
        uses: Vec::new(),
        closure_depth: 0,
        templates,
        instances: HashMap::new(),
        pending: vec![],
        subst: HashMap::new(),
        serial: 0,
    };
    module
        .items
        .retain(|item| !matches!(item,Item::Fn(f) if template_spans.contains(&f.span)));
    for item in &mut module.items {
        item_walk(&mut pass, item);
    }
    while let Some((mut item, subst)) = pass.pending.pop() {
        pass.subst = subst;
        item_walk(&mut pass, &mut item);
        module.items.push(item);
    }
    for (id, name) in pass.uses {
        if let Some(peer) = module.peer_files.iter_mut().find(|peer| peer.file_id == id) {
            peer.imported_item_names.insert(name);
        }
    }
    if pass.errors.is_empty() {
        Ok(pass.serial > 0 || !template_spans.is_empty())
    } else {
        Err(pass.errors)
    }
}

enum Step {
    Record,
    Variant {
        owner: String,
        payload: SumVariantKind,
    },
    Payload {
        positional: bool,
    },
}

struct Binding {
    step: Step,
    depth: usize,
    owner: Span,
    key: String,
    descriptor: Described,
}

struct Traversal<'c, 'm> {
    ctx: &'c TypeCheckCtx<'m>,
    vars: HashMap<String, TypeRef>,
    bindings: Vec<Binding>,
    shadowed: Vec<Vec<(usize, String)>>,
    errors: Vec<Diagnostic>,
    uses: Vec<(crate::diag::FileId, String)>,
    closure_depth: usize,
    serial: usize,
    templates: HashMap<String, Vec<&'m FnDecl>>,
    instances: HashMap<(Span, String), String>,
    pending: Vec<(Item, HashMap<String, TypeRef>)>,
    subst: HashMap<String, TypeRef>,
}

impl<'c, 'm> Traversal<'c, 'm> {
    // Generic bodies must see the concrete arguments before enumeration.
    // Key by the resolved declaration and nominal arguments, not call order.
    fn specialize(&mut self, e: &mut Expr) {
        let ExprKind::Call { func, args, .. } = &mut e.kind else {
            return;
        };
        let (name, explicit) = match &func.kind {
            ExprKind::Ident(n) => (n.as_str(), None),
            ExprKind::TurboFish { base, type_args } => match &base.kind {
                ExprKind::Ident(n) => (n.as_str(), Some(type_args)),
                _ => return,
            },
            _ => return,
        };
        let Some(overloads) = self.templates.get(name) else {
            return;
        };
        let resolved = self.ctx.resolved_callees.borrow().get(&e.id).copied();
        let Some(template) = overloads
            .iter()
            .copied()
            .find(|f| resolved.map_or(overloads.len() == 1, |sp| sp == f.span))
        else {
            return;
        };
        let subst = if let Some(ts) = explicit {
            if ts.len() != template.generics.len() {
                self.errors.push(Diagnostic::new(
                    "[E_FIELD_ITERATION_SOURCE] wrong number of traversal type arguments",
                    e.span,
                ));
                return;
            }
            template
                .generics
                .iter()
                .zip(ts)
                .map(|(g, t)| (g.name.clone(), t.clone()))
                .collect()
        } else {
            let Some(actual) = args
                .iter()
                .map(|arg| self.inferred(arg.expr()))
                .collect::<Option<Vec<_>>>()
            else {
                self.errors.push(Diagnostic::new("[E_FIELD_ITERATION_SOURCE] cannot infer the concrete arguments of this traversal",e.span));
                return;
            };
            let Ok(mapping) = crate::const_fn_trampoline::infer_generic_subst_pub(
                template,
                &actual,
                template.return_type.as_ref(),
            ) else {
                self.errors.push(Diagnostic::new("[E_FIELD_ITERATION_SOURCE] expected arguments matching the traversal signature",e.span));
                return;
            };
            mapping
        };
        let Some(types) = template
            .generics
            .iter()
            .map(|g| subst.get(&g.name).cloned())
            .collect::<Option<Vec<_>>>()
        else {
            self.errors.push(Diagnostic::new(
                "[E_FIELD_ITERATION_SOURCE] missing concrete type argument",
                e.span,
            ));
            return;
        };
        if types.iter().any(mentions_open) {
            self.errors.push(Diagnostic::new(
                "[E_FIELD_ITERATION_SOURCE] cannot expand an open record traversal",
                e.span,
            ));
            return;
        }
        let key = (template.span, self.ctx.instance_key(name, &types));
        let next = self.instances.len();
        let target = self.instances.entry(key).or_insert_with(|| {
            let mut f = template.clone();
            f.name = format!("__nova_fields_{}_{}", f.name, next);
            f.generics.clear();
            f.is_export = false;
            for param in &mut f.params {
                param.ty = subst_typeref(&param.ty, &subst);
            }
            if let Some(ret) = &mut f.return_type {
                *ret = subst_typeref(ret, &subst);
            }
            crate::const_fn_trampoline::subst_type_refs_in_body(&mut f.body, &subst);
            let name = f.name.clone();
            self.pending.push((Item::Fn(f), subst));
            name
        });
        self.uses.push((func.span.file_id, target.clone()));
        func.kind = ExprKind::Ident(target.clone());
    }
    fn inferred(&self, e: &Expr) -> Option<TypeRef> {
        if let ExprKind::Ident(id) = &e.kind {
            if let Some(ty) = self.vars.get(id) {
                return Some(ty.clone());
            }
        }
        self.ctx.all_expr_types_buf.borrow().get(&e.id).cloned()
    }
    fn decl(&self, ty: &TypeRef) -> Option<(&'m TypeDecl, Vec<TypeRef>)> {
        let TypeRef::Named {
            path,
            generics,
            span,
        } = ty.strip_modifiers()
        else {
            return None;
        };
        let name = path.last()?;
        if path.len() > 1 {
            let prefix = &path[path.len() - 2];
            let imported = self.ctx.import_prefix_to_module_last.get(prefix)?;
            let modules = self.ctx.file_modules.borrow();
            let mut candidates = self.ctx.file_local_types.iter().filter_map(|(id, types)| {
                let module = modules.get(id)?;
                let td = *types.get(name)?;
                (td.is_export
                    && module.last()? == imported
                    && (path.len() == 2 || module.ends_with(&path[..path.len() - 1])))
                .then_some(td)
            });
            let decl = candidates.next()?;
            return candidates
                .next()
                .is_none()
                .then_some((decl, generics.clone()));
        }
        let td = self
            .ctx
            .family_decl_at(name, *span)
            .or_else(|| self.ctx.types_get_for_file(name, span.file_id))?;
        Some((td, generics.clone()))
    }
    fn binding(&self, index: &Expr) -> Option<&Binding> {
        let ExprKind::Ident(id) = &index.kind else {
            return None;
        };
        self.bindings.iter().rev().find(|b| b.descriptor.var == *id)
    }
    fn block(&mut self, body: &mut Block) {
        let saved = self.vars.clone();
        w_block(self, body, Ctx::plain());
        self.vars = saved;
    }
    fn expand(&mut self, e: &mut Expr) -> bool {
        let ExprKind::For {
            pattern,
            iter,
            body,
            ..
        } = &mut e.kind
        else {
            return false;
        };
        let Some((base, instance)) = source(iter) else {
            return false;
        };
        let span = iter.span;
        let Pattern::Ident {
            name,
            span: var_span,
            is_mut: false,
            is_consume: false,
        } = pattern
        else {
            self.errors.push(Diagnostic::new(
                "[E_FIELD_DESCRIPTOR_SCOPE] use one read-only descriptor name",
                span,
            ));
            return true;
        };
        let variants = matches!(member_of(iter), Some((_, "variants")))
            || matches!(&iter.kind, ExprKind::Path(parts) if parts.last().is_some_and(|s| s=="variants"));
        let payload = if !variants && !instance {
            self.binding(&base)
        } else {
            None
        };
        let mut entries = Vec::new();
        let (owner, key) = if let Some(b) = payload {
            let Step::Variant { payload, .. } = &b.step else {
                self.errors.push(Diagnostic::new(
                    "[E_FIELD_DESCRIPTOR_SCOPE] only a variant has payload fields",
                    span,
                ));
                return true;
            };
            if b.depth != self.closure_depth {
                self.errors.push(Diagnostic::new(
                    "[E_VARIANT_DESCRIPTOR_SCOPE] cannot capture a variant",
                    span,
                ));
                return true;
            }
            match payload {
                SumVariantKind::Unit => {}
                SumVariantKind::Tuple(types) => {
                    for ty in types {
                        entries.push((
                            RecordField {
                                ty: ty.clone(),
                                span,
                                ..Default::default()
                            },
                            None,
                            Step::Payload { positional: true },
                        ));
                    }
                }
                SumVariantKind::Record(fields) => {
                    for field in fields {
                        entries.push((field.clone(), None, Step::Payload { positional: false }));
                    }
                }
            }
            (b.owner, b.key.clone())
        } else {
            let ty = if instance {
                if !matches!(base.kind, ExprKind::Ident(_)) {
                    self.errors.push(Diagnostic::new("expected a variable or parameter before .type; bind the call first: ro task = load(), then use task.type.fields",base.span));
                    return true;
                }
                self.inferred(&base)
            } else {
                let Some(t @ TypeRef::Named { .. }) = written_type(&base) else {
                    return false;
                };
                if let TypeRef::Named { path, .. } = &t {
                    if path.first().is_some_and(|n| self.vars.contains_key(n))
                        || !path
                            .last()
                            .is_some_and(|n| n.starts_with(char::is_uppercase))
                    {
                        return false;
                    }
                }
                Some(t)
            };
            let ty = ty.map(|t| subst_typeref(&t, &self.subst));
            let invalid = if variants {
                "[E_VARIANT_ITERATION_SOURCE] expected a concrete sum before .variants"
            } else {
                "[E_FIELD_ITERATION_SOURCE] expected a concrete named record before .fields"
            };
            let message = if variants {
                format!(
                    "{invalid}, found {}",
                    ty.as_ref()
                        .map(|t| match t {
                            TypeRef::Named { path, .. } => path.join("."),
                            _ => "?".into(),
                        })
                        .unwrap_or_default()
                )
            } else {
                invalid.to_owned()
            };
            let invalid = message.as_str();
            let mut resolved = ty;
            let mut seen = std::collections::HashSet::new();
            let (td, args, subst) = loop {
                let Some((td, args)) = resolved.as_ref().and_then(|t| self.decl(t)) else {
                    self.errors.push(Diagnostic::new(invalid, span));
                    return true;
                };
                if variants && td.span.file_id != span.file_id && td.file_private {
                    self.errors.push(Diagnostic::new(
                        "[E_FILE_PRIV_LEAK] cannot traverse a file-private type declared elsewhere",
                        span,
                    ));
                    return true;
                }
                if variants
                    && !td.is_export
                    && td.span.file_id != span.file_id
                    && !self.ctx.module_priv_access_allowed(&td.name, span)
                {
                    self.errors.push(Diagnostic::new(
                        "[E_VARIANT_ITERATION_SOURCE] sum is not visible from this module",
                        span,
                    ));
                    return true;
                }
                if args.len() != td.generics.len() || !seen.insert(td.span) {
                    self.errors.push(Diagnostic::new(invalid, span));
                    return true;
                }
                let subst: HashMap<_, _> = td
                    .generics
                    .iter()
                    .map(|g| g.name.clone())
                    .zip(args.iter().cloned())
                    .collect();
                if let TypeDeclKind::Alias(t) = &td.kind {
                    resolved = Some(subst_typeref(t, &subst));
                } else {
                    break (td, args, subst);
                }
            };
            match (&td.kind, variants) {
                (TypeDeclKind::Sum(items), true) => {
                    for item in items {
                        let mut payload = item.kind.clone();
                        match &mut payload {
                            SumVariantKind::Unit => {}
                            SumVariantKind::Tuple(types) => {
                                for t in types {
                                    *t = subst_typeref(t, &subst);
                                }
                            }
                            SumVariantKind::Record(fields) => {
                                fields.retain(|f| self.ctx.family_reads(f, td, span));
                                for f in fields {
                                    f.ty = subst_typeref(&f.ty, &subst);
                                }
                            }
                        }
                        let field = RecordField {
                            name: item.name.clone(),
                            span: item.span,
                            attr_uses: item.attr_uses.clone(),
                            ty: resolved.clone().unwrap(),
                            ..Default::default()
                        };
                        entries.push((
                            field,
                            None,
                            Step::Variant {
                                owner: td.name.clone(),
                                payload,
                            },
                        ));
                    }
                }
                (TypeDeclKind::Record(_), false) => {
                    let fields = self.ctx.family_source_fields(
                        td,
                        &args,
                        resolved.as_ref().unwrap(),
                        span,
                        &mut self.errors,
                    );
                    let mut composed = td.clone();
                    composed.kind = TypeDeclKind::Record(fields.clone());
                    let wires = crate::protocols::auto_derive::field_wire_view(&composed)
                        .unwrap_or_default();
                    for field in fields {
                        if self.ctx.family_reads(&field, td, span) {
                            let wire = wires
                                .iter()
                                .find(|(n, _, _)| *n == field.name)
                                .map(|(_, _, w)| w.clone());
                            entries.push((field, wire, Step::Record));
                        }
                    }
                }
                _ => {
                    self.errors.push(Diagnostic::new(invalid, span));
                    return true;
                }
            }
            (td.span, self.ctx.instance_key(&td.name, &args))
        };
        let mut steps = Vec::new();
        self.serial += 1;
        let cursor = format!("__nova_field_step_{}", self.serial);
        for (field, wire, kind) in entries {
            let mut step = body.clone();
            self.bindings.push(Binding {
                depth: self.closure_depth,
                owner,

                key: key.clone(),
                descriptor: Described {
                    target: if matches!(kind, Step::Variant { .. }) {
                        "variant"
                    } else {
                        "field"
                    },
                    var: name.clone(),
                    var_span: *var_span,
                    field,
                    wire,
                    subst: HashMap::new(),
                },
                step: kind,
            });
            self.block(&mut step);
            self.bindings.pop();
            steps.push(MatchArm {
                pattern: Pattern::Literal(Literal::Int(steps.len() as i64), span),
                guard: None,
                body: MatchArmBody::Block(step),
                span,
            });
        }
        let count = steps.len();
        // Keep the loop boundary for break/continue. Only the integer cursor
        // survives at runtime; each arm contains statically resolved reads.
        body.stmts.clear();
        if let Some(last) = steps.last_mut() {
            last.pattern = Pattern::Wildcard(span);
            body.stmts.push(Stmt::Expr(Expr::new(
                ExprKind::Match {
                    scrutinee: Box::new(Expr::new(ExprKind::Ident(cursor.clone()), span)),
                    arms: steps,
                },
                span,
            )));
        }
        *name = cursor;
        **iter = Expr::new(
            ExprKind::Range {
                start: Some(Box::new(Expr::new(ExprKind::IntLit(0), span))),
                end: Some(Box::new(Expr::new(ExprKind::IntLit(count as i64), span))),
                inclusive: false,
            },
            span,
        );

        body.trailing = None;
        true
    }
}

impl Visit for Traversal<'_, '_> {
    fn fn_block(&mut self, f: &mut FnDecl) -> bool {
        self.vars = f
            .params
            .iter()
            .map(|p| (p.name.clone(), p.ty.clone()))
            .collect();
        false
    }
    fn sig(&mut self, _: &mut FnSigBody) -> bool {
        false
    }
    fn pre_block(&mut self) {
        self.shadowed.push(Vec::new());
    }
    fn post_block(&mut self, _: &mut Block, _: Ctx) {
        for (i, name) in self.shadowed.pop().unwrap_or_default() {
            self.bindings[i].descriptor.var = name;
        }
    }
    fn let_decl(&mut self, d: &mut LetDecl) -> bool {
        if let Some(t) = &mut d.ty {
            for b in self.bindings.iter().rev() {
                *t = replace_descriptor(t, &b.descriptor.var, &b.descriptor.field.ty);
            }
        }
        if let Pattern::Ident { name, .. } = &d.pattern {
            if self.bindings.iter().any(|b| b.descriptor.var == *name) {
                // Initializer still sees the outer binding.
                w_expr(self, &mut d.value, Ctx::plain());
                for (i, b) in self.bindings.iter_mut().enumerate() {
                    if b.descriptor.var == *name {
                        self.shadowed
                            .last_mut()
                            .expect("binding in a block")
                            .push((i, std::mem::take(&mut b.descriptor.var)));
                    }
                }
                if let Some(t) = d.ty.clone().or_else(|| self.inferred(&d.value)) {
                    self.vars.insert(name.clone(), t);
                }
                return true;
            }
            if let Some(t) = d.ty.clone().or_else(|| self.inferred(&d.value)) {
                self.vars.insert(name.clone(), t);
            }
        }
        false
    }
    fn stmt(&mut self, s: &mut Stmt, _: Ctx) -> bool {
        let targets: &[Expr] = match s {
            Stmt::Assign { target, .. } => std::slice::from_ref(target),
            Stmt::TupleAssign { lhs, .. } => lhs,
            _ => return false,
        };
        for t in targets {
            if let ExprKind::Index { index, .. } = &t.kind {
                if self.binding(index).is_some() {
                    self.errors.push(Diagnostic::new(
                        "[E_FIELD_DESCRIPTOR_SCOPE] field descriptors are read-only",
                        t.span,
                    ));
                    return true;
                }
            }
        }
        false
    }
    fn expr(&mut self, e: &mut Expr) -> bool {
        if matches!(
            e.kind,
            ExprKind::ClosureFull(_) | ExprKind::ClosureLight { .. } | ExprKind::Lambda { .. }
        ) {
            self.closure_depth += 1;
            crate::from_items::w_expr_children(self, e, Ctx::plain());
            self.closure_depth -= 1;
            return true;
        }
        self.specialize(e);
        if self.expand(e) {
            return true;
        }
        if let ExprKind::Call {
            func,
            args,
            trailing: None,
        } = &mut e.kind
        {
            if variant_base(func).is_some() {
                for a in args {
                    let (CallArg::Item(x) | CallArg::Named { value: x, .. } | CallArg::Spread(x)) =
                        a;
                    w_expr(self, x, Ctx::plain());
                }
                return true;
            }
        }
        if variant_base(e).is_some_and(|t| {
            self.decl(&t).is_some_and(|(td, _)| {
                matches!(td.kind, TypeDeclKind::Sum(_) | TypeDeclKind::Alias(_))
            })
        }) {
            self.ctx.family_push(
                Diagnostic::new(
                    "[E_VARIANT_DESCRIPTOR_SCOPE] use .variants only as the source of a for loop",
                    e.span,
                ),
                &mut self.errors,
            );
            return true;
        }
        if self.bindings.is_empty() {
            return false;
        }
        if let ExprKind::TurboFish { type_args, .. } = &mut e.kind {
            for t in type_args {
                for b in self.bindings.iter().rev() {
                    *t = replace_descriptor(t, &b.descriptor.var, &b.descriptor.field.ty);
                }
            }
        }
        if let ExprKind::Index { obj, index } = &mut e.kind {
            if let Some(b) = self.binding(index) {
                if !matches!(b.step, Step::Record) {
                    self.ctx.family_push(
                        Diagnostic::new(
                            "[E_VARIANT_DESCRIPTOR_SCOPE] this descriptor cannot index a record",
                            index.span,
                        ),
                        &mut self.errors,
                    );
                    return true;
                }
                if b.depth != self.closure_depth {
                    self.errors.push(Diagnostic::new(
                        "[E_FIELD_DESCRIPTOR_SCOPE] cannot capture a field descriptor",
                        index.span,
                    ));
                    return true;
                }
                let field = b.descriptor.field.name.clone();
                let actual = self.inferred(obj).and_then(|t| self.decl(&t));
                let key =
                    actual.map(|(td, args)| (td.span, self.ctx.instance_key(&td.name, &args)));
                if !matches!(&key,Some((span,k)) if *span==b.owner && *k==b.key) {
                    let got = key
                        .map(|(_, k)| k)
                        .unwrap_or_else(|| "unknown receiver".into());
                    let msg = format!(
                        "[E_FIELD_DESCRIPTOR_SCOPE] descriptor requires {}, found {got}",
                        b.key
                    );
                    self.errors.push(
                        Diagnostic::new(msg, index.span)
                            .with_note_at("field descriptor bound here", b.descriptor.var_span),
                    );
                    return true;
                }
                w_expr(self, obj, Ctx::plain());
                e.kind = ExprKind::Member {
                    obj: obj.clone(),
                    name: field,
                };
                return true;
            }
        }
        for b in self.bindings.iter_mut().rev() {
            let var = &b.descriptor.var;
            let is_var = |expr: &Expr| matches!(&expr.kind,ExprKind::Ident(n) if n==var);
            if !matches!(b.step, Step::Record) {
                let prop = member_of(e).filter(|(obj, _)| is_var(obj)).map(|(_, p)| p);
                if is_var(e)
                    || (prop.is_some()
                        && (b.depth != self.closure_depth
                            || matches!(b.step, Step::Payload { positional: true })
                            || matches!(prop, Some("fields" | "type" | "serde"))))
                {
                    let message = if matches!(b.step, Step::Variant { .. }) {
                        "[E_VARIANT_DESCRIPTOR_SCOPE] invalid use of a variant descriptor"
                    } else {
                        "[E_FIELD_DESCRIPTOR_SCOPE] invalid use of a payload field descriptor"
                    };
                    self.ctx
                        .family_push(Diagnostic::new(message, e.span), &mut self.errors);
                    return true;
                }
                if let (Step::Variant { owner, payload }, Some("value")) = (&b.step, prop) {
                    if matches!(payload, SumVariantKind::Unit) {
                        e.kind =
                            ExprKind::Path(vec![owner.clone(), b.descriptor.field.name.clone()]);
                    } else {
                        if !self.errors.iter().any(|d| d.span == e.span) {
                            self.errors.push(Diagnostic::new(format!("[E_VARIANT_VALUE_PAYLOAD] {owner}.{} requires data. Iterate over its fields or match an instance",b.descriptor.field.name),e.span)
                                .with_note_at("variant traversal starts here",b.descriptor.var_span)
                                .with_note_at("variant declared here",b.descriptor.field.span));
                        }
                    }
                    return true;
                }
            }
            if matches!(&e.kind,ExprKind::Ident(n) if *n==b.descriptor.var) {
                self.errors.push(Diagnostic::new(
                    "[E_FIELD_DESCRIPTOR_SCOPE] descriptor cannot escape the field traversal",
                    e.span,
                ));
                return true;
            }
            let direct = member_of(e).is_some_and(|(o, _)| is_var(o));
            let previous_errors = self.errors.len();
            match self
                .ctx
                .family_descriptor(e, &mut b.descriptor, true, true, &mut self.errors)
            {
                Found::Value(_) if b.depth != self.closure_depth => {
                    self.errors.push(Diagnostic::new(
                        "[E_FIELD_DESCRIPTOR_SCOPE] cannot capture a field descriptor",
                        e.span,
                    ));
                    return true;
                }
                Found::Value(v) => {
                    *e = v;
                    return true;
                }
                Found::Fault => {
                    if matches!(b.step, Step::Variant { .. }) && self.errors.len() > previous_errors
                    {
                        let err = &mut self.errors[previous_errors];
                        if err.message.starts_with("[E_ATTR_UNKNOWN]") && direct {
                            err.message = err.message.replacen(
                                "E_ATTR_UNKNOWN",
                                "E_VARIANT_DESCRIPTOR_SCOPE",
                                1,
                            );
                        }
                    }
                    return true;
                }
                Found::Other => {}
            }
        }
        false
    }
}
