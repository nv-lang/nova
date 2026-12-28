//! Registry 221.1 No.2165: a slice-typed receiver (`[]T`; C spelling
//! `Nova_Vec____T` / `NovaArray_T`) dispatches to the slice registration
//! (`[]T @m`), never to a same-named method that won the single-key
//! `method_receivers` name map in this CU's module order (`Path @join`
//! hijacking `[]str @join` for a call receiver made the outcome depend on
//! module composition, so the same file compiled alone and inside a
//! package gave opposite outcomes). The re-route happens BEFORE the
//! foreign-layout guard; when no slice registration exists the legacy
//! routing (and the guard) stays exactly as it was. The guard's message
//! carries the receiver's `file:line:col: error:` position (the
//! `Diagnostic::render` shape) so the runner can pin `nova:expect` to a
//! line — that rendered location is what the second helper below serves.
//!
//! Moved out of `emit_c.rs` unchanged (arch-ratchet: the legacy file must
//! not grow; the call sites stay at the dispatch and at the guard).

use crate::ast::{Expr, FnDecl, TypeRef};

impl super::CEmitter {
    /// A temporary receiver may be queried before the literal is emitted.
    /// Record the element now, keeping worklist insertion in register_literal_vec.
    pub(super) fn literal_vec_type(&self, elem_c: &str) -> String {
        let type_args_c = [elem_c.to_owned()];
        let mangled = self.compute_generic_type_c_name("Vec", &type_args_c);
        self.generic_type_instance_info
            .borrow_mut()
            .entry(mangled.clone())
            .or_insert_with(|| ("Vec".to_string(), Self::args_lift(&type_args_c)));

        mangled
    }

    /// An anonymous element is still a declared parameter. Its internal
    /// spelling is not constrained by D30, unlike a source-level name.
    pub(super) fn receiver_parameters(f: &FnDecl, ty: &TypeRef) -> Vec<String> {
        let mut names = Vec::new();
        Self::collect_receiver_typevars(ty, &mut names);
        for generic in &f.generics {
            if generic.origin == crate::ast::GenericOrigin::SliceElement
                && !names.contains(&generic.name)
            {
                names.push(generic.name.clone());
            }
        }
        names
    }

    /// Bind the receiver's outer element against its declared pattern.
    pub(super) fn slice_subst(&self, f: &FnDecl, elem_c: &str) -> Vec<(String, Option<String>)> {
        let mut subst = f.generics.iter().map(|g| (g.name.clone(), None)).collect();
        if let Some(pattern) = f.receiver.as_ref().and_then(|r| r.receiver_ty.as_ref())
            .and_then(TypeRef::slice_inner)
        {
            self.infer_type_param_binding(pattern, elem_c, &mut subst);
        }
        subst
    }

    /// `loc_for_span_raw` + колонка: нужна диагностикам codegen'а, которые
    /// рендерятся в форме `file:line:col: error: …` (Diagnostic::render),
    /// чтобы раннер мог пришпилить `nova:expect` к строке (№2165).
    pub(super) fn loc_line_col_for_span_raw(&self, span: crate::diag::Span) -> (String, usize, usize) {
        if let Some(path) = self.peer_paths_by_id.get(&span.file_id) {
            let mut cache = self.peer_src_cache.borrow_mut();
            let src = cache
                .entry(span.file_id)
                .or_insert_with(|| std::fs::read_to_string(path).ok());
            if let Some(src) = src.as_deref() {
                let (line, col) = crate::diag::byte_to_line_col(src, span.start);
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(self.source_file_name.as_str());
                return (name.to_string(), line, col);
            }
        }
        // Файл неизвестен или не прочитался — прежнее поведение слово в слово.
        // Это НЕ мёртвая ветка: одиночный `.nv` мимо folder-module-обхода и
        // внутренние эмиттеры (`source_file_name == "<unknown>"`) карту не
        // заполняют вовсе.
        let (line, col) = match &self.annotation_source {
            Some(src) => crate::diag::byte_to_line_col(src, span.start),
            None => (0, 0),
        };
        (self.source_file_name.clone(), line, col)
    }

    /// №2165: if `obj`'s materialized C type is a slice (`Nova_Vec____<elem>*`
    /// or `NovaArray_<elem>*`) and a slice registration `[]<elem> @<method>`
    /// exists in `method_overloads` (keyed by the C ident, e.g.
    /// `NovaArray_nova_str`), return the NOVA spelling of that slice type
    /// (`[]str`). The caller re-routes the single-key name-map dispatch to
    /// the RECEIVER's own slice type, so the outcome no longer depends on
    /// which same-named method the CU's module order registered last.
    /// `None` = not a slice receiver or no concrete slice registration —
    /// legacy routing (and its foreign-layout guard) applies unchanged.
    pub(super) fn slice_method_registration_for_recv(&self, obj: &Expr, method: &str) -> Option<String> {
        let recv_c = self.recv_c_type_materialized(obj).unwrap_or_default();
        let stripped = recv_c.trim_end_matches('*').trim();
        let elem_c = stripped
            .strip_prefix("Nova_Vec____")
            .or_else(|| Self::debt_strip_novaarray_prefix_opt(stripped))?;
        let elem_c = elem_c.trim_end_matches('*').trim();
        if elem_c.is_empty() {
            return None;
        }
        let concrete = format!("[]{}", Self::debt_nova_type_name_from_c(elem_c));
        let reg_key = Self::receiver_type_c_ident(&concrete);
        if self.method_overloads.contains_key(&(reg_key, method.to_string())) {
            return Some(concrete);
        }
        None
    }
}
