//! Emit C layouts and register schemas for records, named tuples and sums.

use super::*;

impl CEmitter {
    /// Plan 124.8 V2 (D226 §«codegen» V2): emit value-record as inline
    /// C struct (value type). Mirror NamedTuple emission pattern with
    /// `NovaValue_<Name>` prefix to distinguish from heap-record path.
    ///
    /// Registers in `record_schemas` (для field access lookup) +
    /// `type_aliases` (для type_ref_to_c returning value type, not pointer).
    /// `is_value_type` уже distinguishes `NovaValue_` prefix.
    pub(super) fn emit_value_record_type(&mut self, name: &str, fields: &[RecordField]) -> Result<(), String> {
        let mut schema = HashMap::new();
        // [реестр 221.1 №139 Round 3 — unified value-type topo-sort] This
        // record's rendered text is no longer appended directly to
        // `value_record_defs_buf` (a FIXED early marker position). Instead it
        // is captured (below, `self.pending_value_nodes.push(...)`) together
        // with its field C-types, and rendered later as part of ONE global
        // topological sort spanning EVERY value-type category (user value-
        // records, generic-instances, both heap and value form) — see
        // `render_unified_value_types` for the full rationale (this is the
        // Round-3 fix for the class of bug rounds 1/2 whack-a-moled: a fixed
        // marker order can satisfy only ONE direction of a dependency that,
        // in the real corpus, goes BOTH ways — a value-record can embed a
        // generic-instance by value (round 1: `Bundle` needs `Wrap[int]`)
        // AND a generic-instance can embed a user value-record by value
        // (round 3: nova-http's Header wrapper needs `HeaderName`/
        // `HeaderValue`) — only a real dependency-respecting sort over the
        // UNION of both categories is correct in general).
        //
        // Round-1/2's `hoist_pending_generic_type_defs` (force-drain +
        // relocate) is now UNNECESSARY and REMOVED: this record's position
        // moves relative to OTHER value-types (generic-instances/tuples)
        // via the unified topo-sort itself, not a manual hoist.
        //
        // The NovaOpt `opt_delta` hoist below, however, is STILL NEEDED —
        // this record renders at the EARLY unified position
        // (`__VALUE_RECORD_DEFS__`, still the earliest safe marker: a PLAIN
        // value-record used elsewhere as an ordinary `Option[T]`/`Result[T,E]`
        // payload — e.g. std prelude's `Utf8Error` — must be available
        // BEFORE `__NOVAOPT_TYPEDEFS__`/`__NOVARES_TYPEDEFS__`, ruling out
        // moving value-records to a later position), which is BEFORE those
        // NORMAL (non-late) NovaOpt/NovaRes markers — so a record whose OWN
        // field is `Option[AnotherValueRecord]` (a plain, non-mono payload —
        // e.g. flagship's `ExtDto.opt_rec Option[ValRec]`) needs that
        // SPECIFIC `NovaOpt_NovaValue_ValRec` wrapper struct complete
        // BEFORE this record's own struct — but it would otherwise only be
        // declared at the later, non-late-payload marker position. (A late
        // VALUE-payload Option/Result whose payload contains "____" — a
        // MONO'd generic value-record — is a DIFFERENT case, already routed
        // by `register_novaopt_decl_forced` to the separate, even-later
        // `__NOVAOPT_VR_TYPEDEFS__`/`__NOVARES_VR_TYPEDEFS__` markers,
        // untouched here.)
        //
        // A by-POINTER field to a mono'd generic struct (`Nova_X____…*`) /
        // value-record / named-tuple still only needs a forward typedef
        // ahead of THIS record's own struct (the pointee's full body may
        // legitimately sort to EITHER side in the unified order) —
        // collected into `fwd_decls`, unchanged.
        let opt_snap = self.novaopt_typedefs_buf.borrow().len();
        let mut fwd_decls = String::new();
        // Plan 172.12 A8: by-value field C-types, for the pre-registered
        // NovaOpt block relocation below.
        let mut field_c_tys: Vec<String> = Vec::new();
        let saved_out = std::mem::take(&mut self.out);
        self.line(&format!("typedef struct NovaValue_{0} NovaValue_{0};", name));
        self.line(&format!("struct NovaValue_{} {{", name));
        self.indent += 1;
        if fields.is_empty() {
            self.line("char _empty_value_record_marker;");
        }
        for f in fields {
            let ty_c = self.type_ref_to_c(&f.ty)?;
            field_c_tys.push(ty_c.clone());
            // By-pointer field to a late-emitted struct → early forward typedef.
            // Restrict to guaranteed struct tags (mono `____`, NovaValue_,
            // NovaTuple_) so we never shadow a non-struct newtype alias typedef.
            if let Some(pointee) = ty_c.strip_suffix('*') {
                let pointee = pointee.trim();
                if self.debt_is_guaranteed_struct_tag(pointee) {
                    let fwd = format!("typedef struct {p} {p};\n", p = pointee);
                    // [Round 3] dedup is now WITHIN this record's own
                    // `fwd_decls` only (was ALSO cross-checked against the
                    // shared `value_record_defs_buf` accumulator — that
                    // buffer no longer accumulates cross-record text, see
                    // fn doc). A duplicate `typedef struct X X;` across
                    // DIFFERENT nodes' captured text is harmless — C11 §6.7
                    // permits identical redeclaration.
                    if !fwd_decls.contains(&fwd) {
                        fwd_decls.push_str(&fwd);
                    }
                }
            }
            schema.insert(f.name.clone(), ty_c.clone());
            let mangled = Self::mangle_field_name(&f.name);
            self.line(&format!("{} {};", ty_c, mangled));
            // Plan 14 Ф.4: fn-typed field sig registry mirror.
            if let Some(TypeRef::Func { params: fp, return_type, .. }) = self.resolve_fn_typeref(&f.ty) {
                let ptys: Vec<String> = fp.iter()
                    .map(|t| self.type_ref_to_c(t).map_err(|e| self.err_no_int_fallback(
                        &format!("value-record `{}` fn-typed field `{}` param", name, f.name),
                        &e,
                    )))
                    .collect::<Result<Vec<_>, _>>()?;
                let rty = match return_type.as_ref() {
                    Some(rt) => self.type_ref_to_c(rt).map_err(|e| self.err_no_int_fallback(
                        &format!("value-record `{}` fn-typed field `{}` return", name, f.name),
                        &e,
                    ))?,
                    None => "nova_unit".to_string(),
                };
                self.record_field_fn_sigs.insert(
                    (name.to_string(), f.name.clone()),
                    (ptys, rty),
                );
            }
        }
        self.indent -= 1;
        self.line("};");
        self.line("");
        // Plan 172.14 Ф.1: запомнить упорядоченные C-типы полей — точный
        // источник C-размера структуры для auto-by-ref классификации.
        // Пустой record эмитит char-маркер (size 1) — фиксируем его же.
        self.value_record_fields.insert(
            format!("NovaValue_{}", name), fields.iter().map(|f| f.name.clone()).collect(),
        );
        self.value_struct_field_tys.insert(
            format!("NovaValue_{}", name),
            if fields.is_empty() {
                vec!["nova_byte".to_string()]
            } else {
                field_c_tys.clone()
            },
        );
        let struct_def = std::mem::replace(&mut self.out, saved_out);
        // Restore the NovaOpt typedefs this record's by-value fields
        // registered (delta since `opt_snap`) into THIS node's own text;
        // truncate the shared buffer back so the later
        // `/*__NOVAOPT_TYPEDEFS__*/` splice does not re-emit them.
        // Registration order (innermost-first) is preserved, so nested
        // `NovaOpt_NovaOpt_…` stays topologically valid.
        let mut opt_delta = {
            let mut buf = self.novaopt_typedefs_buf.borrow_mut();
            let d = buf[opt_snap..].to_string();
            buf.truncate(opt_snap);
            d
        };
        // Plan 172.12 A8 (приёмка, ExtDto-class): the delta only covers Opts
        // registered FIRST during THIS record's field lowering. An Opt that
        // was PRE-registered by an earlier consumer (e.g. a protocol
        // vtable slot lowering the same `Option[[]str]`) is seen-dedup'd →
        // its FULL typedef stays at the later `/*__NOVAOPT_TYPEDEFS__*/`
        // splice, AFTER this struct → "unknown type" on the by-value
        // field. MOVE such a block (typedef line + its `nova_opt_eq_*` fn)
        // from the shared buffer into this node's own text — same
        // reasoning the fresh-registration case already gets, just via an
        // explicit lookup instead of relying on delta-since-snapshot.
        for fty in &field_c_tys {
            if !fty.starts_with("NovaOpt_") || fty.ends_with('*') {
                continue;
            }
            let typedef_needle = format!("typedef struct {} {{", fty);
            if opt_delta.contains(&typedef_needle) {
                continue; // already moved into this node's own text
            }
            let mut buf = self.novaopt_typedefs_buf.borrow_mut();
            let Some(td_start) = buf.find(&typedef_needle) else {
                continue; // runtime-predeclared (array.h) or not registered here
            };
            let td_end = match buf[td_start..].find('\n') {
                Some(rel) => td_start + rel + 1,
                None => buf.len(),
            };
            let typedef_line = buf[td_start..td_end].to_string();
            buf.replace_range(td_start..td_end, "");
            // The eq fn block: from its header line through the first `\n}\n`
            // (all register_novaopt_decl eq bodies are flat — a single return /
            // tag-checks, no nested braces at column 0). ONLY move a
            // DEFINITION (header line ending `{`): for some Opts the buffer
            // holds a mere PROTOTYPE (`…);` — the definition lives in the late
            // [M-172.1-option-eq-record-structural] channel); cutting from a
            // prototype through the next `\n}\n` would swallow innocent
            // neighbouring blocks. A prototype may safely stay at the late
            // splice — eq call-sites live in fn bodies emitted after it.
            let sani = &fty["NovaOpt_".len()..];
            // Plan 209 Ф.1: needle must track the actual emitted storage-class
            // prefix — `top_level_storage_inline()` drops "static inline "
            // under multi-TU (nova_opt_eq_* bodies get promoted to a single
            // external part; see recon-notes.md §4), so a hardcoded needle
            // would silently stop matching and this hoist would no-op.
            let eq_needle = format!("{}nova_bool nova_opt_eq_{}(", self.top_level_storage_inline(), sani);
            let eq_block = if let Some(eq_start) = buf.find(&eq_needle) {
                let header_end = buf[eq_start..].find('\n')
                    .map(|r| eq_start + r)
                    .unwrap_or(buf.len());
                let is_definition = buf[eq_start..header_end].trim_end().ends_with('{');
                if is_definition {
                    let close_rel = buf[eq_start..].find("\n}\n")
                        .map(|r| eq_start + r + "\n}\n".len());
                    match close_rel {
                        Some(eq_end) => {
                            let b = buf[eq_start..eq_end].to_string();
                            buf.replace_range(eq_start..eq_end, "");
                            b
                        }
                        None => String::new(),
                    }
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            drop(buf);
            // Forward-declare the payload's mono struct name (pointer payload
            // `Nova_X____…*` inside the moved typedef) ahead of everything.
            if let Some(open) = typedef_line.find('{') {
                if let Some(val_pos) = typedef_line.find(" value;") {
                    let payload = typedef_line[open + 1..val_pos].trim();
                    if let Some(pointee) = payload.strip_suffix('*') {
                        let pointee = pointee.trim();
                        if pointee.starts_with("Nova") && pointee.contains("____") {
                            let fwd = format!("typedef struct {p} {p};\n", p = pointee);
                            if !fwd_decls.contains(&fwd) {
                                fwd_decls.push_str(&fwd);
                            }
                        }
                    }
                }
            }
            opt_delta.push_str(&typedef_line);
            opt_delta.push_str(&eq_block);
        }
        // [Round 3] Capture (name, field-C-types, rendered text) instead of
        // appending directly — `render_unified_value_types` (called once,
        // at true finalize) topologically sorts EVERY value-type node
        // (this one included) and renders them in dependency order. See the
        // fn-level doc above for why the round-1/2 hoists are gone (the
        // NovaOpt `opt_delta` hoist just above is NOT one of them — it's
        // orthogonal, still needed, see its own doc).
        let mut combined = String::new();
        combined.push_str(&fwd_decls);
        combined.push_str(&opt_delta);
        combined.push_str(&struct_def);
        self.pending_value_nodes.push((
            format!("NovaValue_{}", name), field_c_tys.clone(), combined,
        ));
        // Task 144: claim the def so the finalize-time synthesis for
        // by-value NovaOpt/NovaRes payloads never double-defines it.
        self.value_record_def_emitted.insert(name.to_string());
        self.record_schemas.insert(name.to_string(), schema);
        // Value-type alias: Named{Vec3} → "NovaValue_Vec3" (no pointer).
        self.type_aliases.insert(name.to_string(), format!("NovaValue_{}", name));
        // Mark as value-record for emit_record_lit detection.
        self.value_record_names.insert(name.to_string());
        Ok(())
    }


    pub(super) fn emit_record_type(&mut self, name: &str, fields: &[RecordField]) -> Result<(), String> {
        let mut schema = HashMap::new();
        // [M-option-self-recursive-record-mono]: mark this record concrete WHILE
        // its OWN fields are lowered — mirrors `being_defined_sum_types` in
        // `emit_sum_type` — so a self-referential field (`next Option[Self]`) is
        // recognised as the concrete `Nova_<Name>*` heap type instead of an
        // unresolved generic-param stub (`rt_named_is_stub` consults this).
        // MUST be set before ANY `type_ref_to_c` call on this record's own
        // fields — including the forward-decl pre-pass right below, which
        // calls it too (a self-referential `Option[Self]` field's structural-
        // eq registration side effect must see this guard on its FIRST call,
        // or the deferral fix in `register_novaopt_decl` never engages).
        self.being_defined_record_types.insert(name.to_string());
        // [реестр 221.1 №139 Round 3 — NOT unified, deliberately] Unlike
        // `emit_value_record_type`/Record-kind generic-instances, a HEAP
        // record's text stays a DIRECT `self.out` write at the CURRENT
        // type-decl-loop position (unchanged from before rounds 1/2 ever
        // touched this file). It doesn't need to join the unified topo-sort
        // (`render_unified_value_types`, spliced at the EARLY
        // `__VALUE_RECORD_DEFS__` marker): a heap record's direct `self.out`
        // position is ALREADY, structurally, AFTER the ENTIRE `emit_preamble`
        // marker skeleton (every early marker's TEXT is written during the
        // `emit_preamble()` call, which returns before the type-decl loop —
        // the loop that calls this fn — even starts), so it is already safe
        // to depend on ANYTHING the unified section (or NovaOpt/NovaRes/
        // tuple/fixarr) provides — no repositioning ever required. This was
        // tried in an earlier pass of this same window (capturing heap
        // records into `pending_value_nodes` too, moving them EARLY to
        // position 6) and caused a NEW regression: a heap record's OWN
        // ordinary `Option[T]`/`Result[T,E]` field (e.g. `Nova_FmtCtx.align
        // Option[Align]` in std prelude) relies on the NORMAL, non-late
        // NovaOpt/NovaRes splice already being available BEFORE it — which
        // is true at heap records' ORIGINAL late position, but was made
        // FALSE by force-moving them to the early unified section. Nothing
        // in the unified section ever needs a heap record complete (heap
        // types are NEVER embedded by value anywhere, only via `Nova_X*`),
        // so leaving heap records at their original, later position loses
        // no coverage.
        // [M-toml-sum-variant-mono-field-hoist] (Plan 186, recursive-mono):
        // mirror of the SAME pre-pass in `emit_sum_type` (see its doc) — a
        // plain record field whose C type is a pointer to a MONO'D GENERIC
        // instance (e.g. `TomlParser { mut root HashMap[str, TomlValue] }`)
        // needs a forward `typedef struct X X;` BEFORE this record's own
        // `struct Nova_{name} {` opens. A C typedef statement cannot appear
        // inside another struct's braces, so this must run as its own pass
        // before the struct is opened below.
        {
            let mut fwd_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            for f in fields {
                if let Ok(tc) = self.type_ref_to_c(&f.ty) {
                    if let Some(base) = tc.strip_suffix('*') {
                        let base = base.trim_end_matches('*').trim();
                        // [M-atomicint-record-field-typedef-collision] fix
                        // (2026-07-11): a runtime-backed sync-primitive field
                        // (`Mutex`/`Atomic*`/…, D415 §2) already has its real
                        // typedef hand-written + `#include`d from
                        // `nova_rt/sync_*.h` (a DIFFERENT underlying shape —
                        // often an anonymous-struct typedef, not `struct
                        // Nova_<X>`). Forward-declaring `typedef struct
                        // Nova_<X> Nova_<X>;` here collides with it
                        // ("typedef redefinition with different types").
                        // Skip the pre-pass entirely for these names — the
                        // runtime header's complete typedef is already
                        // visible by the time this record's fields reference
                        // it (no forward-decl needed at all).
                        let Some(bare) = base.strip_prefix("Nova_") else { continue };
                        if !Self::debt_is_runtime_backed_newtype(bare)
                            && !RUNTIME_CHANNEL_TYPES.contains(&bare)
                            && fwd_seen.insert(base.to_string())
                        {
                            self.line(&format!("typedef struct {0} {0};", base));
                        }
                    }
                }
            }
        }
        self.line(&format!("typedef struct Nova_{0} Nova_{0};", name));
        self.line(&format!("struct Nova_{} {{", name));
        self.indent += 1;
        // Plan 82 followup: пустой record (`type Marker { }`) — C
        // стандарт требует хотя бы одного именованного члена; GCC/Clang
        // допускают пустой struct как extension, MSVC отвергает (C2016).
        // Эмитим dummy-field для нулевых fields — паритет с empty-sum
        // (`char _dummy;` в union, см. emit_sum_type).
        if fields.is_empty() {
            self.line("char _empty_record_marker;");
        }
        for f in fields {
            let ty_c = self.type_ref_to_c(&f.ty)?;
            schema.insert(f.name.clone(), ty_c.clone());
            // Mangle если коллизия с C reserved keyword.
            let mangled = Self::mangle_field_name(&f.name);
            self.line(&format!("{} {};", ty_c, mangled));
            // Plan 14 Ф.4: записываем fn-typed поля в реестр sig'ов
            // record-полей. Использует Member-call routing для эмита
            // closure-call (`obj.f(x)` → NOVA_CLOS_CALL_*).
            if let Some(TypeRef::Func { params: fp, return_type, .. }) = self.resolve_fn_typeref(&f.ty) {
                // Plan 70 PhaseA2.3: strict — record fn-typed field sig.
                let ptys: Vec<String> = fp.iter()
                    .map(|t| self.type_ref_to_c(t).map_err(|e| self.err_no_int_fallback(
                        &format!("record `{}` fn-typed field `{}` param", name, f.name),
                        &e,
                    )))
                    .collect::<Result<Vec<_>, _>>()?;
                let rty = match return_type.as_ref() {
                    Some(rt) => self.type_ref_to_c(rt).map_err(|e| self.err_no_int_fallback(
                        &format!("record `{}` fn-typed field `{}` return", name, f.name),
                        &e,
                    ))?,
                    None => "nova_unit".to_string(),
                };
                self.record_field_fn_sigs.insert(
                    (name.to_string(), f.name.clone()),
                    (ptys, rty),
                );
            }
        }
        // [M-option-self-recursive-record-mono]: fields lowered — the type is
        // about to be registered for real; drop the mid-emission concreteness
        // guard (mirrors `emit_sum_type`'s `being_defined_sum_types.remove`).
        self.being_defined_record_types.remove(name);
        // Plan 173 Ф.5 (#8, D188 R2): hidden runtime exactly-once counter for
        // heap records with a USER `consume @cleanup` method. Zero-initialized
        // by the nova_alloc contract (alloc.c: "MUST return zeroed memory");
        // checked+incremented by the `Nova_<T>_consume_cleanup` prologue.
        // Trailing field — designated initializers leave it 0; not part of
        // the Nova-visible record schema.
        if self.consume_cleanup_types.contains(name) {
            self.line("int _consume_ccount; /* Plan 173 Ф.5 D188 R2 exactly-once */");
            self.consume_ccount_structs.insert(name.to_string());
        }
        self.indent -= 1;
        self.line("};");
        self.line("");
        self.record_schemas.insert(name.to_string(), schema);
        // [M-172.1-option-eq-record-structural]: stable field order for the
        // structural eq recursion (record_schemas is an unordered HashMap).
        self.record_field_order.insert(
            name.to_string(),
            fields.iter().map(|f| f.name.clone()).collect(),
        );
        Ok(())
    }

    /// Plan 120 (D215): emit a named-tuple type as a value-type C struct.
    /// `type Point(x f64, y f64)` → `typedef struct NovaTuple_Point { double x; double y; } NovaTuple_Point;`
    /// Registered in `type_aliases` so `type_ref_to_c(Named{Point})` returns `NovaTuple_Point` (no pointer).
    ///
    /// [реестр 221.1 №139 Round 4] Captured into `pending_value_nodes` — see
    /// `render_unified_value_types` doc. Round 2 audited this category and
    /// found it safe UN-touched ("ordinary `Item::Type` declaration in the
    /// type-decl loop, not a deferred category") — TRUE at the time
    /// (`__VALUE_RECORD_DEFS__` sat at its OLD early position and named
    /// tuples render directly, in-loop, at essentially the SAME early
    /// position — no ordering gap existed between the two). Round 3 then
    /// moved the unified section to become the FIRST thing in the type-decl
    /// loop's output — meaning anything captured into it now renders
    /// BEFORE named tuples, which still render at their OLD in-loop
    /// position. Integrator's mega-CU caught the resulting gap directly
    /// (`a_q3_println_debug_record`: a value node needing `NovaTuple_
    /// D414pfPair`/`NovaTuple_Vec36` by value, now positioned ahead of
    /// them). Folding named tuples into the SAME graph — instead of
    /// special-casing their position again — is what actually closes this:
    /// whichever of {named tuple, value-record, generic-instance, mono
    /// tuple/fixarr} needs another BY VALUE, Kahn's sort now sees it
    /// regardless of which category either side belongs to.
    pub(super) fn emit_named_tuple_type(&mut self, name: &str, fields: &[NamedTupleField]) -> Result<(), String> {
        // [реестр 221.1 №139 Round 4] `opt_snap` mirrors
        // `emit_value_record_type`'s per-node NovaOpt cut-and-move — a
        // named tuple's OWN `Option[T]`/`Result[T,E]` field needs that
        // specific wrapper struct available before THIS node too, now that
        // named tuples share the early unified position. (A global
        // "NovaOpt/NovaRes as graph nodes" version was tried and reverted
        // this same round — see the note on the `opt_snap` declaration in
        // `drain_generic_type_worklist` for why.)
        let opt_snap = self.novaopt_typedefs_buf.borrow().len();
        let mut fwd_decls = String::new();
        let mut nt_field_c_tys: Vec<String> = Vec::new();
        let saved_out = std::mem::take(&mut self.out);
        self.line(&format!("typedef struct NovaTuple_{0} NovaTuple_{0};", name));
        self.line(&format!("struct NovaTuple_{} {{", name));
        self.indent += 1;
        let mut schema = HashMap::new();
        for f in fields {
            let ty_c = self.type_ref_to_c(&f.ty)?;
            // By-pointer field to a late-emitted struct → forward typedef
            // into THIS node's own text (mirrors `emit_value_record_type`'s
            // `fwd_decls` — named tuples never had this before because they
            // always rendered in-place, ahead of anything the unified graph
            // now might sort them against).
            if let Some(pointee) = ty_c.strip_suffix('*') {
                let pointee = pointee.trim();
                if self.debt_is_guaranteed_struct_tag(pointee) {
                    let fwd = format!("typedef struct {p} {p};\n", p = pointee);
                    if !fwd_decls.contains(&fwd) {
                        fwd_decls.push_str(&fwd);
                    }
                }
            }
            schema.insert(f.name.clone(), ty_c.clone());
            nt_field_c_tys.push(ty_c.clone());
            let mangled = Self::mangle_field_name(&f.name);
            self.line(&format!("{} {};", ty_c, mangled));
        }
        self.indent -= 1;
        self.line("};");
        self.line("");
        let struct_def = std::mem::replace(&mut self.out, saved_out);
        // Same NovaOpt cut-and-move as `emit_value_record_type` — a named
        // tuple's OWN `Option[T]`/`Result[T,E]` field needs that specific
        // wrapper struct available before THIS node too, now that named
        // tuples share the early unified position.
        let mut opt_delta = {
            let mut buf = self.novaopt_typedefs_buf.borrow_mut();
            let d = buf[opt_snap..].to_string();
            buf.truncate(opt_snap);
            d
        };
        for fty in &nt_field_c_tys {
            if !fty.starts_with("NovaOpt_") || fty.ends_with('*') {
                continue;
            }
            let typedef_needle = format!("typedef struct {} {{", fty);
            if opt_delta.contains(&typedef_needle) {
                continue;
            }
            let mut buf = self.novaopt_typedefs_buf.borrow_mut();
            let Some(td_start) = buf.find(&typedef_needle) else { continue; };
            let td_end = match buf[td_start..].find('\n') {
                Some(rel) => td_start + rel + 1,
                None => buf.len(),
            };
            let typedef_line = buf[td_start..td_end].to_string();
            buf.replace_range(td_start..td_end, "");
            let sani = &fty["NovaOpt_".len()..];
            let eq_needle = format!("{}nova_bool nova_opt_eq_{}(", self.top_level_storage_inline(), sani);
            let eq_block = if let Some(eq_start) = buf.find(&eq_needle) {
                let header_end = buf[eq_start..].find('\n')
                    .map(|r| eq_start + r)
                    .unwrap_or(buf.len());
                let is_definition = buf[eq_start..header_end].trim_end().ends_with('{');
                if is_definition {
                    let close_rel = buf[eq_start..].find("\n}\n")
                        .map(|r| eq_start + r + "\n}\n".len());
                    match close_rel {
                        Some(eq_end) => {
                            let b = buf[eq_start..eq_end].to_string();
                            buf.replace_range(eq_start..eq_end, "");
                            b
                        }
                        None => String::new(),
                    }
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            drop(buf);
            opt_delta.push_str(&typedef_line);
            opt_delta.push_str(&eq_block);
        }
        let mut combined = String::new();
        combined.push_str(&fwd_decls);
        combined.push_str(&opt_delta);
        combined.push_str(&struct_def);
        self.pending_value_nodes.push((
            format!("NovaTuple_{}", name), nt_field_c_tys.clone(), combined,
        ));
        self.record_schemas.insert(name.to_string(), schema);
        // Plan 172.14 Ф.1: упорядоченные C-типы полей для C-размера (см.
        // симметричный захват в emit_value_record_type).
        self.value_struct_field_tys
            .insert(format!("NovaTuple_{}", name), nt_field_c_tys);
        // D215 amend: register field defaults for constructor call emission.
        let field_defaults: Vec<(String, Option<crate::ast::Expr>)> = fields.iter()
            .map(|f| (f.name.clone(), f.default.clone()))
            .collect();
        self.named_tuple_field_defaults.insert(name.to_string(), field_defaults);
        // Value type: Named{Point} → "NovaTuple_Point" (no pointer, like type alias).
        self.type_aliases.insert(name.to_string(), format!("NovaTuple_{}", name));
        Ok(())
    }


    pub(super) fn emit_sum_type(&mut self, name: &str, variants: &[SumVariant]) -> Result<(), String> {
        // Plan 72 P1-B: empty sum type (0 variants) — bottom / uninhabited type.
        // `type RuntimeNoneError` etc. (empty sum). C does not support empty
        // enums, so emit as `typedef int64_t Nova_X;` (ABI placeholder).
        // No constructors emitted — the type is uninhabited by definition.
        if variants.is_empty() {
            self.line(&format!("typedef int64_t Nova_{};", name));
            self.line("");
            // Register empty schema so type-ref lookups don't fall to void*.
            self.sum_schemas.insert(name.to_string(), HashMap::new());
            return Ok(());
        }
        // Plan 172.14 F.2 atom A4 (codegen/emit_c/sum_placement.rs).
        if self.emit_value_sum_type(name, variants)? { return Ok(()); }

        // Tag enum
        self.line("typedef enum {");
        self.indent += 1;
        for v in variants {
            // №296: thread explicit discriminant (`= N`) into the C tag
            // enum; C auto-increments from the previous listed value for
            // entries with no `= N`, matching spec 02-types.md rule 2.
            match v.discriminant {
                Some(d) => self.line(&format!("NOVA_TAG_{}_{} = {},", name, v.name, d)),
                None => self.line(&format!("NOVA_TAG_{}_{},", name, v.name)),
            }
        }
        self.indent -= 1;
        self.line(&format!("}} Nova_{}_Tag;", name));

        // Collect schema while building union
        let mut sum_schema: HashMap<String, Vec<String>> = HashMap::new();

        // [M-172.1-self-ref-slice-variant-erasure]: mark this type concrete WHILE its
        // variant payload fields are lowered, so a self-referential `[]Self` slice
        // element (`type T | Node([]T)`) resolves to `Nova_Vec____Nova_T_p*` instead
        // of the erased `Nova_Vec____nova_int*` (`debt_is_generic_stub_c` consults
        // this). MUST be set before ANY `type_ref_to_c` call on this sum's own
        // variant fields — including the forward-decl pre-pass right below.
        self.being_defined_sum_types.insert(name.to_string());
        // [M-toml-sum-variant-mono-field-hoist] (Plan 186, recursive-mono):
        // pre-emit forward `typedef struct X X;` decls for any Tuple/Record
        // variant payload field whose C type is a pointer to a MONO'D GENERIC
        // instance (e.g. `TomlTable(HashMap[str, TomlValue])` — the field's
        // `Nova_HashMap____nova_str__Nova_TomlValue_p*` typedef is only
        // emitted later, when `drain_generic_type_worklist` runs — long
        // after this plain (non-generic) sum type's OWN struct body, which
        // references it as a pointer field right here). A pointer field only
        // needs the type NAME declared, not the full struct body, so a
        // forward-decl emitted BEFORE this struct opens is sufficient — but
        // it must be emitted before `struct Nova_{name} {` starts (a C
        // typedef statement cannot appear inside another struct's braces),
        // hence this dedicated pre-pass over ALL variants (mirrors the
        // analogous pre-pass `emit_generic_type_instance`'s Record arm
        // already does for its OWN fields, one level up the generic-instance
        // stack — this closes the SAME gap for a plain sum's fields).
        {
            let mut fwd_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            for v in variants {
                let field_tys: Vec<&crate::ast::TypeRef> = match &v.kind {
                    SumVariantKind::Unit => Vec::new(),
                    SumVariantKind::Tuple(types) => types.iter().collect(),
                    SumVariantKind::Record(fields) => fields.iter().map(|f| &f.ty).collect(),
                };
                for ty in field_tys {
                    if let Ok(tc) = self.type_ref_to_c(ty) {
                        if let Some(base) = tc.strip_suffix('*') {
                            let base = base.trim_end_matches('*').trim();
                            // [M-atomicint-record-field-typedef-collision]
                            // fix (2026-07-11) — same guard as
                            // `emit_record_type`'s pre-pass: runtime-backed
                            // sync primitives already have a complete
                            // `#include`d typedef, forward-declaring here
                            // collides with it.
                            // Реестр 221.1 №761 (2026-09-18): ФОРВАРД ЭМИТИТСЯ
                            // ТОЛЬКО ТОМУ, ЧТО ДЕЙСТВИТЕЛЬНО STRUCT. Прежнее
                            // условие спрашивало СПИСОК ИМЁН
                            // (`debt_is_runtime_backed_newtype` — 20 имён
                            // рантайма), и всякий ПОЛЬЗОВАТЕЛЬСКИЙ newtype в
                            // payload варианта получал `typedef struct Nova_X
                            // Nova_X;` поверх своего же `typedef nova_int
                            // Nova_X` — «typedef redefinition with different
                            // types», отказ clang при зелёном чекере.
                            //
                            // ПОРЯДОК ОБЪЯВЛЕНИЯ РЕШАЛ, СОБЕРЁТСЯ ЛИ ПРОГРАММА:
                            // сумма ВЫШЕ newtype — отказ, ниже — успех; и Карина
                            // платила за это тем, что три типа стоят не там, где
                            // им место по смыслу, а в файле, эмитящемся раньше.
                            //
                            // СПИСОК ИМЁН БЫЛ ВЕРНЫМ ОТВЕТОМ НА УЖЕ́ ВОПРОС:
                            // он защищал рантаймовые типы, чей typedef приезжает
                            // заголовком. Но вопрос здесь другой — «нужна ли
                            // forward-декларация СТРУКТУРЫ», — и ответ на него
                            // даёт не имя, а вид типа. Запись и сумма свои тела
                            // эмитят позже, им форвард нужен; всё остальное под
                            // этим именем структурой не является вовсе, и
                            // объявлять его структурой — ошибка независимо от
                            // того, знаком ли нам этот тип.
                            let bare = base.trim_start_matches("Nova_");
                            let is_struct_shaped = self.record_schemas.contains_key(bare)
                                || self.sum_schemas.contains_key(bare)
                                || self.is_generic(bare);
                            if base.starts_with("Nova_")
                                && is_struct_shaped
                                && !Self::debt_is_runtime_backed_newtype(bare)
                                && !RUNTIME_CHANNEL_TYPES.contains(&bare)
                                && fwd_seen.insert(base.to_string())
                            {
                                self.line(&format!("typedef struct {0} {0};", base));
                            }
                        }
                    }
                }
            }
        }

        // Union payload
        self.line(&format!("typedef struct Nova_{0} Nova_{0};", name));
        self.line(&format!("struct Nova_{} {{", name));
        self.indent += 1;
        self.line(&format!("Nova_{}_Tag tag;", name));
        self.line("union {");
        self.indent += 1;
        // Check if any variant has payload — MSVC requires at least one member
        let has_payload = variants.iter().any(|v| !matches!(v.kind, SumVariantKind::Unit));
        if !has_payload {
            self.line("char _dummy;");
        }
        for v in variants {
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
                    let mut field_names_ordered: Vec<String> = Vec::new();
                    self.line("struct {");
                    self.indent += 1;
                    for f in fields {
                        let tc = self.type_ref_to_c(&f.ty)?;
                        field_types.push(tc.clone());
                        field_names_ordered.push(f.name.clone());
                        // Mangle если коллизия с C-keyword.
                        let mfn = Self::mangle_field_name(&f.name);
                        self.line(&format!("{} {};", tc, mfn));
                        let key = format!("{}::{}::{}", name, v.name, f.name);
                        self.record_variant_field_types.insert(key, tc);
                    }
                    let order_key = format!("{}::{}", name, v.name);
                    self.record_variant_field_order.insert(order_key, field_names_ordered);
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
        // [M-172.1-self-ref-slice-variant-erasure]: payload fields lowered — the type
        // is about to be registered; drop the mid-emission concreteness guard.
        self.being_defined_sum_types.remove(name);

        // Constructor functions: Nova_Shape* nova_make_Shape_Circle(nova_f64 _0) { ... }
        for v in variants {
            let field_types = sum_schema.get(&v.name).cloned().unwrap_or_default();
            let params: String = field_types.iter().enumerate()
                .map(|(i, t)| format!("{} _{}", t, i))
                .collect::<Vec<_>>()
                .join(", ");
            let params_str = if params.is_empty() { "void".to_string() } else { params };
            self.line(&format!(
                "{storage}Nova_{name}* nova_make_{name}_{var}({params}) {{",
                storage = self.top_level_storage(), name = name, var = v.name, params = params_str
            ));
            self.indent += 1;
            self.line(&format!(
                "Nova_{name}* _r = (Nova_{name}*)nova_alloc(sizeof(Nova_{name}));",
                name = name
            ));
            self.line(&format!("_r->tag = NOVA_TAG_{name}_{var};",
                name = name, var = v.name));
            match &v.kind {
                SumVariantKind::Unit => {}
                SumVariantKind::Tuple(_) => {
                    for (i, _) in field_types.iter().enumerate() {
                        self.line(&format!("_r->payload.{var}._{i} = _{i};",
                            var = Self::mangle_field_name(&v.name), i = i));
                    }
                }
                SumVariantKind::Record(fields) => {
                    // Named fields — assign by field name, not positional index.
                    // Mangle field if collides with C-keyword.
                    for (i, f) in fields.iter().enumerate() {
                        let mfn = Self::mangle_field_name(&f.name);
                        self.line(&format!("_r->payload.{var}.{fname} = _{i};",
                            var = Self::mangle_field_name(&v.name), fname = mfn, i = i));
                    }
                }
            }
            self.line("return _r;");
            self.indent -= 1;
            self.line("}");
            self.line("");
        }

        // Plan 62.A.bis Ф.2.1: mirror legacy insert в registry.
        // emit_sum_type — heap-pointer ABI (PointerErrorLike).
        let variant_order: Vec<String> = variants.iter()
            .map(|v| v.name.clone()).collect();
        let c_name = format!("Nova_{}", name);
        self.sum_schema_registry.register_user_sum(
            name,
            &sum_schema,
            &c_name,
            super::super::sum_schema_registry::SumAbi::PointerErrorLike,
            &variant_order,
        );
        self.sum_schemas.insert(name.to_string(), sum_schema);
        Ok(())
    }
}
