// SPDX-License-Identifier: MIT OR Apache-2.0
//! D446 proof for bound dispatch on a freshly constructed value receiver.
//! The proof covers the generic body and the concrete implementation of each
//! slot. It never changes the declaration's global safety tag.

use super::super::{ResolvedType, TypeCheckCtx};
use super::receiver::slot_projection;
use crate::ast::*;
use crate::diag::Span;
use std::collections::{HashMap, HashSet};

pub(super) fn bound_receiver(fd: &FnDecl) -> bool {
    fd.receiver.as_ref().is_some_and(|r| {
        r.kind == ReceiverKind::Instance
            && r.mutable
            && fd
                .generics
                .iter()
                .any(|g| g.name == r.type_name && !g.bounds.is_empty())
    })
}

pub(super) fn prove(
    checker: &TypeCheckCtx,
    functions: &HashMap<Span, &FnDecl>,
    factories: &HashSet<Span>,
    resolved: &HashMap<ExprId, Span>,
    allocators: [Option<Span>; 2],
    buffer_update: impl Fn(&FnDecl) -> bool,
) -> HashSet<(Span, Span)> {
    let slots = checker.lock_call_slots.borrow();
    let implementations = checker.lock_slot_implementations.borrow();
    let types = checker.resolved_types_buf.borrow();
    let unit_variants = checker.lock_unit_variants.borrow();
    let mut result = HashSet::new();
    let updates = functions
        .values()
        .filter(|fd| buffer_update(fd))
        .map(|fd| fd.span)
        .collect();
    let proof = Proof {
        checker,
        functions,
        resolved,
        allocators,
        updates,
        types: &types,
        unit_variants: &unit_variants,
    };
    for method in functions.values().filter(|fd| bound_receiver(fd)) {
        let mut used_slots = HashMap::new();
        if !proof.body(method, &mut |site, obj| {
            let Some(slot) = slots.get(&site).and_then(|s| s.method) else {
                return false;
            };
            if !matches!(obj.kind, ExprKind::SelfAccess) {
                return false;
            }
            used_slots.insert(site, slot);
            true
        }) || used_slots.is_empty()
        {
            continue;
        }
        for factory in factories.iter().filter_map(|s| functions.get(s)) {
            let Some(TypeRef::Named {
                path,
                generics,
                span,
            }) = &factory.return_type
            else {
                continue;
            };
            if !generics.is_empty() {
                continue;
            }
            let Some(owner) = checker.select_type_decl_at(path, *span) else {
                continue;
            };
            let TypeDeclKind::Record(fields) = &owner.kind else {
                continue;
            };
            let FnBody::Expr(Expr {
                kind:
                    ExprKind::RecordLit {
                        fields: initialized,
                        inferred_map_v: None,
                        inferred_target_type: None,
                        ..
                    },
                ..
            }) = &factory.body
            else {
                continue;
            };
            if owner.allocation != AllocKind::Value
                || !owner.invariants.is_empty()
                || fields.len() != initialized.len()
                || !initialized.iter().all(|f| !f.is_spread)
                || !fields.iter().all(|f| {
                    scalar_type(&f.ty) && initialized.iter().any(|init| init.name == f.name)
                })
            {
                continue;
            }
            if used_slots.values().all(|slot| {
                let Some(impls) = implementations.get(slot) else {
                    return false;
                };
                let mut candidates = impls.iter().filter_map(|s| functions.get(s)).filter(|fd| {
                    fd.receiver
                        .as_ref()
                        .and_then(|r| checker.type_decl_at_ref(&r.type_name, r.span))
                        .is_some_and(|td| td.span == owner.span)
                });
                let (Some(target), None) = (candidates.next(), candidates.next()) else {
                    return false;
                };
                let Some(overloads) = checker.method_overloads(&owner.name, &target.name) else {
                    return false;
                };
                overloads.len() == 1
                    && overloads[0].span == target.span
                    && proof.body(target, &mut |_, _| false)
            }) {
                result.insert((factory.span, method.span));
            }
        }
    }
    result
}

fn scalar_type(ty: &TypeRef) -> bool {
    matches!(ty, TypeRef::Named { path, generics, .. }
        if path.len() == 1 && generics.is_empty() && super::is_primitive_name(&path[0]))
}

struct Proof<'a, 'm> {
    checker: &'a TypeCheckCtx<'m>,
    functions: &'a HashMap<Span, &'a FnDecl>,
    resolved: &'a HashMap<ExprId, Span>,
    allocators: [Option<Span>; 2],
    updates: HashSet<Span>,
    types: &'a HashMap<ExprId, ResolvedType>,
    unit_variants: &'a HashSet<ExprId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Local {
    Value(bool),
    Buffer,
}

