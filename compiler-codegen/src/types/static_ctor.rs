//! Registry 221.1 #2055: a generic type's static constructor called with no
//! type bracket, in a binding with no declared type.
//!
//! `mut m = HashMap.new()` -- no bracket, no annotation, no argument that
//! carries `K` or `V`, no default (D88) -- gave the binding no type at all:
//! `resolve_generic_static_return` leaves a zero-argument call, the checker
//! then answers `Compat::Unknown` for every later use of `m`, and codegen
//! emits the erased type. The map stays empty, takes values of any type, and
//! `JsonValue.Object(m)` dies with SIGSEGV; `Deque.new()` & co. crash on the
//! first use.
//!
//! D72 types the bracket-less constructor from the annotation, D38 gives the
//! bracket for the cases inference does not cover, D88 fixes a parameter from
//! the arguments or a default only. None of them gives the value a type here,
//! and nothing in the canon infers it from a later use -- so the binding has
//! no type to take: `E_GENERIC_CTOR_UNTYPED`, the sibling of #1517's
//! `E_VARIANT_CTOR_UNTYPED` for a static method instead of a variant.
//!
//! Judged syntactically, like #1517: a parameter is open when no default
//! fixes it, no argument of an overload that takes this many arguments has a
//! type naming it, and no bound of such an argument-typed parameter names it.
//! Codegen infers the type arguments from an argument of the parameter's type
//! (`BufWriter.new(sink)`: `W` from `inner W`; `ArrayGen.default(g)` with `G
//! Generator[T]`: `T` from `G`'s bound), so these are never reported. Not
//! this door's: a method whose value does not depend on an open parameter, a
//! variant of the type, a name two files of the unit declare, a value in any
//! position but a binding. A binding WITH a declared type is judged by
//! `check_untyped_generic_static_ctor_in` (registry 221.1, plan 279 P31): the
//! annotation types the parameters only when it instantiates the call's type.

use super::*;

impl<'a> TypeCheckCtx<'a> {
    /// #2055: a binding with no declared type whose value is `Type.method(..)`
    /// on a generic type, written without a type bracket, that no source
    /// types. Returns `true` when the diagnostic was reported.
    pub(super) fn check_untyped_generic_static_ctor(
        &self,
        value: &Expr,
        binding: &str,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) -> bool {
        self.check_untyped_generic_static_ctor_in(value, binding, None, scope, errors)
    }

