//! Emission of concrete generic type definitions.

use super::*;

impl CEmitter {
    pub(super) fn emit_generic_type_instance(
        &mut self,
        template: &crate::ast::TypeDecl,
        type_subst: &[(String, String)],
        mangled: &str,
    ) -> Result<(), String> {
        // D525: an instance of a record family is laid out as the composition
        // of the specialization; its members are already the instance's.
        let (resolved, family) = self.family_instance(template, type_subst, mangled)?;
        let template = &*resolved;
        let type_subst: &[(String, String)] = if family { &[] } else { type_subst };
        // [race-198 class-closure]: см. override_maps_scope_enter doc.
        let ovr_saved = self.override_maps_scope_enter();
        let r = self.emit_generic_type_instance_scoped_inner(template, type_subst, mangled);
        self.override_maps_scope_exit(ovr_saved, r.is_ok());
        r
    }

    fn emit_generic_type_instance_scoped_inner(
        &mut self,
        template: &crate::ast::TypeDecl,
        type_subst: &[(String, String)],
        mangled: &str,
    ) -> Result<(), String> {
        // [M-http-compress-errorkind-crosspkg-collision] fix (mirrors the
        // non-generic type-decl emission gate at emit_type_decl, ~15621): a
        // generic template's own fields/variant payloads are lowered here via
        // `type_ref_to_c` OUTSIDE any fn/test emission scope (this runs from
        // `drain_generic_type_worklist`, called both between module phases and
        // from mono-body drains — `current_emit_file_id` is whatever the LAST
        // fn/test/type left it as, often `None` at CU start). A field typed
        // with a COLLIDING simple name (e.g. a generic wrapper instantiated
        // over `HttpError`, whose OWN field `kind ErrorKind` gets re-lowered
        // when the wrapper's struct body references the inner type) then hits
        // `ref_type_base`'s bare-name fallthrough (`current_emit_file_id` is
        // None/stale, not the template's declaring file) — emitting an
        // unqualified `Nova_ErrorKind*` even though `ErrorKind` collides
        // between http/compress in this CU (D381 catches the TYPE's own
        // struct/tag emission, but not a re-lowering of the SAME field type
        // string from inside a generic instance body). GATED like the
        // existing type-decl block: byte-identical when this CU has no
        // cross-module/per-file type collision at all.
        let saved_emit_file_id_gti = self.current_emit_file_id;
        if self.any_type_file_collision() {
            self.current_emit_file_id = Some(template.span.file_id);
        }

        let r = self.emit_generic_type_instance_body(template, type_subst, mangled);
        self.current_emit_file_id = saved_emit_file_id_gti;
        r
    }

