//! Registry 221.1 №1915: the C type of a GENERIC protocol value (`Slot[int]`).
//! One rule for every reader — the declared-signature path, the mono
//! substitution, the checker channel (`node_substs`) and the callback adapter:
//! a generic protocol whose every argument is concrete is its box
//! `NovaBox_<proto>_<args>` (the name `emit_protocol_box_typedef` gives it);
//! with an argument that is not concrete it stays the erased `void*`, as
//! before. A non-generic protocol was always `NovaBox_<proto>`.
//!
//! Before: only a declared signature got the box (`protocol_box_return_type_info`)
//! while the general lowering erased the same type to `void*`. Two
//! instantiations of one protocol then shared one C type, an explicit
//! `pick[Small[int]]` left its parameter unbound, and the channel and the
//! legacy engine disagreed on one call (SHADOW mismatch).
use super::CEmitter;
use crate::ast::{FnDecl, TypeRef};
use std::collections::{HashMap, HashSet};
use crate::types::ResolvedType;

impl CEmitter {
    /// Plan 72 P3-B: if `ty` is a protocol type — generic instantiation (e.g.
    /// `Iter[int]`) OR a plain non-generic protocol (e.g. `Greeter`) — return
    /// `(proto_name, [concrete C type args])` (empty Vec for non-generic).
    /// Used for both protocol return types and protocol parameter types —
    /// they lower to the `NovaBox_*` fat pointer. Returns `None` for
    /// non-protocol types.
    ///
    /// [M-protocol-box-callarg-vtable-incomplete] (Plan 221 A-B4): before this
    /// fix, a non-empty `generics` check gated this whole fn — a NAMED
    /// non-generic protocol type (`fn f(g Greeter)`, no `[T]`) returned `None`
    /// here, so it was invisible to BOTH the call-argument pre-box hook
    /// (`emit_call`'s `fn_protocol_params` lookup) and the return-value
    /// pre-box hook (`wrap_protocol_return`'s `protocol_box_return_type_info`)
    /// — `type_ref_to_c` (the DECLARED-type lowering, used for the fn
    /// signature itself) already lowers a non-generic protocol to
    /// `NovaBox_<Name>` unconditionally (no gate), so the signature demanded
    /// a box while call/return sites kept passing/returning the bare
    /// concrete pointer — CC-FAIL (`passing/returning 'Nova_X *' … incompatible
    /// … 'NovaBox_<Proto>'`). Non-generic protocols were already known-boxable
    /// elsewhere (`emit_protocol_vtable_companion`'s own comment: "non-generic
    /// protocols → empty type_args OK"; `emit_protocol_box_typedef` already
    /// handles empty `type_args` for the pre-non-generic-protocol-typedef
    /// pass) — this fn simply never surfaced that case to its callers.
    pub(super) fn protocol_type_args(&self, ty: &TypeRef) -> Option<(String, Vec<String>)> {
        // The readonly view changes access, not the protocol box ABI.
        let ty = ty.strip_readonly();
        let proto_name = self.extract_protocol_type_name(ty)?;
        let TypeRef::Named { generics, .. } = ty else { return None; };
        if generics.is_empty() { return Some((proto_name, Vec::new())); }
        let type_args: Vec<String> = generics.iter()
            .filter_map(|g| self.type_ref_to_c(g).ok())
            .collect();
        if type_args.len() != generics.len() { return None; }
        Some((proto_name, type_args))
    }

    /// Plan 72 P3-B return: if `f`'s declared return type is a generic protocol
    /// (e.g. `-> Iter[int]`), return `(proto_name, [concrete C type args])`.
    pub(super) fn protocol_box_return_type_info(&self, f: &FnDecl) -> Option<(String, Vec<String>)> {
        self.protocol_type_args(f.return_type.as_ref()?)
    }