type Scope = HashMap<String, Local>;
type Slot<'a> = dyn FnMut(ExprId, &Expr) -> bool + 'a;

impl Proof<'_, '_> {
    fn body(&self, fd: &FnDecl, slot: &mut Slot<'_>) -> bool {
        fd.params.is_empty()
            && fd.effects.is_empty()
            && fd.contracts.is_empty()
            && !fd.blocking_attr
            && fd.owner_contract.is_none()
            && fd.exclusive_contract.is_none()
            && matches!(&fd.body, FnBody::Block(b) if self.block(b, &Scope::new(), slot))
    }

    fn block(&self, block: &Block, scope: &Scope, slot: &mut Slot<'_>) -> bool {
        let mut scope = scope.clone();
        block.stmts.iter().all(|stmt| match stmt {
            Stmt::Let(d) if !d.consume && d.ty.is_none() => {
                let Pattern::Ident { name, .. } = &d.pattern else { return false };
                let local = if d.mutable && self.allocates(&d.value) {
                    Local::Buffer
                } else if self.expr(&d.value, &scope, slot) {
                    Local::Value(d.mutable)
                } else {
                    return false;
                };
                scope.insert(name.clone(), local);
                true
            }
            Stmt::Assign { target, value, op, .. } => {
                (matches!(&target.kind, ExprKind::Ident(n) if scope.get(n) == Some(&Local::Value(true)))
                    || matches!(&target.kind, ExprKind::Member { obj, .. } if matches!(obj.kind, ExprKind::SelfAccess)))
                    && (*op == AssignOp::Assign || (self.scalar(target) && self.scalar(value)))
                    && self.expr(value, &scope, slot)
            }
            Stmt::Expr(e) => self.expr(e, &scope, slot),
            Stmt::Return { value, .. } => value.as_ref().is_none_or(|e| self.result(e, &scope, slot)),
            _ => false,
        }) && block.trailing.as_ref().is_none_or(|e| self.result(e, &scope, slot))
    }

    fn result(&self, e: &Expr, scope: &Scope, slot: &mut Slot<'_>) -> bool {
        matches!(&e.kind, ExprKind::Ident(n) if scope.get(n) == Some(&Local::Buffer))
            || self.expr(e, scope, slot)
    }

    fn allocates(&self, e: &Expr) -> bool {
        let ExprKind::Call {
            func,
            args,
            trailing: None,
        } = &e.kind
        else {
            return false;
        };
        args.is_empty()
            && super::static_receiver_type_method(func)
                .is_some_and(|(owner, method)| owner == "Vec" && method == "new")
            && self.allocators[0].is_some_and(|s| self.resolved.get(&e.id).is_none_or(|t| *t == s))
    }

    fn scalar(&self, e: &Expr) -> bool {
        matches!(
            self.types.get(&e.id),
            Some(ResolvedType::Scalar { .. } | ResolvedType::Bool | ResolvedType::Float { .. })
        ) || matches!(
            e.kind,
            ExprKind::IntLit(_) | ExprKind::BoolLit(_) | ExprKind::FloatLit(_)
        )
    }

    fn pointer(&self, e: &Expr) -> bool {
        matches!(
            self.types.get(&e.id),
            Some(ResolvedType::TypedPtr(PointerModifier::Ro, _))
        )
    }

