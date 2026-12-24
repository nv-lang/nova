//! Registry 221.1 #1414 -- a protocol DEFAULT method called on a VALUE receiver.
//!
//! The call site synthesizes the default body (`try_synthesize_default_method`)
//! for the receiver's type, named from the receiver's C type. It stripped only
//! the heap prefix `Nova_`, so a value record / payload-less sum
//! (`NovaValue_X`) or a named tuple (`NovaTuple_X`) produced no type name the
//! registry knows; synthesis missed and the call fell through to a FIELD
//! access (`a.near` -- "no member named 'near' in 'struct NovaValue_X'").
//! A heap receiver was fine.
//!
//! The receiver ABI of a value type's method is its pointer carrier (D226), so
//! the synthesized body takes `NovaValue_X* nova_self` (its `Self` positions
//! are the value since #1395) and the call passes the receiver by address,
//! through the same `prepare_method_recv` every other value-receiver method
//! call uses (an rvalue receiver is hoisted to a temporary there).
//!
//! #1598 (D488 rule 2): a small `ro @` receiver is passed by copy -- the body
//! then takes `NovaValue_X nova_self` and the call passes the value; the door
//! is `recv_by_copy`, the same one every method definition and call asks (a
//! default body is called `ro`, as the call site has always assumed).

use std::collections::{HashMap, HashSet};

use crate::ast::TypeRef;
use crate::parser::{impl_spec_base_name, parse_type_str};

use super::CEmitter;

/// Which protocols may answer a default-method synthesis (D186 gate table).
pub(super) enum DefaultSource {
    /// Bare call / interpolation: only protocols the type opted into (`#impl`).
    ImplGate,
    /// Vtable thunk for a coercion / cast, debug auto-derive: any protocol.
    Any,
    /// Registry 221.1 №2364: the receiver is `[T P]`-typed, only `P` (and the
    /// other bounds of `T`).
    Bounds(Vec<String>),
}

impl CEmitter {
    // #2563: #impl belongs to the declaration. Keep the concrete instance
    // name for the generated symbol and cache, even when looking up Part[U].
    pub(super) fn default_impl_specs(&self, name: &str) -> Option<&HashSet<String>> {
        self.type_impl_protocols.get(name).or_else(|| {
            if !Self::debt_contains_mono_sep(name) { return None; }
            let instances = self.generic_type_instance_info.borrow();
            let (base, _) = instances.get(&format!("Nova_{name}"))?;
            self.type_impl_protocols.get(base)
        })
    }

    /// The registry uses the protocol name, while #impl stores the entire
    /// specialization. Parse it as a type so nested arguments stay intact.
    fn default_impl_subst(
        &self, type_name: &str, protocol: &str,
    ) -> Option<HashMap<String, TypeRef>> {
        let specs = self.default_impl_specs(type_name)?;
        if specs.contains(protocol) {
            return Some(HashMap::new());
        }
        let spec = specs.iter().find(|s| impl_spec_base_name(s) == protocol)?;
        let (params, _) = self.protocol_method_registry.get(protocol)?;
        let TypeRef::Named { generics, .. } = parse_type_str(spec).ok()? else { return None };
        if params.len() != generics.len() { return None; }
        Some(params.iter().cloned().zip(generics).collect())
    }

    // Lower a protocol type in the receiver's scope. Its generic arguments
    // are already lowered, so do not reconstruct Nova types from C names.
    fn default_type_c(&self, type_name: &str, ty: &TypeRef) -> Option<String> {
        if !Self::debt_contains_mono_sep(type_name) { return self.type_ref_to_c(ty).ok(); }
        let instance = self.generic_type_instance_info.borrow()
            .get(&format!("Nova_{type_name}")).cloned();
        let Some((base, args)) = instance else { return self.type_ref_to_c(ty).ok() };
        let template = self.generic_type_templates.get(&base)?;
        let bindings: Vec<_> = template.generics.iter().zip(&args)
            .map(|(g, arg)| (g.name.clone(), self.arg_c(arg))).collect();
        let saved = self.type_subst_overrides.borrow().clone();
        self.type_subst_overrides.borrow_mut().extend(bindings);
        let result = self.type_ref_to_c(ty).ok();
        *self.type_subst_overrides.borrow_mut() = saved;
        result
    }

