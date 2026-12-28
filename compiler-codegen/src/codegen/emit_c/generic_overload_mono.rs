//! Registry 221.1 #1343 (D84): a monomorph of a GENERIC free function belongs
//! to the declaration the checker chose, never to its bare name.
//!
//! `mono_fn_decls` is keyed by the bare name, so of two generic overloads
//! (`pick[T](consume b Bag[T])` / `pick[T consume](consume b Bag[T])`, or any
//! pair differing by parameter mode, parameter types or arity) the second
//! registration overwrote the first: every call monomorphized the surviving
//! body under one symbol, and the program silently ran the other overload.
//!
//! The same three rules as #1097 (`decl_module_symbol.rs`), keyed by the
//! declaration's span: every generic declaration of a name is kept
//! (`note_generic_free_fn`); a call takes the declaration the checker resolved
//! it to (`resolved_callees`, `mono_fn_decl_for_call`); and generic overloads
//! sharing a C base each get their own symbol (`mono_fn_base_c_name`), so `pick#0[int]` and `pick#1[int]` never share a
//! C symbol. The worklist drain then takes the declaration registered for the
//! INSTANCE (`mono_fn_decl_for_instance`), not the one registered for the
//! name. A name with one generic declaration is byte-identical to before.

use std::collections::HashMap;

use super::CEmitter;
use crate::ast::{ExprId, FnDecl};
use crate::diag::FileId;

/// Every generic free-fn declaration per name, in registration order, and the
/// declaration each monomorph instance was registered from.
#[derive(Default)]
pub(super) struct GenericOverloads {
    by_name: HashMap<String, Vec<FnDecl>>,
    by_instance: HashMap<String, FnDecl>,
}

impl CEmitter {
    /// Register generic free fn `f`: the bare-name entry `mono_fn_decls` keeps
    /// for its other readers, plus `f` itself among the name's declarations.
    pub(super) fn note_generic_free_fn(&mut self, f: &FnDecl) {
        self.mono_fn_decls.insert(f.name.clone(), f.clone());
        let decls = self.generic_overloads.by_name.entry(f.name.clone()).or_default();
        if !decls.iter().any(|d| d.span == f.span) {
            decls.push(f.clone());
        }
    }

    /// Item 49 (canopus spike `fn_name_two_modules`, task 144): true when the
    /// checker resolved `call_id` to a CONCRETE (non-generic) declaration of a
    /// name that also has a generic somewhere else in the CU. The bare-name
    /// (file-oblivious) `generic_fns`/`mono_fn_decls` machinery must not
    /// hijack the call into the mono arm: the bare fallback
    /// (`mono_fn_decl_for_call`'s `mono_fn_decls.get(name)`) is
    /// last-registration-wins and would monomorphize a FOREIGN same-named
    /// generic (`begin[T]`, returned-only T) instead of the caller's own
    /// concrete `begin` the checker already picked (No. 534 module-local
    /// shadowing). When the resolved span is none of the generic declarations
    /// of the name, the concrete free-fn path (`free_fn_c_name_at_call`, the
    /// same channel) owns the call. Absent channel entry -> false -> today's
    /// behavior byte-identical.
    pub(super) fn resolved_callee_is_concrete(&self, name: &str, call_id: Option<ExprId>) -> bool {
        let Some(sp) = call_id.and_then(|id| self.resolved_callees.get(&id).copied()) else {
            return false;
        };
        match self.generic_overloads.by_name.get(name) {
            Some(decls) => !decls.iter().any(|d| d.span == sp),
            None => true,
        }
    }

    /// Select the generic declaration used for routing, type inference and emission.
    pub(super) fn mono_fn_decl_for_call(
        &self, caller_fid: FileId, name: &str, call_id: Option<ExprId>,
    ) -> Option<FnDecl> {
        let decls = self.generic_overloads.by_name.get(name)?;
        if let Some(span) = call_id.and_then(|id| self.resolved_callees.get(&id)) {
            return decls.iter().find(|f| f.span == *span).cloned();
        }
        let local = self.file_priv_free_fn_decls.get(&(caller_fid, name.to_string()));
        match local {
            Some(f) => (!f.generics.is_empty()).then(|| f.clone()),
            None => self.mono_fn_decls.get(name).cloned(),
        }
    }

    fn generic_decl_base(&self, f: &FnDecl) -> String {
        self.file_priv_fn_c_names
            .get(&(f.span.file_id, f.name.clone()))
            .cloned()
            .unwrap_or_else(|| self.decl_base_c_name(f))
    }

    /// D134: only declarations sharing the same C base need an overload
    /// suffix. Sort those declarations by source location within the module.
    pub(super) fn mono_fn_base_c_name(&self, f: &FnDecl) -> String {
        let base = self.generic_decl_base(f);
        let Some(decls) = self.generic_overloads.by_name.get(&f.name) else { return base; };
        let mut overloads: Vec<_> = decls.iter()
            .filter(|decl| self.generic_decl_base(decl) == base)
            .collect();
        if overloads.len() < 2 {
            return base;
        }
        overloads.sort_by_key(|decl| (
            self.peer_paths_by_id.get(&decl.span.file_id),
            decl.span.start,
            decl.span.end,
        ));
        match overloads.iter().position(|decl| decl.span == f.span) {
            Some(index) => format!("{base}__ov{index}"),
            None => base,
        }
    }

    /// Remember which declaration monomorph `mono_name` instantiates.
    pub(super) fn note_mono_fn_instance(&mut self, mono_name: &str, f: &FnDecl) {
        self.generic_overloads.by_instance.insert(mono_name.to_string(), f.clone());
    }

    /// The declaration monomorph `mono_name` was registered from; the bare-name
    /// entry only for an instance registered without one.
    pub(super) fn mono_fn_decl_for_instance(&self, name: &str, mono_name: &str) -> Option<FnDecl> {
        self.generic_overloads
            .by_instance
            .get(mono_name)
            .or_else(|| self.mono_fn_decls.get(name))
            .cloned()
    }
}
