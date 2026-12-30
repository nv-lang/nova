//! D448/D497 and D87 compatibility before type categories erase nested contracts.

use super::{array_elem_type, bare_effect_value_arity, is_row_var, GenericScope, TypeCheckCtx};
use crate::ast::{TypeDecl, TypeDeclKind, TypeRef};
use crate::strict_effects::{classify, EffectClass};
use std::collections::HashSet;

/// Borrow a type together with the substitution in effect at that position.
/// Going into an alias argument returns to the caller's substitution and
/// alias path, so finite uses such as `Id[Id[T]]` are never mistaken for cycles.
#[derive(Clone, Copy)]
struct Cursor<'a> {
    ty: &'a TypeRef,
    frame: Option<usize>,
}

impl<'a> Cursor<'a> {
    fn at(self, ty: &'a TypeRef) -> Self {
        Self { ty, ..self }
    }
}

struct Frame<'a> {
    decl: &'a TypeDecl,
    args: &'a [TypeRef],
    parent: Option<usize>,
}

struct Walk<'a, 'module> {
    checker: &'a TypeCheckCtx<'module>,
    frames: Vec<Frame<'a>>,
}

impl<'a, 'module: 'a> Walk<'a, 'module> {
    fn enter(
        &mut self,
        cursor: Cursor<'a>,
        decl: &'a TypeDecl,
        args: &'a [TypeRef],
        body: &'a TypeRef,
    ) -> Result<Cursor<'a>, ()> {
        let mut active = cursor.frame;
        while let Some(index) = active {
            let frame = &self.frames[index];
            if frame.decl.span == decl.span {
                return Err(());
            }
            active = frame.parent;
        }
        let index = self.frames.len();
        self.frames.push(Frame {
            decl,
            args,
            parent: cursor.frame,
        });
        Ok(Cursor {
            ty: body,
            frame: Some(index),
        })
    }

    fn peel(&mut self, mut cursor: Cursor<'a>) -> Result<Cursor<'a>, ()> {
        loop {
            match cursor.ty {
                TypeRef::Readonly(inner, _) | TypeRef::Mut(inner, _) => cursor.ty = inner,
                TypeRef::Named {
                    path,
                    generics,
                    span,
                } => {
                    if let ([name], [], Some(index)) =
                        (path.as_slice(), generics.as_slice(), cursor.frame)
                    {
                        let frame = &self.frames[index];
                        if let Some(position) =
                            frame.decl.generics.iter().position(|p| p.name == *name)
                        {
                            cursor = Cursor {
                                ty: &frame.args[position],
                                frame: frame.parent,
                            };
                            continue;
                        }
                    }
                    let Some(decl) = self.checker.select_type_decl_at(path, *span) else {
                        return Ok(cursor);
                    };
                    let TypeDeclKind::Alias(body) = &decl.kind else {
                        return Ok(cursor);
                    };
                    if decl.generics.len() != generics.len() {
                        return Ok(cursor);
                    }
                    cursor = self.enter(cursor, decl, generics, body)?;
                }
                _ => return Ok(cursor),
            }
        }
    }

    /// The existing fn door treats instantiated callable newtypes like
    /// aliases. Other newtypes retain their nominal identity.
    fn peel_callable(&mut self, cursor: Cursor<'a>) -> Result<Cursor<'a>, ()> {
        let original = self.peel(cursor)?;
        let mut current = original;
        loop {
            match current.ty {
                TypeRef::Func { .. } => return Ok(current),
                TypeRef::Named {
                    path,
                    generics,
                    span,
                } if !generics.is_empty() => {
                    let Some(decl) = self.checker.select_type_decl_at(path, *span) else {
                        break;
                    };
                    let TypeDeclKind::Newtype(body) = &decl.kind else {
                        break;
                    };
                    if decl.generics.len() != generics.len() {
                        break;
                    }
                    let body = self.enter(current, decl, generics, body)?;
                    current = self.peel(body)?;
                }
                _ => break,
            }
        }
        Ok(original)
    }

    fn row(
        &mut self,
        mut pending: Vec<Cursor<'a>>,
        scope: &GenericScope,
        concrete_carrier: bool,
        allow_open: bool,
    ) -> Result<Option<HashSet<&'a str>>, ()> {
        let mut names = HashSet::new();
        while let Some(cursor) = pending.pop() {
            let cursor = self.peel(cursor)?;
            match cursor.ty {
                TypeRef::Unit(_) => {}
                TypeRef::Tuple(members, _) => pending.extend(members.iter().map(|t| cursor.at(t))),
                TypeRef::Named { path, span, .. } => {
                    let Some(name) = path.last().map(String::as_str) else {
                        return Ok(None);
                    };
                    if classify(name) == EffectClass::Marker {
                        continue;
                    }
                    if !allow_open && scope.get(name).is_some_and(is_row_var) {
                        return Ok(None);
                    }
                    if concrete_carrier
                        && !self
                            .checker
                            .select_type_decl_at(path, *span)
                            .is_some_and(|decl| matches!(decl.kind, TypeDeclKind::Effect(_)))
                    {
                        return Ok(None);
                    }
                    names.insert(name);
                }
                _ => return Ok(None),
            }
        }
        Ok(Some(names))
    }

    fn compare(
        &mut self,
        expected: Cursor<'a>,
        actual: Cursor<'a>,
        scopes: [&GenericScope; 2],
    ) -> Result<bool, ()> {
        let mut pending = vec![(expected, actual, false, false)];
        while let Some((expected, actual, reversed, nested)) = pending.pop() {
            let expected = self.peel_callable(expected)?;
            let actual = self.peel_callable(actual)?;
            let exp_scope = scopes[usize::from(reversed)];
            let act_scope = scopes[usize::from(!reversed)];
            let mut descend = |e, a| pending.push((expected.at(e), actual.at(a), reversed, true));
            match (expected.ty, actual.ty) {
                (
                    TypeRef::Func {
                        params: ep,
                        return_type: er,
                        effects: ee,
                        ..
                    },
                    TypeRef::Func {
                        params: ap,
                        return_type: ar,
                        effects: ae,
                        ..
                    },
                ) if ep.len() == ap.len() => {
                    if nested {
                        let e = self.row(
                            ee.iter().map(|t| expected.at(t)).collect(),
                            exp_scope,
                            false,
                            false,
                        )?;
                        let a = self.row(
                            ae.iter().map(|t| actual.at(t)).collect(),
                            act_scope,
                            false,
                            true,
                        )?;
                        if e.zip(a).is_some_and(|(e, a)| !a.is_subset(&e)) {
                            return Ok(true);
                        }
                    }
                    if let Some((e, a)) = er.as_deref().zip(ar.as_deref()) {
                        descend(e, a);
                    }
                    pending.extend(
                        ep.iter()
                            .zip(ap)
                            .map(|(e, a)| (actual.at(a), expected.at(e), !reversed, true)),
                    );
                }
                (TypeRef::Tuple(e, _), TypeRef::Tuple(a, _)) if e.len() == a.len() => {
                    e.iter().zip(a).for_each(|(e, a)| descend(e, a));
                }
                (TypeRef::FixedArray(en, e, _), TypeRef::FixedArray(an, a, _)) if en == an => {
                    descend(e, a);
                }
                (
                    TypeRef::Named {
                        path: ep,
                        generics: ea,
                        span: es,
                    },
                    TypeRef::Named {
                        path: ap,
                        generics: aa,
                        span: aspan,
                    },
                ) => {
                    let decl = match (
                        self.checker.select_type_decl_at(ep, *es),
                        self.checker.select_type_decl_at(ap, *aspan),
                    ) {
                        (Some(e), Some(a)) if e.span == a.span => Some(e),
                        (None, None) if ep == ap => None,
                        _ => continue,
                    };
                    if decl.is_none() && ep.as_slice() == ["Effect"]
                        && (1..=2).contains(&ea.len()) && (1..=2).contains(&aa.len())
                    {
                        // D87/D88: an omitted IRT promises the same thing as never.
                        // An actual handler with a potentially interrupting contract
                        // cannot be used where the block assumes no interrupt edge.
                        let never = |cursor: Cursor<'_>| super::type_ref_is_never(cursor.ty);
                        let exp_irt = ea.get(1).map(|t| self.peel(expected.at(t))).transpose()?;
                        let act_irt = aa.get(1).map(|t| self.peel(actual.at(t))).transpose()?;
                        if exp_irt.is_none_or(never) && !act_irt.is_none_or(never) {
                            return Ok(true);
                        }
                        if let (Some(e), Some(a)) = (exp_irt, act_irt) {
                            let e = self.checker.resolved_cat_of(e.ty, exp_scope);
                            let a = self.checker.resolved_cat_of(a.ty, act_scope);
                            use super::ResolvedType::{Any, Unit};
                            if matches!((&e, &a), (Unit, t) | (t, Unit) if !matches!(t, Unit | Any)) {
                                return Ok(true);
                            }
                        }
                        descend(&ea[0], &aa[0]);
                        if let Some((e, a)) = ea.get(1).zip(aa.get(1)) {
                            descend(e, a);
                        }
                        continue;
                    }
                    let params = decl.map_or(&[][..], |decl| decl.generics.as_slice());
                    let empty_arity = decl.and_then(bare_effect_value_arity).unwrap_or(0);
                    let arity = |args: &[TypeRef]| {
                        if args.is_empty() { empty_arity } else { args.len() }
                    };
                    if arity(ea) != arity(aa) {
                        continue;
                    }
                    for i in 0..arity(ea) {
                        let e = ea.get(i);
                        let a = aa.get(i);
                        if params.get(i).is_some_and(is_row_var) {
                            // Only bare effect-only value records can have
                            // missing arguments here. Each stands for ().
                            let e = self.row(
                                e.into_iter().map(|t| expected.at(t)).collect(),
                                exp_scope,
                                true,
                                false,
                            )?;
                            let a = self.row(
                                a.into_iter().map(|t| actual.at(t)).collect(),
                                act_scope,
                                true,
                                false,
                            )?;
                            if e.zip(a).is_some_and(|(e, a)| e != a) {
                                return Ok(true);
                            }
                        } else if let Some((e, a)) = e.zip(a) {
                            descend(e, a);
                        }
                    }
                }
                _ => {
                    if let Some((e, a)) =
                        array_elem_type(expected.ty).zip(array_elem_type(actual.ty))
                    {
                        descend(e, a);
                    }
                }
            }
        }
        Ok(false)
    }
}