    /// Plan 72 P3-B: if `ty` is a generic protocol, return
    /// `(box_c_type, proto_name, type_args)` where `box_c_type` is the
    /// `NovaBox_<proto>_<args>` fat-pointer type name. Pure string derivation
    /// (`&self`) — the typedef itself is emitted by `emit_protocol_box_typedef`.
    pub(super) fn protocol_box_c_type_for(&self, ty: &TypeRef) -> Option<(String, String, Vec<String>)> {
        let (proto, type_args) = self.protocol_type_args(ty)?;
        // Mirror `emit_protocol_box_typedef`'s / `type_ref_to_c`'s non-generic
        // mangling: no args-suffix (and no trailing `_`) when `type_args` is
        // empty — a NAMED non-generic protocol's C type is bare `NovaBox_<Proto>`.
        let box_ty = if type_args.is_empty() {
            format!("NovaBox_{}", proto)
        } else {
            let args_mangled: String = type_args.iter()
                .map(|t| Self::sanitize_c_for_ident(t))
                .collect::<Vec<_>>()
                .join("_");
            format!("NovaBox_{}_{}", proto, args_mangled)
        };
        Some((box_ty, proto, type_args))
    }

    /// Plan 72 P3-B: emit the vtable struct typedef and the `NovaBox_*`
    /// fat-pointer typedef for `(proto_name, type_args)`. Concrete-type
    /// independent, so it is safe to call from forward-decl emission (where the
    /// implementing type is not yet known). Emitted into `generic_type_defs_buf`,
    /// which is spliced before *both* function forward declarations and bodies.
    /// Idempotent — returns the `NovaBox_*` C type name on success.
    pub(super) fn emit_protocol_box_typedef(
        &mut self,
        proto_name: &str,
        type_args: &[String],
    ) -> Option<String> {
        // Plan 97.1 Ф.3 (D142): skip protocols, vtable struct которых
        // уже определён в `nova_rt/vtables.h` (`Hash`, `Compare`).
        // D237: Hashable→Hash, Comparable→Compare.
        // Эмиссия typedef'а второй раз → C redefinition.
        // Эти protocol'ы ВСЁ РАВНО получают NovaBox_<X> typedef (одно
        // определение в generic_type_defs_buf — runtime даёт только
        // NovaVtable_<X>, не NovaBox).
        const RT_VTABLE_PROTOCOLS: &[&str] = &["Hash", "Compare", "Display"];
        let rt_has_vtable = type_args.is_empty()
            && RT_VTABLE_PROTOCOLS.contains(&proto_name);

        // Plan 97.1 Ф.1 (D142): non-generic protocols (`type Locker protocol
        // { ... }` без [T]) теперь тоже эмитят vtable + box. Это нужно для
        // protocol-литерала (`protocol Locker { lock() => ... }`) и для
        // унифицированного dispatch'а на protocol-typed value.
        // Mangling без args-суффикса для non-generic.
        let args_mangled: String = if type_args.is_empty() {
            String::new()
        } else {
            type_args.iter()
                .map(|t| Self::sanitize_c_for_ident(t))
                .collect::<Vec<_>>()
                .join("_")
        };
        let suffix = if args_mangled.is_empty() {
            String::new()
        } else {
            format!("_{}", args_mangled)
        };
        let vtable_struct = format!("NovaVtable_{}{}", proto_name, suffix);
        let box_c_type = format!("NovaBox_{}{}", proto_name, suffix);
        // Need the protocol method registry to lay out the vtable struct.
        let (type_params, methods) = self.protocol_method_registry.get(proto_name)?.clone();
        if self.emitted_vtable_types.contains(&vtable_struct) {
            return Some(box_c_type);
        }
        self.emitted_vtable_types.insert(vtable_struct.clone());
        // Substitute protocol type-params → concrete C types while lowering
        // method return / param types.
        let subst: HashMap<String, String> = type_params.iter()
            .zip(type_args.iter())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let old_subst = std::mem::replace(
            &mut self.current_type_subst,
            Self::subst_map_from_c_pairs(subst),
        );
        // Plan 97.1 Ф.4 (D142): pre-compute param C types per method (для
        // overload-mangling, analog emit_effect_type). Если protocol имеет
        // overloaded methods (e.g. `get(key str)` + `get(key int)` —
        // Plan 33.3), field-name'ы должны быть mangled с param-type-suffix,
        // иначе C `duplicate member 'get'`.
        // Plan 91.8a.2 followup 2026-05-29: Self-typed params lower to `void*`
        // в vtable struct (same lowering used by thunk emission below).
        // [fix M-user-type-name-collides-with-stdlib-type-in-c-symbol, реестр
        // 221.1 №154]: lower the protocol's OWN method param/return types under
        // ITS declaring file — see `protocol_decl_file` doc above. GATED
        // (byte-identical for a CU without a collision — mirrors the existing
        // `any_type_file_collision()`-gated save/restore idiom used by
        // `emit_monomorphized_method_scoped_inner` and the type-decl loop).
        let saved_emit_file_id_proto = self.current_emit_file_id;
        if self.any_type_file_collision() {
            if let Some(&fid) = self.protocol_decl_file.get(proto_name) {
                self.current_emit_file_id = Some(fid);
            }
        }
        // D515: keep the complete registry for static method lookup. Only
        // the object-safe slots enter the box and its companion thunks.
        let methods: Vec<_> = methods.iter().filter(|m|
            m.return_type.as_ref().and_then(TypeRef::gen_result_bound).is_none()
        ).collect();
        let method_param_c: Vec<(String, Vec<String>)> = methods.iter().map(|m| {
            let pts: Vec<String> = m.params.iter()
                .filter_map(|p| {
                    if matches!(&p.ty, TypeRef::Named { path, .. }
                        if path.len() == 1 && path[0] == "Self")
                    {
                        Some("void*".to_string())
                    } else {
                        self.type_ref_to_c(&p.ty).ok()
                    }
                })
                .collect();
            (m.name.clone(), pts)
        }).collect();
        let all_method_pairs: Vec<(&str, &[String])> = method_param_c.iter()
            .map(|(n, p)| (n.as_str(), p.as_slice()))
            .collect();
        let mut fields = String::new();
        // D515 can leave no dynamic slots. Standard C requires a member.
        if methods.is_empty() {
            fields.push_str("    char _dummy;\n");
        }
        // [M-176-generic-wrapper-mono-inference] / [M-180-valuerecord-err-protocol-method-mono]:
        // a protocol method returning `Result[T, <value-record E>]` lowers its
        // return C-type to the CONCRETE `NovaRes_<ok>_NovaValue_<E>*` (unlike a heap
        // error, which `type_ref_to_c` erases to the runtime-provided
        // `NovaRes_nova_int_nova_str`). The vtable struct is spliced into an EARLY
        // buffer (`user_type_fwd_decls` for non-generic, `generic_type_defs_buf` for
        // generic) — BEFORE the `__NOVARES_TYPEDEFS__` marker where that mono's
        // typedef lands — so the concrete name is otherwise "unknown type name" at
        // the vtable (CC-FAIL). A pointer field only needs the struct TAG declared,
        // so forward `typedef struct NovaRes_<n> NovaRes_<n>;` into the SAME early
        // buffer, ahead of the struct; the full body is still emitted (once) by
        // `register_novares_decl` at its phase-correct splice (C11 6.7/3: redundant
        // typedef to the same type). §0 phase-correctness (declare before reference).
        let mut novares_fwds = String::new();
        let mut novares_fwds_seen: HashSet<String> = HashSet::new();
        for (m, (_, param_c_types)) in methods.iter().zip(method_param_c.iter()) {
            let ret_c = m.return_type.as_ref()
                .and_then(|rt| self.type_ref_to_c(rt).ok())
                .unwrap_or_else(|| "nova_unit".to_string());
            for c in std::iter::once(&ret_c).chain(param_c_types.iter()) {
                if let Some(n) = c.strip_prefix("NovaRes_").and_then(|s| s.strip_suffix('*')) {
                    // `NovaRes_nova_int_nova_str` lives in nova_rt/array.h — never re-declare.
                    if n == "nova_int_nova_str" { continue; }
                    if novares_fwds_seen.insert(n.to_string()) {
                        novares_fwds.push_str(&format!(
                            "typedef struct NovaRes_{n} NovaRes_{n};\n", n = n));
                    }
                }
                // Plan 172.12 A8 fix: a generic-mono POINTER slot (`Nova_<Base>____<args>*`
                // — e.g. `[]u8` → `Nova_Vec____nova_byte*`) needs its typedef name
                // declared BEFORE this vtable struct. `type_ref_to_c` registers the
                // instance on the mono worklist, but the drain appends its
                // forward-typedef to `user_type_fwd_decls` AFTER this vtable was
                // appended (same buffer, later in time) → "unknown type name" at the
                // vtable line. Pre-A8 this slot lowered to the unconditionally-declared
                // legacy `NovaArray_<prim>*` (the Vec template isn't registered yet at
                // protocol-emission time, so the legacy branch fired) — retired with
                // array.h's DECL/IMPL snос. Mirror the `NovaRes_` accumulation above:
                // forward `typedef struct <n> <n>;` into the same early buffer; the
                // full struct body is still emitted once by the worklist drain
                // (C11 6.7/3: redundant typedef to the same type is valid).
                if let Some(n) = c.strip_suffix('*') {
                    if n.starts_with("Nova_") && n.contains("____")
                        && novares_fwds_seen.insert(n.to_string())
                    {
                        novares_fwds.push_str(&format!(
                            "typedef struct {n} {n};\n", n = n));
                    }
                }
                // Same A8 ordering fix for a composite Option VALUE slot
                // (`Option[[]str]` → `NovaOpt_Nova_Vec____nova_str_p`): its full
                // typedef is emitted by `register_novaopt_decl` into
                // `novaopt_typedefs_buf`, spliced AFTER this early buffer. All
                // NovaOpt emitters (array.h `NOVA_OPT_DECL` included) use the
                // NAMED struct tag `NovaOpt_<sani>`, so a forward
                // `typedef struct NovaOpt_<x> NovaOpt_<x>;` is compatible, and an
                // incomplete return/param type is valid C in a function-POINTER
                // declaration (completeness is only required at the call site,
                // which lands after the full typedef). Restrict to composite
                // images (a `Nova`-prefixed or pointer-sanitized payload) — the
                // primitive `NovaOpt_nova_*` set is pre-declared in array.h.
                if !c.ends_with('*') {
                    if let Some(payload) = c.strip_prefix("NovaOpt_") {
                        if (payload.contains("____") || payload.ends_with("_p")
                            || payload.starts_with("Nova"))
                            && novares_fwds_seen.insert(c.to_string())
                        {
                            novares_fwds.push_str(&format!(
                                "typedef struct {n} {n};\n", n = c));
                        }
                    }
                }
            }
            let params_str = std::iter::once("void*".to_string())
                .chain(param_c_types.iter().cloned())
                .collect::<Vec<_>>()
                .join(", ");
            let mangled_name = Self::mangle_op(&m.name, param_c_types, &all_method_pairs);
            fields.push_str(&format!("    {} (*{})({}); \n", ret_c, Self::mangle_field_name(&mangled_name), params_str));
        }
        // [fix №154] restore — see save above.
        self.current_emit_file_id = saved_emit_file_id_proto;
        self.current_type_subst = old_subst;
        // Vtable struct typedef (skip если runtime уже даёт его).
        let args_desc = if args_mangled.is_empty() {
            "(non-generic)".to_string()
        } else {
            args_mangled.clone()
        };
        // Plan 97.1 Ф.4 (D142): для non-generic protocol (empty type_args)
        // — typedef'ы эмитим в `user_type_fwd_decls` (preamble marker,
        // splice'ится ОЧЕНЬ рано, перед mono'd tuple typedefs). Tuple'ы
        // вида `(Reader, Writer)` из capability-split factory ссылаются
        // на `NovaBox_<Proto>` — должны видеть typedef.
        // Generic-protocol'ы (Plan 72 P3-B) — оставляем generic_type_defs_buf
        // (исходный behavior, не ломаем).
        let target_buf: &mut String = if type_args.is_empty() {
            &mut self.user_type_fwd_decls
        } else {
            &mut self.generic_type_defs_buf
        };
        if !rt_has_vtable {
            // Forward-decl referenced value-record `NovaRes_<n>` monos ahead of the
            // vtable struct (same early buffer) — see the accumulation comment above.
            for fwd in novares_fwds.lines() {
                let line = format!("{}\n", fwd);
                if !target_buf.contains(&line) {
                    target_buf.push_str(&line);
                }
            }
            target_buf.push_str(&format!(
                "/* Plan 72 P3-B / Plan 97.1: vtable for {} instantiated with {} */\n\
                 typedef struct {vts} {{\n{fields}}} {vts};\n",
                proto_name, args_desc, vts = vtable_struct, fields = fields
            ));
        }
        // Fat-pointer box struct typedef: { void* data; const VT* vtable; }.
        // Эмитим всегда — runtime даёт только VT, не Box.
        target_buf.push_str(&format!(
            "typedef struct {{ void* data; const {vts}* vtable; }} {box};\n",
            vts = vtable_struct, box = box_c_type
        ));
        Some(box_c_type)
    }