    fn expr(&self, e: &Expr, scope: &Scope, slot: &mut Slot<'_>) -> bool {
        use ExprKind::*;
        match &e.kind {
            IntLit(_) | FloatLit(_) | StrLit(_) | BoolLit(_) | UnitLit | CharLit(_) => true,
            Ident(n) => {
                matches!(scope.get(n), Some(Local::Value(_)))
                    || self.unit_variants.contains(&e.id)
                    || self.variant(e, e, None, scope)
            }
            Member { obj, .. } => matches!(obj.kind, SelfAccess),
            Binary { left, right, .. } => {
                !self.resolved.contains_key(&e.id)
                    && self.scalar(left)
                    && self.scalar(right)
                    && self.expr(left, scope, slot)
                    && self.expr(right, scope, slot)
            }
            Unary {
                op: UnOp::Neg | UnOp::Not | UnOp::BitNot,
                operand,
            } => {
                !self.resolved.contains_key(&e.id)
                    && self.scalar(operand)
                    && self.expr(operand, scope, slot)
            }
            Index { obj, index } => {
                !self.resolved.contains_key(&e.id)
                    && matches!(self.types.get(&obj.id), Some(ResolvedType::Str))
                    && self.expr(obj, scope, slot)
                    && self.expr(index, scope, slot)
            }
            Range { start, end, .. } => [start, end]
                .into_iter()
                .flatten()
                .all(|e| self.scalar(e) && self.expr(e, scope, slot)),
            Block(b) => self.block(b, scope, slot),
            If { cond, then, else_ } => {
                self.expr(cond, scope, slot)
                    && self.block(then, scope, slot)
                    && match else_ {
                        None => true,
                        Some(ElseBranch::Block(b)) => self.block(b, scope, slot),
                        Some(ElseBranch::If(e)) => self.expr(e, scope, slot),
                    }
            }
            While { cond, body, .. } => {
                self.expr(cond, scope, slot) && self.block(body, scope, slot)
            }
            Match { scrutinee, arms } => {
                self.expr(scrutinee, scope, slot)
                    && arms.iter().all(|arm| {
                        let mut scope = scope.clone();
                        pattern(&arm.pattern, &mut scope)
                            && arm
                                .guard
                                .as_ref()
                                .is_none_or(|e| self.expr(e, &scope, slot))
                            && match &arm.body {
                                MatchArmBody::Expr(e) => self.expr(e, &scope, slot),
                                MatchArmBody::Block(b) => self.block(b, &scope, slot),
                            }
                    })
            }
            Call {
                func,
                args,
                trailing: None,
            } if args
                .iter()
                .all(|arg| !arg.is_spread() && self.expr(arg.expr(), scope, slot)) =>
            {
                self.call(e, func, args, scope, slot)
            }
            _ => false,
        }
    }

    fn call(
        &self,
        e: &Expr,
        func: &Expr,
        args: &[CallArg],
        scope: &Scope,
        slot: &mut Slot<'_>,
    ) -> bool {
        let target = self.resolved.get(&e.id).and_then(|s| self.functions.get(s));
        let ExprKind::Member { obj, name } = &func.kind else {
            // Sum construction is a value operation. A function reference or
            // an unresolved call with the same spelling is not evidence.
            return target.is_none() && self.variant(e, func, Some(args.len()), scope);
        };
        if let Some(fd) = target {
            return (matches!(&obj.kind, ExprKind::Ident(n) if scope.get(n) == Some(&Local::Buffer))
                && self.updates.contains(&fd.span))
                || (args.is_empty()
                    && fd.effects.is_empty()
                    && fd.contracts.is_empty()
                    && fd
                        .receiver
                        .as_ref()
                        .is_some_and(|r| r.type_name == "str" && !r.mutable && !r.consume)
                    && slot_projection(fd)
                    && matches!(self.types.get(&obj.id), Some(ResolvedType::Str))
                    && self.expr(obj, scope, slot));
        }
        if args.is_empty() && slot(e.id, obj) {
            return true;
        }
        self.pointer(obj)
            && self.expr(obj, scope, slot)
            && match (name.as_str(), args) {
                ("offset", [index]) => self.scalar(index.expr()),
                ("compare_bytes", [other, count]) => {
                    self.pointer(other.expr()) && self.scalar(count.expr())
                }
                _ => false,
            }
    }

    fn variant(&self, e: &Expr, func: &Expr, arity: Option<usize>, scope: &Scope) -> bool {
        let ExprKind::Ident(variant) = &func.kind else {
            return false;
        };
        if scope.contains_key(variant)
            || self.checker.has_visible_module_value(variant, func.span)
            || self.checker.sig.bare_fn_decls(variant, func.span).is_some()
        {
            return false;
        }
        let Some(ResolvedType::Named { name, .. }) = self.types.get(&e.id) else {
            return false;
        };
        let Some(td) = self
            .checker
            .type_decl_by_reference(std::slice::from_ref(name), e.span)
        else {
            return false;
        };
        matches!(&td.kind, TypeDeclKind::Sum(variants) if variants.iter().any(|v|
        v.name == *variant && match (&v.kind, arity) {
            (SumVariantKind::Unit, None) => true,
            (SumVariantKind::Tuple(types), Some(arity)) => types.len() == arity,
            _ => false,
        })) && !matches!(self.types.get(&func.id), Some(ResolvedType::Func { .. }))
    }
}

fn pattern(p: &Pattern, scope: &mut Scope) -> bool {
    match p {
        Pattern::Ident {
            name,
            is_mut: false,
            is_consume: false,
            ..
        } => {
            scope.insert(name.clone(), Local::Value(false));
            true
        }
        Pattern::Variant {
            kind: VariantPatternKind::Unit,
            ..
        }
        | Pattern::Wildcard(_) => true,
        Pattern::Variant {
            kind:
                VariantPatternKind::Tuple {
                    patterns,
                    rest: false,
                },
            ..
        } => patterns.iter().all(|p| pattern(p, scope)),
        _ => false,
    }
}
