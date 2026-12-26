//! D531. Resolve field descriptors after D511, before the ordinary expression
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
        if parts.len() > 1 && parts.last()?.as_str() == "fields" {
            return Some((
                Cow::Owned(Expr::new(
                    ExprKind::Path(parts[..parts.len() - 1].to_vec()),
                    e.span,
                )),
                false,
            ));
        }
    }
    let (base, "fields") = member_of(e)? else {
        return None;
    };
    if let Some((id, "type")) = member_of(base) {
        Some((Cow::Borrowed(id), true))
    } else {
        Some((Cow::Borrowed(base), false))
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

struct Binding {
    depth: usize,
    owner: Span,
    key: String,
    descriptor: Described,
}

struct Traversal<'c, 'm> {
    ctx: &'c TypeCheckCtx<'m>,
    vars: HashMap<String, TypeRef>,
    bindings: Vec<Binding>,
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
        let Some((td, args)) = ty.as_ref().and_then(|t| self.decl(t)) else {
            self.errors.push(Diagnostic::new(
                "[E_FIELD_ITERATION_SOURCE] expected a concrete named record before .fields",
                span,
            ));
            return true;
        };
        if !matches!(td.kind, TypeDeclKind::Record(_)) || args.len() != td.generics.len() {
            self.errors.push(Diagnostic::new(
                "[E_FIELD_ITERATION_SOURCE] expected a concrete named record before .fields",
                span,
            ));
            return true;
        }
        let fields =
            self.ctx
                .family_source_fields(td, &args, ty.as_ref().unwrap(), span, &mut self.errors);
        let mut composed = td.clone();
        composed.kind = TypeDeclKind::Record(fields.clone());
        let wires = crate::protocols::auto_derive::field_wire_view(&composed).unwrap_or_default();
        let key = self.ctx.instance_key(&td.name, &args);
        let mut steps = Vec::new();
        self.serial += 1;
        let cursor = format!("__nova_field_step_{}", self.serial);
        for field in fields {
            if !self.ctx.family_reads(&field, td, span) {
                continue;
            }
            let wire = wires
                .iter()
                .find(|(n, _, _)| *n == field.name)
                .map(|(_, _, wire)| wire.clone());
            let mut step = body.clone();
            self.bindings.push(Binding {
                depth: self.closure_depth,
                owner: td.span,
                key: key.clone(),
                descriptor: Described {
                    var: name.clone(),
                    var_span: *var_span,
                    field,
                    wire,
                    subst: HashMap::new(),
                },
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
    fn let_decl(&mut self, d: &mut LetDecl) -> bool {
        if let Some(t) = &mut d.ty {
            for b in self.bindings.iter().rev() {
                *t = replace_descriptor(t, &b.descriptor.var, &b.descriptor.field.ty);
            }
        }
        if let Pattern::Ident { name, .. } = &d.pattern {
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
            if matches!(&e.kind,ExprKind::Ident(n) if *n==b.descriptor.var) {
                self.errors.push(Diagnostic::new(
                    "[E_FIELD_DESCRIPTOR_SCOPE] descriptor cannot escape the field traversal",
                    e.span,
                ));
                return true;
            }
            match self
                .ctx
                .family_descriptor(e, &mut b.descriptor, true, &mut self.errors)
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
                Found::Fault => return true,
                Found::Other => {}
            }
        }
        false
    }
}
