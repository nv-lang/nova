//! Registry 221.1 №2599: a constructor of a GENERIC user sum, built as the
//! instance the checker read for its position.
//!
//! `Fault(Ok(x))` against `Pick[Res, Result[Inner, Fault]]` reached codegen
//! with no verdict at all: the №658 channel serves non-generic sums only, so
//! the sum came from the name (`debt_find_variant_ctx`, first declaration
//! wins) and its type arguments from each payload's own C type -- `Ok(x)`
//! read as `x`'s type, so `E` was bound to `Inner` and the nested `Ok` was
//! built by the builtin fallback with its defaults (`Result[int, str]`). With
//! by-value payloads the C compiler refused; with pointer payloads a block of
//! the wrong size was written.
//!
//! The checker judges the payload against the instantiated field types and,
//! when nothing was refused, writes the instance into `resolved_types` for
//! the call and for every directly nested constructor (`variant_ctor.rs`,
//! `record_ctor_instance_chain`). An inner generic fn keeps its type
//! parameters there (`Pick[T, Result[T, Fault]]`); `resolved_type_to_c`
//! substitutes them per instance. Codegen reads that verdict here:
//!
//! * `checker_generic_sum_for_ctor` -- the sum (by the identity the checker's
//!   module path names, never by the name alone) and its arguments as C types;
//! * `checker_mono_subst` -- those arguments replace what the payloads' own C
//!   types suggested;
//! * `variant_mono_payload_targets` -- each payload's instantiated field type,
//!   the target its own expression is emitted with (a nested `Ok`/`Err` is then
//!   built by `emit_targeted_result_ctor`, №2590).

use super::CEmitter;
use crate::ast::{ExprId, SumVariantKind, TypeDeclKind};
use crate::types::ResolvedType;

impl CEmitter {
    /// Emit a unit variant of an already selected generic instance.
    pub(super) fn generic_unit_ctor(&self, target: &str, name: &str) -> Option<String> {
        let target = target.trim_end_matches('*');
        let symbols = target.strip_prefix("NovaValue_")
            .map_or_else(|| target.to_string(), |short| format!("Nova_{short}"));
        // Erased method bodies have no constructor for a symbolic instance (#2811).
        if self.debt_mangled_has_nested_placeholder(&symbols) {
            return None;
        }
        let (base, _) = self.generic_type_instance_info.borrow().get(&symbols)?.clone();
        let template = self.generic_template(&base)?;
        let TypeDeclKind::Sum(variants) = &template.kind else { return None };
        variants.iter().any(|variant| variant.name == name
            && matches!(variant.kind, SumVariantKind::Unit))
            .then(|| format!("nova_make_{symbols}_{name}()"))
    }

    /// The GENERIC user sum instance the checker read for the constructor
    /// call `call_id` of the variant `variant` with `argc` payload values:
    /// (the template's base, the instance's type arguments as C types). `None`
    /// when the checker wrote no verdict, the verdict names a builtin sum or
    /// another sum than the one declaring that variant, or an argument is not
    /// a concrete C type.
    /// `emit_call`'s consult: the checker's sum for the constructor, or `None`
    /// (№979: the checker resolved this call to a FUNCTION -- never a ctor).
    pub(super) fn checker_sum_for_ctor(
        &self,
        call_id: ExprId,
        variant: &str,
        argc: usize,
        resolved_callee: bool,
    ) -> Option<(String, Vec<String>)> {
        self.checker_generic_sum_for_ctor_in(call_id, variant, argc, resolved_callee)
            .map(|(sum, _)| (sum, Vec::new()))
    }

    /// №2599: the builtin `Ok`/`Err` fallback of a fn's return type must not
    /// claim a bare ctor the checker read as a variant of ANOTHER sum.
    pub(super) fn checker_names_another_sum(&self, call_id: ExprId) -> bool {
        call_id.is_set()
            && matches!(self.resolved_types.get(&call_id),
                Some(ResolvedType::Named { name, .. }) if name != "Result")
    }