    fn emit_generic_type_instance_body(
        &mut self,
        template: &crate::ast::TypeDecl,
        type_subst: &[(String, String)],
        mangled: &str,
    ) -> Result<(), String> {
        use crate::ast::TypeDeclKind;
        use crate::ast::SumVariantKind;

        let saved_subst = std::mem::replace(
            &mut self.current_type_subst,
            Self::subst_map_from_c_pairs(type_subst.iter().cloned()),
        );
        // [реестр 221.1 №139 Round 3] Side-channel for the Record arm below
        // to hand its (struct_c_name, field_c_tys) back to the caller
        // (`drain_generic_type_worklist`) without threading a new return
        // value through `emit_generic_type_instance`/`_scoped_inner` (both
        // shared, non-Record-specific plumbing). Reset here so a STALE
        // value from a PRIOR (unrelated) call never leaks through for a
        // non-Record kind (Sum/Newtype/etc., which leave it `None` — those
        // stay on the ORIGINAL direct-to-`generic_type_defs_buf` path,
        // unchanged; see `render_unified_value_types` doc for why only
        // Record-kind is unified for now).
        self.last_generic_record_instance = None;

        match template.kind.clone() {
            TypeDeclKind::Record(fields) => {
                let mut schema: HashMap<String, String> = HashMap::new();
                // Pre-compute field types so we can emit forward decls for
                // pointer-to-struct fields before the struct definition. This
                // handles cases where a field references another generic instance
                // (e.g. `Nova_Lru____K__V` has `Nova_HashMap____K__V* store`)
                // that may be instantiated later in generic_type_defs_buf.
                // Plan 70 PhaseA3: strict — mono'd generic type instance fields.
                let field_ctys: Vec<String> = fields.iter()
                    .map(|f| self.type_ref_to_c(
                        // **Plan 147 Ф.3 (D246, 3-axis L3):** binding-mut
                        // promotion REMOVED — pointee-mut is from the TYPE
                        // (`*mut T`), not inherited from the field's `mut`
                        // binding. `Vec.data` is declared `*mut T` explicitly,
                        // so its pointee stays writable (`Nova_T*`) and the
                        // forward-`typedef` still fires (a `*mut` pointee is
                        // not `const`-qualified).
                        &f.ty,
                    ).map_err(|e| self.err_no_int_fallback(
                        &format!("mono'd generic type instance field `{}`", f.name),
                        &e,
                    )))
                    .collect::<Result<Vec<_>, _>>()?;
                for c_ty in &field_ctys {
                    if c_ty.ends_with('*') {
                        // Plan 131 Ф.3: strip ALL trailing `*` so pointer-to-
                        // pointer fields (`*mut T` over a record T → `Nova_Pt**`)
                        // forward-declare the base struct (`Nova_Pt`), not the
                        // invalid `typedef struct Nova_Pt* Nova_Pt*;`.
                        let base = c_ty.trim_end_matches(|ch| ch == '*' || ch == ' ');
                        // [M-atomicint-record-field-typedef-collision] fix
                        // (2026-07-11) — same guard as the non-generic
                        // `emit_record_type`/`emit_sum_type` pre-passes: a
                        // generic instance field of a runtime-backed sync
                        // primitive type must not get a competing forward
                        // typedef (its real one is already `#include`d).
                        //
                        // [реестр 221.1 №139 Round 3] ALSO forward-declare a
                        // pointer-to-positional-mono-tuple/fixarr
                        // (`_NovaTuple_2_..`/`_NovaTupleN`/`_NovaFixArr_..`,
                        // e.g. a Vec-mono's `_NovaTuple_..* data`) — these now
                        // join the unified topo-sort too
                        // (`render_unified_value_types`) and, being a
                        // pointer reference, carry NO ordering edge, so the
                        // pointee may legitimately sort AFTER this instance;
                        // only a forward-decl (not the full body) is needed
                        // here regardless of that order.
                        if base.starts_with("Nova_")
                            && !Self::debt_is_runtime_backed_newtype(
                                base.trim_start_matches("Nova_"),
                            )
                        {
                            self.line(&format!("typedef struct {0} {0};", base));
                        } else if base.starts_with("_NovaTuple_") || base.starts_with("_NovaFixArr_") {
                            // NOTE trailing underscore on `_NovaTuple_` —
                            // excludes the legacy anonymous-struct form
                            // `_NovaTupleN` (see `debt_is_guaranteed_struct_tag`'s
                            // doc for the exact redefinition error this
                            // avoids).
                            self.line(&format!("typedef struct {0} {0};", base));
                        } else if base.starts_with("NovaRes_")
                            || base.starts_with("NovaOpt_Nova")
                            || (base.starts_with("NovaOpt_") && base.contains("____"))
                        {
                            // [M-chan-nested-mono-value-dep-order] (wave 0.1.2,
                            // bug catalog item 2, 2026-11-03): a payload type
                            // that occurs ONLY as a substituted generic arg
                            // inside a channel/Vec mono name (`Chan[Result[str,str]]`
                            // → Vec's `data` is `NovaRes_nova_str_nova_str**`)
                            // has its typedef registered lazily in the
                            // `__NOVARES_TYPEDEFS__`/`__NOVAOPT_TYPEDEFS__`
                            // splices, which sit AFTER the unified
                            // value-record section this instance belongs to —
                            // the pointer field needs a forward typedef here.
                            // Codegen owns every `NovaRes_*` and every
                            // `NovaOpt_<Nova…>`/mono-mangled tag (the runtime
                            // only macro-declares `NovaOpt_<primitive>` via
                            // NOVA_OPT_DECL, which this guard excludes), so a
                            // `typedef struct X X;` here is the canonical
                            // compatible-redecl pair with the later full body
                            // (C11 6.7p3).
                            self.line(&format!("typedef struct {0} {0};", base));
                        }
                    }
                }
                // Plan 153.2 Ф.1 (STAGE 1 — by-value generic value-records):
                // a `value` template (`type X[T] value { … }`) monomorphizes to
                // an INLINE struct `NovaValue_<short>` registered in
                // `value_record_names` — exactly mirroring the non-generic
                // `emit_value_record_type` path. The record literal then takes
                // the `value_record_names` stack-init branch (`NovaValue_X t;
                // t.f = v;`) instead of `nova_alloc(sizeof(Nova_X))`, killing the
                // wrapper heap allocation. Heap templates keep `struct Nova_<…>`
                // (pointer ABI). `short` = mangled name minus the `Nova_` prefix,
                // the key the value-record machinery expects (parity with the
                // non-generic value-record which keys by bare type name).
                let short = Self::debt_mono_short_name(mangled).to_string();
                let is_value = matches!(template.allocation, crate::ast::AllocKind::Value);
                let struct_c_name = if is_value {
                    format!("NovaValue_{}", short)
                } else {
                    mangled.to_string()
                };
                // [реестр 221.1 №139 Round 3] Hand (name, deps) back to
                // `drain_generic_type_worklist` via the side-channel BEFORE
                // `field_ctys` is consumed by the `.zip` below.
                self.last_generic_record_instance =
                    Some((struct_c_name.clone(), field_ctys.clone()));
                // Forward decl to handle circular/self-referential types
                self.line(&format!("typedef struct {0} {0};", struct_c_name));
                self.line(&format!("struct {} {{", struct_c_name));
                self.indent += 1;
                if is_value && fields.is_empty() {
                    self.line("char _empty_value_record_marker;");
                }
                for (f, c_ty) in fields.iter().zip(field_ctys) {
                    let mf = Self::mangle_field_name(&f.name);
                    self.line(&format!("{} {};", c_ty, mf));
                    schema.insert(f.name.clone(), c_ty);
                }
                self.indent -= 1;
                self.line("};");
                self.line("");
                // Schema is keyed by the short mono name for BOTH forms (heap
                // path also strips `Nova_`).
                self.record_schemas.insert(short.clone(), schema);
                if is_value {
                    // Activate the D226 value-record ABI for this mono instance:
                    // mark it value, and alias the short name → its by-value
                    // C-type so any `type_ref_to_c`/`type_aliases` consumer that
                    // keys by the short name resolves to `NovaValue_<short>`.
                    self.value_record_names.insert(short.clone());
                    self.type_aliases.insert(
                        short.clone(), format!("NovaValue_{}", short));
                }
            }
            TypeDeclKind::Sum(variants) => {
                let inline = self.value_generic_sum_templates.contains(&template.name);
                if inline {
                    self.user_type_fwd_decls.push_str(&Self::sum_tag_declaration(
                        &variants, mangled, &format!("{mangled}_Tag"),
                    ));
                    let name = Self::debt_mono_short_name(mangled);
                    let c_name = format!("NovaValue_{name}");
                    self.user_type_fwd_decls.push_str(&format!("typedef struct {c_name} {c_name};
"));
                    self.value_sum_names.insert(name.to_string());
                    self.emit_inline_sum(name, mangled, &format!("{mangled}_Tag"), &variants)?;
                    self.current_type_subst = saved_subst;
                    return Ok(());
                }
                // Tag enum
                self.line("typedef enum {");
                self.indent += 1;
                for v in &variants {
                    // №296: thread explicit discriminant into the mono/
                    // generic-instance tag enum too — same rule as the
                    // non-generic emit_sum_type path above.
                    match v.discriminant {
                        Some(d) => self.line(&format!("NOVA_TAG_{}_{} = {},", mangled, v.name, d)),
                        None => self.line(&format!("NOVA_TAG_{}_{},", mangled, v.name)),
                    }
                }
                self.indent -= 1;
                self.line(&format!("}} {}_Tag;", mangled));


                let mut sum_schema: HashMap<String, Vec<String>> = HashMap::new();
                // Forward decl
                self.line(&format!("typedef struct {0} {0};", mangled));
                self.line(&format!("struct {} {{", mangled));
                self.indent += 1;
                self.line(&format!("{}_Tag tag;", mangled));
                self.line("union {");
                self.indent += 1;
                let has_payload = variants.iter().any(|v| !matches!(v.kind, SumVariantKind::Unit));
                if !has_payload {
                    self.line("char _dummy;");
                }
                for v in &variants {
                    match &v.kind {
                        SumVariantKind::Unit => {
                            sum_schema.insert(v.name.clone(), vec![]);
                        }
                        SumVariantKind::Tuple(types) => {
                            let mut field_types = Vec::new();
                            self.line("struct {");
                            self.indent += 1;
                            for (i, ty) in types.iter().enumerate() {
                                let tc = self.type_ref_to_c(ty)?;
                                field_types.push(tc.clone());
                                self.line(&format!("{} _{};", tc, i));
                            }
                            self.indent -= 1;
                            self.line(&format!("}} {};", Self::mangle_field_name(&v.name)));
                            sum_schema.insert(v.name.clone(), field_types);
                        }
                        SumVariantKind::Record(fields) => {
                            let mut field_types = Vec::new();
                            self.line("struct {");
                            self.indent += 1;
                            for f in fields {
                                let tc = self.type_ref_to_c(&f.ty)?;
                                field_types.push(tc.clone());
                                let mf = Self::mangle_field_name(&f.name);
                                self.line(&format!("{} {};", tc, mf));
                                let schema_base = Self::debt_strip_nova_prefix(mangled);
                                let key = format!("{}::{}::{}", schema_base, v.name, f.name);
                                self.record_variant_field_types.insert(key, tc);
                            }
                            let schema_base = Self::debt_strip_nova_prefix(mangled);
                            let order_key = format!("{}::{}", schema_base, v.name);
                            let field_names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
                            self.record_variant_field_order.insert(order_key, field_names);
                            self.indent -= 1;
                            self.line(&format!("}} {};", Self::mangle_field_name(&v.name)));
                            sum_schema.insert(v.name.clone(), field_types);
                        }
                    }
                }
                self.indent -= 1;
                self.line("} payload;");
                self.indent -= 1;
                self.line("};");
                self.line("");

                // Constructor functions for each variant
                let mangled_clone = mangled.to_string();
                for v in &variants {
                    let field_types = sum_schema.get(&v.name).cloned().unwrap_or_default();
                    let params: String = field_types.iter().enumerate()
                        .map(|(i, t)| format!("{} _{}", t, i))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let params_str = if params.is_empty() { "void".to_string() } else { params };
                    self.line(&format!(
                        "{storage}{name}* nova_make_{name}_{var}({params}) {{",
                        storage = self.top_level_storage(), name = mangled_clone, var = v.name, params = params_str
                    ));
                    self.indent += 1;
                    self.line(&format!(
                        "{name}* _r = ({name}*)nova_alloc(sizeof({name}));",
                        name = mangled_clone
                    ));
                    self.line(&format!("_r->tag = NOVA_TAG_{name}_{var};",
                        name = mangled_clone, var = v.name));
                    match &v.kind {
                        SumVariantKind::Unit => {}
                        SumVariantKind::Tuple(_) => {
                            for (i, _) in field_types.iter().enumerate() {
                                self.line(&format!("_r->payload.{var}._{i} = _{i};", var = Self::mangle_field_name(&v.name), i = i));
                            }
                        }
                        SumVariantKind::Record(fields) => {
                            for (i, f) in fields.iter().enumerate() {
                                let mf = Self::mangle_field_name(&f.name);
                                self.line(&format!("_r->payload.{var}.{fname} = _{i};",
                                    var = Self::mangle_field_name(&v.name), fname = mf, i = i));
                            }
                        }
                    }
                    self.line("return _r;");
                    self.indent -= 1;
                    self.line("}");
                    self.line("");
                }
                let sum_key = Self::debt_strip_nova_prefix(mangled);
                // Plan 62.A.bis Ф.2.1: mirror legacy insert в registry.
                // Generic mono'd sum types — heap-pointer ABI (PointerErrorLike).
                let variant_order: Vec<String> = variants.iter()
                    .map(|v| v.name.clone()).collect();
                self.sum_schema_registry.register_user_sum(
                    sum_key,
                    &sum_schema,
                    mangled,
                    crate::codegen::sum_schema_registry::SumAbi::PointerErrorLike,
                    &variant_order,
                );
                self.sum_schemas.insert(sum_key.to_string(), sum_schema);
            }
            TypeDeclKind::Opaque => {
                // Plan 103.5: special runtime-backed generic types that need
                // per-T struct + methods emitted by codegen (not fully in
                // the runtime header, because T is generic).
                let base_name = template.name.clone();
                match base_name.as_str() {
                    "OnceCell" => {
                        let t_cty = type_subst.iter()
                            .find(|(k, _)| k == "T")
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| "nova_int".to_string());
                        self.emit_oncecell_instance(mangled, &t_cty);
                    }
                    "Lazy" => {
                        let t_cty = type_subst.iter()
                            .find(|(k, _)| k == "T")
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| "nova_int".to_string());
                        self.emit_lazy_instance(mangled, &t_cty);
                    }
                    _ => {
                        // Other opaque types: C struct lives in runtime header,
                        // no per-T emission needed.
                    }
                }
            }
            // Plan 91.12 V2 (D126 retract — sync types migration): runtime-backed
            // generic newtypes need the same per-T struct + methods emission as
            // their predecessor `external type` (Opaque) form. After migration:
            //   `external type OnceCell[T]` → `type OnceCell[T](ptr)`
            //   `external type Lazy[T]`     → `type Lazy[T](ptr)`
            // The Newtype declaration carries no body; per-T mono path routes to
            // the same emit_oncecell_instance / emit_lazy_instance helpers.
            // The Nova-level typedef declaration emission is suppressed for these
            // names (see emit_type_decl Newtype branch — RUNTIME_BACKED_NEWTYPES
            // list); per-T mono here defines the actual C struct.
            TypeDeclKind::Newtype(_) => {
                let base_name = template.name.clone();
                match base_name.as_str() {
                    "OnceCell" => {
                        let t_cty = type_subst.iter()
                            .find(|(k, _)| k == "T")
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| "nova_int".to_string());
                        self.emit_oncecell_instance(mangled, &t_cty);
                    }
                    "Lazy" => {
                        let t_cty = type_subst.iter()
                            .find(|(k, _)| k == "T")
                            .map(|(_, v)| v.clone())
                            .unwrap_or_else(|| "nova_int".to_string());
                        self.emit_lazy_instance(mangled, &t_cty);
                    }
                    _ => {
                        // Regular newtype `type X(T)` — handled in emit_type_decl
                        // (typedef T Nova_X). Generic newtype без runtime backing
                        // currently не используется; per-T mono no-op для них.
                    }
                }
            }
            // реестр 221.1 №502: a GENERIC named tuple (`type Ent[K, V](key K, value
            // V)`) template instance had NO arm here at all — it fell into the
            // catch-all `_ => {}` below (which the comment already labels "not
            // generic record/sum", but a NamedTuple genuinely IS one of the value
            // kinds this drain exists to emit). Consequence: the universal
            // registration in `resolved_named_to_c`'s generic-template arm still
            // pushes `(base_name, type_args_c, mangled)` onto `generic_type_worklist`
            // (so a `typedef struct <mangled> <mangled>;` forward-decl DOES appear,
            // from that same call site's caller) but NOTHING ever emitted the
            // `struct <mangled> { ... };` BODY — any `->field` access on the
            // instance hit clang's "incomplete definition of type" the moment the
            // forward-declared-only struct was dereferenced.
            //
            // Representation: `resolved_named_to_c`'s generic-template fallback
            // (`is_value_generic_template` tests ONLY `Record`) already decided
            // EVERY generic NamedTuple instance is heap-pointer ABI (`Nova_<mangled>*`,
            // not the non-generic sibling's `NovaTuple_<name>` by-value form) — this
            // arm keeps that pre-existing decision unchanged (narrow fix, scoped to
            // "fill in the missing body/ctor", not "reclassify value-vs-heap ABI for
            // generic named tuples", which would be a wider mono-model change).
            //
            // Schema is keyed by the SHORT mono name (`short`, `Nova_` prefix
            // stripped) — mirrors the Record arm above, so the checker-channel field
            // lookup (`resolved_type_to_c`'s `R::TypeParam` subst / any consumer
            // keying by short name) finds it.
            TypeDeclKind::NamedTuple(fields) => {
                let mut schema: HashMap<String, String> = HashMap::new();
                let mut nt_field_c_tys: Vec<String> = Vec::with_capacity(fields.len());
                for f in &fields {
                    let ty_c = self.type_ref_to_c(&f.ty).map_err(|e| self.err_no_int_fallback(
                        &format!("mono'd generic named-tuple instance field `{}`", f.name),
                        &e,
                    ))?;
                    if let Some(pointee) = ty_c.strip_suffix('*') {
                        let base = pointee.trim_end_matches(|ch| ch == '*' || ch == ' ').trim();
                        if base.starts_with("Nova_")
                            && !Self::debt_is_runtime_backed_newtype(base.trim_start_matches("Nova_"))
                        {
                            self.line(&format!("typedef struct {0} {0};", base));
                        }
                    }
                    schema.insert(f.name.clone(), ty_c.clone());
                    nt_field_c_tys.push(ty_c);
                }
                self.line(&format!("typedef struct {0} {0};", mangled));
                self.line(&format!("struct {} {{", mangled));
                self.indent += 1;
                for (f, c_ty) in fields.iter().zip(nt_field_c_tys.iter()) {
                    let mf = Self::mangle_field_name(&f.name);
                    self.line(&format!("{} {};", c_ty, mf));
                }
                self.indent -= 1;
                self.line("};");
                self.line("");
                let short = Self::debt_mono_short_name(mangled).to_string();
                self.record_schemas.insert(short.clone(), schema);
                self.value_struct_field_tys.insert(mangled.to_string(), nt_field_c_tys.clone());
                // Constructor: unlike the non-generic `emit_named_tuple_type` path
                // (an inline `((NovaTuple_X){.f=v})` compound literal — no function
                // needed, since a NON-generic type's C-type/size is fixed at compile
                // time and known at every call site), a GENERIC instance's size/
                // layout is only known HERE, per-mono — so a real heap-allocating
                // constructor FUNCTION is emitted, named to match what the call-site
                // fix (`try_infer_named_tuple_mono_args`, `emit_call`'s
                // `ExprKind::Ident` branch) invokes.
                let ctor_name = format!("nova_ctor_{}", short);
                let params: Vec<String> = fields.iter().zip(nt_field_c_tys.iter())
                    .map(|(f, c_ty)| format!("{} {}", c_ty, Self::mangle_field_name(&f.name)))
                    .collect();
                self.line(&format!(
                    "static {}* {}({}) {{",
                    mangled, ctor_name, params.join(", "),
                ));
                self.indent += 1;
                self.line(&format!(
                    "{0}* _nv_self = ({0}*)nova_alloc(sizeof({0}));", mangled,
                ));
                for f in &fields {
                    let mf = Self::mangle_field_name(&f.name);
                    self.line(&format!("_nv_self->{0} = {0};", mf));
                }
                self.line("return _nv_self;");
                self.indent -= 1;
                self.line("}");
                self.line("");
            }
            _ => { /* Protocol/effect/alias — not generic record/sum */ }
        }

        self.current_type_subst = saved_subst;
        Ok(())
    }
}