    /// The same door for a binding that HAS a declared type (registry 221.1,
    /// plan 279 P31: the sibling of #2055). The annotation types the call's
    /// parameters only when it is an instantiation of the call's own type --
    /// `Counts` (alias `HashMap[str, int]`) does for `HashMap.new()`. Under
    /// any other annotation the call is as open as with no annotation at all:
    /// `mut v Vec[int] = HashMap.new()` passed `check` and the program died
    /// with SIGSEGV on the first use, because the compatibility door saw no
    /// type in the value and answered `Unknown`. `declared` is that
    /// annotation; the diagnostic names it.
    pub(super) fn check_untyped_generic_static_ctor_in(
        &self,
        value: &Expr,
        binding: &str,
        declared: Option<&TypeRef>,
        scope: &HashMap<String, TypeRef>,
        errors: &mut Vec<Diagnostic>,
    ) -> bool {
        let ExprKind::Call { func, args, .. } = &value.kind else { return false };
        let (tyname, method) = match &func.kind {
            ExprKind::Path(parts) if parts.len() == 2 => (parts[0].clone(), parts[1].clone()),
            ExprKind::Member { obj, name } => match &obj.kind {
                ExprKind::Ident(q) if !scope.contains_key(q) => (q.clone(), name.clone()),
                _ => return false,
            },
            // `Type[T].method(..)` carries its own type arguments.
            _ => return false,
        };
        // A name declared in more than one file of the unit may resolve to the
        // wrong declaration: a verdict against the wrong type would be a false
        // refusal (same guard as `variant_ctor_use`).
        if self.colliding_type_names.contains(&tyname) {
            return false;
        }
        let Some(td) = self.types_get_here(&tyname) else { return false };
        if td.generics.is_empty() {
            return false;
        }
        // `Sum.Variant(..)` is a variant constructor: #1517 owns it.
        if let TypeDeclKind::Sum(variants) = &td.kind {
            if variants.iter().any(|v| v.name == method) {
                return false;
            }
        }
        let Some(overloads) = self.method_overloads(&tyname, &method) else { return false };
        if overloads.is_empty()
            || !overloads.iter().all(|f| {
                matches!(
                    &f.receiver,
                    Some(r) if matches!(r.kind, ReceiverKind::Static) && r.type_name == tyname
                )
            })
        {
            return false;
        }
        let params: Vec<&str> = td.generics.iter().map(|g| g.name.as_str()).collect();
        let param_names: HashSet<String> = params.iter().map(|n| n.to_string()).collect();
        // Only the overloads that take this many arguments can be the callee
        // (`Vec.new()`: the 0/1-argument constructor, not the two `#unsafe` ones).
        let candidates: Vec<&FnDecl> = overloads
            .iter()
            .copied()
            .filter(|f| {
                let (min, max) = static_overload_arity_range(f);
                args.len() >= min && max.map_or(true, |m| args.len() <= m)
            })
            .collect();
        if candidates.is_empty() {
            return false;
        }
        let one = |n: &str| -> HashSet<String> { std::iter::once(n.to_string()).collect() };
        // An argument of a candidate types the parameters its type names
        // (`BufWriter.new(sink)`: `W` from `inner W`).
        let typed_by_arg: Vec<&str> = params
            .iter()
            .copied()
            .filter(|n| candidates.iter().any(|f| f.params.iter().any(|p| typeref_mentions_any(&p.ty, &one(n)))))
            .collect();
        // OPEN: no default (D88), no argument types it, and no bound of a
        // parameter an argument types names it (`ArrayGen.default(g)` with
        // `G Generator[T]`: `G` from `elem G`, `T` from `G`'s bound).
        let mut open: Vec<&str> = td
            .generics
            .iter()
            .filter(|g| g.default.is_none())
            .map(|g| g.name.as_str())
            .filter(|n| !typed_by_arg.contains(n))
            .collect();
        loop {
            let fixed: Vec<&str> = open
                .iter()
                .copied()
                .filter(|n| {
                    td.generics.iter().any(|g| {
                        typed_by_arg.contains(&g.name.as_str())
                            && g.bounds.iter().any(|b| typeref_mentions_any(b, &one(n)))
                    })
                })
                .collect();
            if fixed.is_empty() {
                break;
            }
            open.retain(|n| !fixed.contains(n));
        }
        if open.is_empty() {
            return false;
        }
        // A declared type closes the parameters when it instantiates the
        // call's own type with all of them (`HashMap[str, int]`, or an alias
        // of it -- D52). Another type, or the bare name, closes none.
        let mut declared_shown: Option<String> = None;
        if let Some(ann) = declared {
            let spelled = self.spell_through_aliases(ann);
            let own = generic_args(&spelled)
                .is_some_and(|(base, args)| base == tyname && args.len() == params.len());
            if own {
                return false;
            }
            declared_shown = Some(typeref_display(ann));
        }
        let how_open = match &declared_shown {
            Some(shown) => format!(
                "`{binding}` is declared as `{shown}`, which does not instantiate `{tyname}`"
            ),
            None => format!("`{binding}` has no declared type"),
        };
        // A static method whose value does not depend on an open parameter needs
        // none of them: the binding takes its return type regardless. `Self` is
        // the type with all its parameters.
        let depends = candidates.iter().all(|f| {
            let Some(ret) = &f.return_type else { return false };
            let mut subst: HashMap<String, TypeRef> = HashMap::new();
            subst.insert(
                "Self".to_string(),
                TypeRef::Named {
                    path: vec![tyname.clone()],
                    generics: params
                        .iter()
                        .map(|n| TypeRef::Named { path: vec![n.to_string()], generics: Vec::new(), span: value.span })
                        .collect(),
                    span: value.span,
                },
            );
            let ret = crate::const_fn_trampoline::subst_type_ref_pub(ret, &subst);
            typeref_mentions_any(&ret, &param_names)
        });
        if !depends {
            return false;
        }
        self.untyped_static_ctor_calls.borrow_mut().insert(func.span);
        errors.push(Diagnostic::new(
            format!(
                "[E_GENERIC_CTOR_UNTYPED] `{}.{}` has no type to take here: nothing fixes {} of `{}[{}]` -- \
                 {}, the call gives no type arguments and its arguments carry none of them. \
                 Write them in the annotation or in the call: `{} {}[...] = {}.{}` or `{}[...].{}` \
                 (a binding's type comes from its value, never from a later use: D55, D72, D88). \
                 Without them the value has no type and every use of it goes unchecked.",
                tyname,
                method,
                open.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", "),
                tyname,
                params.join(", "),
                how_open,
                binding,
                tyname,
                tyname,
                method,
                tyname,
                method,
            ),
            value.span,
        ));
        true
    }
}