    /// Resolve collisions with concrete generic templates, e.g. a local
    /// protocol `Slot` and std's hash map bucket `Slot[K, V]`.
    pub(super) fn protocol_matches_ref(
        &self,
        name: &str,
        full: &str,
        module: &[String],
        arity: usize,
    ) -> bool {
        if arity == 0 {
            return true;
        }
        let Some((params, _)) = self.protocol_method_registry.get(name) else {
            return false;
        };
        if params.len() != arity {
            return false;
        }
        let Some(other) = self.generic_type_templates.get(full) else {
            return true;
        };
        let owner = self.protocol_decl_file.get(name).copied();
        let from = if module.is_empty() {
            self.ref_file()
        } else {
            self.emit_file_module.get(&other.span.file_id)
                .filter(|path| path.as_slice() == module)
                .map(|_| other.span.file_id)
        };
        from != Some(other.span.file_id) || owner == from
    }

    /// Lowering vtable signatures can discover further concrete boxes.
    /// The existing vtable registry breaks recursive dependencies.
    pub(super) fn emit_pending_protocol_boxes(&mut self) -> Result<(), String> {
        loop {
            let requests = std::mem::take(self.pending_protocol_boxes.get_mut());
            if requests.is_empty() {
                return Ok(());
            }
            for (name, args) in requests {
                self.emit_protocol_box_typedef(&name, &args)
                    .ok_or_else(|| format!("missing protocol declaration for `{name}`"))?;
            }
        }
    }

    /// The box of the generic protocol `name[args]`, `None` when the protocol
    /// is not declared or an argument lowers to anything but a concrete C
    /// type (empty, `void*`, a residual type parameter's stub). `args` are the
    /// checker's resolved types, never re-derived from strings.
    pub(super) fn generic_protocol_box_c(
        &self,
        name: &str,
        args: &[ResolvedType],
    ) -> Option<String> {
        if args.is_empty() || !self.protocol_types.contains(name) {
            return None;
        }
        let mut lowered = Vec::with_capacity(args.len());
        let mut mangled = Vec::with_capacity(args.len());
        for arg in args {
            let c = self.resolved_type_to_c(arg).ok()?;
            if c.is_empty() || c == "void*" || self.debt_is_generic_stub_c(&c) {
                return None;
            }
            mangled.push(Self::sanitize_c_for_ident(&c));
            lowered.push(c);
        }
        self.pending_protocol_boxes.borrow_mut().insert((name.to_owned(), lowered));
        Some(format!("NovaBox_{}_{}", name, mangled.join("_")))
    }
}