    /// №2599: a payload emitted for its own field type (`target`): a nested
    /// `Ok`/`Err` is then built by №2590, a nested user sum's constructor by
    /// the consult above. Without a target the value is `emitted` as before.
    pub(super) fn emit_ctor_payload(
        &mut self,
        expr: &crate::ast::Expr,
        target: &str,
    ) -> Result<String, String> {
        // Select the lowering before emitting anything. Even a discarded
        // expression may already have emitted statements for its arguments.
        if target.starts_with("NovaOpt_") || self.novares_ok_err(target).is_some() {
            self.emit_expr_with_target_type(expr, target)
        } else {
            self.emit_expr(expr)
        }
    }

    /// №2599: is the payload type `ty` one a NESTED pattern must be told of
    /// (its test and bindings read the payload's own type)? A value-embedded
    /// Option, a mono Result, or an instance of a user sum.
    pub(super) fn nested_pattern_payload(&self, p: &crate::ast::Pattern, is_option: bool, ty: &str) -> bool {
        (is_option && ty.starts_with("NovaOpt_"))
            || (matches!(p, crate::ast::Pattern::Variant { .. })
                && (self.novares_ok_err(ty).is_some() || self.user_sum_instance(ty)))
    }

    fn checker_generic_sum_for_ctor_in(
        &self,
        call_id: ExprId,
        variant: &str,
        argc: usize,
        resolved_callee: bool,
    ) -> Option<(String, Vec<String>)> {
        // №979: the checker resolved this call to a FUNCTION: never a ctor.
        if !call_id.is_set() || resolved_callee {
            return None;
        }
        let ResolvedType::Named { name, module, args, .. } = self.resolved_types.get(&call_id)? else {
            return None;
        };
        if matches!(name.as_str(), "Result" | "Option") {
            return None;
        }
        // The owner by the verdict's own module path. No.1030: a generic
        // template declared in two modules is addressed by its identity key
        // (`resolved_named_to_c`'s own rule), a colliding name by the base the
        // reference's file resolves it to.
        let base = if self.generic_colliding_names.contains(name) {
            let key = if module.is_empty() {
                self.type_key_in(self.ref_file(), name)
            } else {
                // The declaration's module as the checker wrote it (№2599): the
                // same relaxation of a leading package root as `resolved_named_to_c`.
                self.qualified_generic_key(module, name)?
            };
            // No.1030: a name the reference's file does not resolve names no
            // declaration -- `generic_template` would panic below. A miss: the
            // constructor keeps its former emission.
            if key == *name {
                return None;
            }
            key
        } else {
            self.ref_type_base(name, module)
        };
        let td = self.generic_template(&base)?;
        let TypeDeclKind::Sum(variants) = &td.kind else { return None };
        let declared = variants.iter().find(|v| v.name == variant)?;
        if !matches!(&declared.kind, SumVariantKind::Tuple(fields) if fields.len() == argc)
            || args.len() != td.generics.len()
        {
            return None;
        }
        let mut type_args_c = Vec::with_capacity(args.len());
        for arg in args {
            let c = self.resolved_type_to_c(arg).ok()?;
            if c.is_empty() || c == "void*" || self.debt_is_generic_stub_c(&c) {
                return None;
            }
            type_args_c.push(c);
        }
        Some((base, type_args_c))
    }

    /// №2599, the pattern half: the C type of payload field `field` of
    /// `variant` in a user sum whose C type is `scr_ty` (`Nova_Plain*`, the
    /// mono `Nova_Pick____Res__NovaRes_Inner_Fault_p*`), from the instance's
    /// schema (#1338, `ensure_channel_sum_schema` for a generic one). `None`
    /// for the erased template (`void*`), a builtin sum, or an instance whose
    /// schema is not registered yet: the pattern keeps its former sources.
    pub(super) fn user_sum_instance(&self, c_ty: &str) -> bool {
        self.sum_schemas.contains_key(Self::debt_strip_nova_prefix(c_ty.trim_end_matches('*')))
    }

    pub(super) fn user_sum_pattern_field(
        &self,
        scr_ty: &str,
        variant: &str,
        field: usize,
    ) -> Option<String> {
        let instance = Self::debt_strip_nova_prefix(scr_ty.trim_end_matches('*').trim());
        let ty = self.sum_schemas.get(instance)?.get(variant)?.get(field)?;
        (ty != "void*" && !ty.starts_with("Nova_T")).then(|| ty.clone())
    }