    // Resolve all arguments before shadowing any receiver variables with
    // the protocol's own parameters. The candidate scope restores the map.
    pub(super) fn bind_default_impl(&mut self, type_name: &str, protocol: &str) -> bool {
        let Some(args) = self.default_impl_subst(type_name, protocol) else {
            // [INV-PROPERTY] A malformed specialization must never borrow
            // the caller's bindings. This early return rejects a matching
            // #impl before extending current_type_subst. Only an ungated
            // thunk with no matching #impl may proceed without bindings.
            return !self.default_impl_specs(type_name).is_some_and(|specs|
                specs.iter().any(|spec| impl_spec_base_name(spec) == protocol));
        };
        let bindings = args.into_iter()
            .map(|(name, ty)| self.default_type_c(type_name, &ty).map(|c| (name, Self::lift_c_name(c))))
            .collect::<Option<Vec<_>>>();
        let Some(bindings) = bindings else { return false };
        self.current_type_subst.extend(bindings);
        true
    }

    /// Registry 221.1 №2364 (D183 + D186): the protocols a generic bound names
    /// for the receiver of a method call inside a monomorphized body.
    ///
    /// `fn measure[T Measured](x T) => x.size()` -- the checker accepts the
    /// call through the bound (D186: "Caller opted in через bound"), but the
    /// call site named the receiver by its CONCRETE C type (`Box`) and asked
    /// the default-body synthesis for it under the bare-call `#impl` gate.
    /// The gate said no, the call fell through to a FIELD access, and Clang
    /// reported `no member named size in struct Nova_Box`. The substitution
    /// keeps `T → Box` only; the bound lived in the declaration, so the two
    /// monomorphization entries carry `fn_decl.generics` along.
    ///
    /// The receiver's DECLARED type is read from the parameter's declared
    /// TypeRef (`current_fn_param_typerefs`), from a local noted by
    /// `note_bound_typed_local`, and from the checker's channel
    /// (`resolved_types`, `TypeParam`) for anything else. Only a bare type
    /// parameter counts -- `x T` with `[T P]`, not `x Vec[T]`.
    pub(super) fn bound_protocols_of_receiver(&self, obj: &crate::ast::Expr) -> Vec<String> {
        use crate::ast::ExprKind;
        let param = match &obj.kind {
            ExprKind::Ident(name) => {
                match self.current_fn_param_typerefs.get(name).and_then(|t| self.declared_type_param(t)) {
                    Some(p) => Some(p),
                    None => self.bound_typed_locals.get(name).cloned(),
                }
                .or_else(|| self.bound_param_from_channel(obj))
            }
            _ => self.bound_param_from_channel(obj),
        };
        let Some(param) = param else { return Vec::new() };
        self.bounds_of_type_param(&param)
    }

    /// №2364: lower `obj.method(args)` through the receiver's bound when the
    /// receiver is a `[T P]`-typed value and `P` has a default body for the
    /// method. `None` when nothing applies (no bound, no default, or the type
    /// declares the method explicitly) -- the ordinary dispatch continues.
    pub(super) fn emit_bound_default_call(
        &mut self,
        obj: &crate::ast::Expr,
        method: &str,
        args: &[crate::ast::CallArg],
    ) -> Result<Option<String>, String> {
        let bound_protocols = self.bound_protocols_of_receiver(obj);
        if bound_protocols.is_empty() {
            return Ok(None);
        }
        let obj_ty = self.recv_c_type_materialized(obj).unwrap_or_default();
        let (type_name, recv_c_ty, by_addr) = self.default_method_recv(&obj_ty);
        if type_name.is_empty() || obj_ty.is_empty() {
            return Ok(None);
        }
        let Some(c_fn) = self.try_synthesize_default_method_bounded(
            &type_name, &recv_c_ty, method, &bound_protocols) else {
            return Ok(None);
        };
        let obj_c = self.emit_expr(obj)?;
        let obj_c = if by_addr {
            self.prepare_method_recv(&obj_c, &obj_ty, false, Some(obj))
        } else {
            obj_c
        };
        let mut call_args = vec![obj_c];
        for a in args {
            call_args.push(self.emit_expr(a.expr())?);
        }
        Ok(Some(format!("{}({})", c_fn, call_args.join(", "))))
    }

    fn bounds_of_type_param(&self, param: &str) -> Vec<String> {
        self.current_fn_generics.iter()
            .find(|g| g.name == param)
            .map(|g| g.bounds.iter()
                .filter_map(|b| match b {
                    TypeRef::Named { path, generics, .. } if path.len() == 1 && generics.is_empty() =>
                        Some(path[0].clone()),
                    _ => None,
                })
                .collect())
            .unwrap_or_default()
    }

    /// The type parameter a declared TypeRef names, if it is one of the
    /// enclosing body's own generic parameters.
    fn declared_type_param(&self, ty: &TypeRef) -> Option<String> {
        match ty {
            TypeRef::Named { path, generics, .. } if path.len() == 1 && generics.is_empty()
                && self.current_fn_generics.iter().any(|g| g.name == path[0]) =>
                Some(path[0].clone()),
            _ => None,
        }
    }

