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
use crate::types::ResolvedType;

impl CEmitter {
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