    /// №2599, `try_infer_variant_mono_args` step 4: the checker's arguments
    /// for the instance of `parent_type` replace every binding the payloads'
    /// own C types suggested (a nested constructor's payload reveals the wrong
    /// argument). A verdict for another sum, or none, leaves `subst` as is.
    pub(super) fn checker_mono_subst(
        &self,
        parent_type: &str,
        variant: &str,
        argc: usize,
        call_id: Option<ExprId>,
        subst: &mut [(String, Option<String>)],
    ) {
        let Some(call_id) = call_id else { return };
        let Some((base, type_args_c)) = self.checker_generic_sum_for_ctor_in(call_id, variant, argc, false)
        else { return };
        if base != parent_type || type_args_c.len() != subst.len() {
            return;
        }
        for (slot, c) in subst.iter_mut().zip(type_args_c) {
            slot.1 = Some(c);
        }
    }

    /// The instantiated C type of each payload field of `variant` in the
    /// instance `parent_type[type_args_c]` -- the target the payload's own
    /// expression is emitted with. `None` for a field whose type does not
    /// lower: the payload keeps its ordinary emission.
    pub(super) fn variant_mono_payload_targets(
        &self,
        parent_type: &str,
        variant: &str,
        type_args_c: &[String],
    ) -> Vec<Option<String>> {
        let Some(td) = self.generic_template(parent_type) else { return Vec::new() };
        if td.generics.len() != type_args_c.len() {
            return Vec::new();
        }
        let subst: Vec<(String, Option<String>)> = td
            .generics
            .iter()
            .map(|g| g.name.clone())
            .zip(type_args_c.iter().map(|c| Some(c.clone())))
            .collect();
        let TypeDeclKind::Sum(variants) = &td.kind else { return Vec::new() };
        let Some(declared) = variants.iter().find(|v| v.name == variant) else { return Vec::new() };
        let SumVariantKind::Tuple(fields) = &declared.kind else { return Vec::new() };
        fields
            .iter()
            .map(|field| {
                self.apply_type_subst_to_ref(field, &subst)
                    .filter(|c| !c.is_empty() && *c != "void*" && !self.debt_is_generic_stub_c(c))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::CEmitter;

    #[test]
    fn d478_refusal_assignment_calls_the_specialized_constructor() {
        crate::testing::on_compiler_stack(|| {
            let source = include_str!("../../../../spec_tests/conformance/standalone/d478_generic_ctor_symbol.nv");
            let mut module = crate::parser::parse(source).expect("parse the constructor fixture");
            let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .expect("compiler-codegen has a repository parent");
            let path = repo.join("spec_tests/conformance/standalone/d478_generic_ctor_symbol.nv");
            let prepared = crate::check_pipeline::prepare_module_for_check(
                &path, &mut module, repo, &repo.join("std/src"), false,
            )
            .unwrap_or_else(|_| panic!("prepare the constructor fixture"));
            let env = crate::types::check_module_with_sig_table(
                &module,
                prepared.sig_table.expect("module signature table"),
            )
            .expect("check the constructor fixture");
            crate::types::annotate_map_literals(&mut module, &env);
            crate::desugar::desugar_module(&mut module);
            crate::types::infer_effects(&mut module);
            crate::callnorm::normalize_module(&mut module, &env.resolved_callees);
            crate::number_exprs::number_unset_exprs(&mut module);

            let mut emitter = CEmitter::new();
            emitter.set_resolved_callees(&env.resolved_callees);
            let mut resolved_types = prepared.resolved_types_seed;
            resolved_types.extend(env.resolved_types);
            emitter.set_resolved_types(&resolved_types);
            emitter.set_resolved_variant_ctors(&env.resolved_variant_ctors);
            let (c, _) = emitter.emit_module(&module).expect("generate native C");
            assert!(
                c.contains("state = nova_make_Nova_BatchState____nova_str_RefusedBeforeSend("),
                "the assignment must call the BatchState[str] constructor"
            );
            assert!(
                !c.contains("state = nova_make_BatchState_RefusedBeforeSend("),
                "the assignment may not use the erased template constructor"
            );
        });
    }
}