    /// №2364: a plain `let` that binds a local as a type parameter -- by its
    /// annotation (`ro y T = ...`) or by copying a parameter or an earlier
    /// such local (`ro y = x`). Other binding sites (pattern binding, closure
    /// parameters) do not reach here and are outside the fix.
    pub(super) fn note_bound_typed_local(
        &mut self,
        binding: &str,
        declared: Option<&TypeRef>,
        value: &crate::ast::Expr,
    ) {
        if self.current_fn_generics.is_empty() { return; }
        let param = declared.and_then(|t| self.declared_type_param(t)).or_else(|| {
            match &value.kind {
                crate::ast::ExprKind::Ident(v) => self.declared_type_param(
                    self.current_fn_param_typerefs.get(v)?)
                    .or_else(|| self.bound_typed_locals.get(v).cloned()),
                _ => None,
            }
        });
        if let Some(param) = param {
            self.bound_typed_locals.insert(binding.to_string(), param);
        }
    }

    fn bound_param_from_channel(&self, obj: &crate::ast::Expr) -> Option<String> {
        if !obj.id.is_set() { return None; }
        match self.resolved_types.get(&obj.id) {
            Some(crate::types::ResolvedType::TypeParam(name)) => Some(name.clone()),
            _ => None,
        }
    }

    /// The C return type of `type_name.method(..)` when it is a protocol
    /// DEFAULT method the type opted into (`#impl(P)`, the same gate the call
    /// site's synthesis applies) and that has not been synthesized yet.
    ///
    /// The checker writes no channel for such a call, and the synthesis
    /// registers `(type, method)` only when the CALL is emitted -- after the
    /// result's temporary was typed. The return inference (`infer_call_ret_c`,
    /// branch B03) answered from the FIRST protocol anywhere with a default
    /// method of that name, and lowered its `Self` through whatever `Self`
    /// the emitter had bound last -- another type's (`P1414Lv.Mid.pick(..)`
    /// declared `NovaTuple_P1414Tv`, #1413's class). Now: only protocols the
    /// type opted into, and `Self` is the receiver's type (#1395). A return
    /// the lowering cannot answer stays `None`.
    ///
    /// №2364: the same lookup through a generic bound -- `protocols` is what
    /// `bound_protocols_of_receiver` found for the receiver.
    pub(super) fn default_method_ret_c(&self, type_name: &str, method: &str) -> Option<String> {
        self.default_impl_specs(type_name)?;
        self.default_method_ret_c_in(type_name, method, |p| self.default_impl_subst(type_name, p))
    }

    pub(super) fn default_method_ret_c_bounded(
        &self,
        type_name: &str,
        method: &str,
        bound_protocols: &[String],
    ) -> Option<String> {
        // In the order the bound names them -- the registry is a hash map, and
        // two bounds may carry a default of the same name with different types.
        bound_protocols.iter().find_map(|p| {
            self.default_method_ret_c_in(type_name, method, |q| (q == p.as_str()).then(HashMap::new))
        })
    }

    fn default_method_ret_c_in(
        &self,
        type_name: &str,
        method: &str,
        from_protocol: impl Fn(&str) -> Option<HashMap<String, TypeRef>>,
    ) -> Option<String> {
        let ret = self
            .protocol_method_registry
            .iter()
            .find_map(|(p, (_, ms))| {
                let m = ms.iter().find(|m| m.name == method && m.default_body.is_some())?;
                let subst = from_protocol(p)?;
                Some(m.return_type.as_ref().map(|t| crate::types::subst_typeref(t, &subst)))
            })?;
        match ret {
            None => Some("nova_unit".to_string()),
            Some(TypeRef::Named { path, generics, span }) if path.len() == 1 && path[0] == "Self" && generics.is_empty() => self
                .type_ref_to_c(&TypeRef::Named { path: vec![type_name.to_string()], generics, span })
                .ok(),
            Some(t) => self.default_type_c(type_name, &t),
        }
    }

    /// `(type name, receiver C type for the synthesized body, is value)` for
    /// a receiver whose materialized C type is `obj_ty`.
    pub(super) fn default_method_recv(&self, obj_ty: &str) -> (String, String, bool) {
        if Self::is_value_struct_val(obj_ty) {
            let name = obj_ty
                .strip_prefix("NovaTuple_")
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| Self::debt_strip_value_prefix_or_nova_trim_start(obj_ty));
            if self.recv_by_copy(obj_ty, false) {
                return (name, obj_ty.to_string(), false); // #1598: by copy
            }
            (name, format!("{}*", obj_ty), true)
        } else {
            (self.debt_strip_nova_trim_start_no_ws(obj_ty), obj_ty.to_string(), false)
        }
    }
}