pub(super) fn mismatch(
    checker: &TypeCheckCtx<'_>,
    expected: &TypeRef,
    actual: &TypeRef,
    exp_gs: &GenericScope,
    act_gs: &GenericScope,
) -> bool {
    Walk {
        checker,
        frames: Vec::new(),
    }
    .compare(
        Cursor {
            ty: expected,
            frame: None,
        },
        Cursor {
            ty: actual,
            frame: None,
        },
        [exp_gs, act_gs],
    )
    .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{Item, Module};
    use crate::diag::Span;
    use crate::types::FnDeclArena;

    /// Exercise the checker walk beyond practical parser depths. Unwrap the
    /// test inputs iteratively as well, so dropping the test data is independent
    /// of how much stack the comparator uses.
    #[test]
    fn deep_nested_row_comparison_does_not_use_the_call_stack() {
        let module: Module = crate::parser::parse(
            r#"
type Db effect { fn get() -> int }
type Leaf[E effects] value { n int }
fn wants(a Leaf[()]) -> () {}
fn has(a Leaf[Db]) -> () {}
"#,
        )
        .unwrap();
        let sig = crate::sig_registry::SigRegistry::build_base(&module);
        let arena = FnDeclArena::new();
        let checker = TypeCheckCtx::build(&module, &arena, &sig);
        let mut types = module.items.iter().filter_map(|item| match item {
            Item::Fn(f) => Some(f.params[0].ty.clone()),
            _ => None,
        });
        let mut expected = types.next().unwrap();
        let mut actual = types.next().unwrap();
        for _ in 0..16_384 {
            expected = TypeRef::Array(Box::new(expected), Span::dummy());
            actual = TypeRef::Array(Box::new(actual), Span::dummy());
        }
        let scope = GenericScope::new();
        let different = mismatch(&checker, &expected, &actual, &scope, &scope);
        let equal = !mismatch(&checker, &actual, &actual, &scope, &scope);
        for mut ty in [expected, actual] {
            while let TypeRef::Array(inner, _) = ty {
                ty = *inner;
            }
        }
        assert!(different);
        assert!(equal);
    }
}
