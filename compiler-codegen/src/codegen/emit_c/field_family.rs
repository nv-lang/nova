//! D525: a record family in the emitter.
//!
//! A family declares an iteration, not the members it gives. The composition
//! of one specialization is the checker's (types::field_projection), and the
//! emitter asks for it where it needs the members: a family without type
//! parameters when its declaration is emitted, a specialization when its
//! instance is. What the emitter lays out, gives a GC bitmap and lowers a
//! member read against is then an ordinary record -- the composition, with
//! the type parameters and the iteration taken out.

use super::*;
use std::rc::Rc;

impl CEmitter {
    /// Does this unit declare a record family? Then the emitter keeps the unit
    /// as the checker sees it, to ask for compositions.
    pub(super) fn note_families(&mut self, module: &Module) {
        use crate::ast::{Item, TypeDeclKind};
        let any = module
            .items
            .iter()
            .chain(module.peer_files.iter().flat_map(|p| p.items_here.iter()))
            .any(|item| matches!(item, Item::Type(td) if matches!(td.kind, TypeDeclKind::Record(_)) && !td.iterations.is_empty()));
        if any {
            self.family_module = Some(Rc::new(module.clone()));
        }
    }

    /// The declaration to emit for `t`: itself, or -- a family without type
    /// parameters -- the record its one composition is. A family with type
    /// parameters has no members of its own; its specializations are emitted
    /// as their instances (`family_instance`).
    pub(super) fn family_decl(&mut self, t: &TypeDecl) -> Result<Rc<TypeDecl>, String> {
        if t.iterations.is_empty() {
            return Ok(Rc::new(t.clone()));
        }
        if !t.generics.is_empty() {
            return Ok(Rc::new(t.clone()));
        }
        let key = (t.span, String::new());
        if let Some(found) = self.family_composed.get(&key) {
            return Ok(self.family_record(t, found));
        }
        let found = self.family_compose(t, &[], "")?;
        self.family_composed.insert(key, found.clone());
        Ok(self.family_record(t, &found))
    }

    /// Reuse the layout specialization, including its order and serde options.
    /// Missing or mismatched receiver specializations return Err before field emission.
    pub(super) fn family_serializer(
        &mut self, method: &FnDecl, recv_c: &str,
    ) -> Result<Option<FnDecl>, String> {
        if !method.compiler_generated || method.name != "serialize" {
            return Ok(None);
        }
        let Some(module) = self.family_module.clone() else { return Ok(None) };
        let Some(receiver) = &method.receiver else { return Ok(None) };
        let Some(td) = module.items.iter()
            .chain(module.peer_files.iter().flat_map(|p| p.items_here.iter()))
            .find_map(|item| match item {
                crate::ast::Item::Type(td) if td.name == receiver.type_name
                    && td.span.file_id == method.span.file_id && !td.iterations.is_empty() => Some(td),
                _ => None,
            }) else { return Ok(None) };
        let record = if td.generics.is_empty() {
            self.family_decl(td)?
        } else {
            // The instance table is keyed before value-layout lowering.
            // Undo only the ABI prefix change made by generic_type_instance.
            let key = strip_pointer(recv_c);
            let key = match key.strip_prefix("NovaValue_") {
                Some(short) => format!("Nova_{short}"),
                None => key,
            };
            let info = self.generic_type_instance_info.borrow().get(&key).cloned();
            let Some((base, args)) = info else {
                return Err(format!("missing specialization of {} for Serialize ({key})", td.name));
            };
            if base != td.name || args.len() != td.generics.len() {
                return Err(format!("invalid Serialize receiver {key} for {}", td.name));
            }
            let subst = td.generics.iter().zip(&args)
                .map(|(g, arg)| (g.name.clone(), self.arg_c(arg))).collect::<Vec<_>>();
            self.family_instance(td, &subst, &key)?.0
        };
        crate::protocols::auto_derive::serialize_record_or_sum(&record)
            .map(Some).map_err(|e| format!("Serialize for {}: {e:?}", td.name))
    }

    /// A family with its composition in place of its members: an ordinary
    /// record, with no type parameters and no iteration left.
    fn family_record(&self, t: &TypeDecl, fields: &[RecordField]) -> Rc<TypeDecl> {
        use crate::ast::TypeDeclKind;
        let mut plain = t.clone();
        plain.kind = TypeDeclKind::Record(fields.to_vec());
        plain.iterations = Vec::new();
        plain.generics = Vec::new();
        Rc::new(plain)
    }

    /// The composition of `t[args]`, from the checker, once per instance.
    pub(super) fn family_compose(&mut self, t: &TypeDecl, args: &[TypeRef], key: &str) -> Result<Rc<Vec<RecordField>>, String> {
        // The key is the C name of the instance: what the emitter tells two
        // instances apart by, a same-named type of another file and the length
        // of a fixed array included.
        let key = key.to_string();
        if let Some(found) = self.family_composed.get(&(t.span, key.clone())) {
            return Ok(found.clone());
        }
        let Some(module) = self.family_module.clone() else {
            return Err(format!(
                "internal compiler error (D525): the record family `{}` is asked for a composition in a unit \
                 that was not noted for families",
                t.name
            ));
        };
        let found = Rc::new(crate::types::family_composition(&module, t, args)?);
        self.family_composed.insert((t.span, key.clone()), found.clone());
        Ok(found)
    }

    /// The instance `mangled` of the family `template`, with the arguments
    /// the worklist carries as C names: the record to lay out, and an empty
    /// substitution -- its members are already the instance's.
    pub(super) fn family_instance(
        &mut self,
        template: &TypeDecl,
        type_subst: &[(String, String)],
        mangled: &str,
    ) -> Result<(Rc<TypeDecl>, bool), String> {
        if template.iterations.is_empty() {
            return Ok((Rc::new(template.clone()), false));
        }
        let mut args = Vec::new();
        for (_, c) in type_subst {
            match self.family_typeref_of_c(c) {
                Some(t) => args.push(t),
                None => {
                    return Err(format!(
                        "internal compiler error (D525): the argument `{c}` of the specialization `{mangled}` \
                         names no type of this unit"
                    ))
                }
            }
        }
        if args.len() != template.generics.len() {
            return Err(format!(
                "internal compiler error (D525): the specialization `{mangled}` of `{}` carries {} arguments \
                 and the family declares {}",
                template.name,
                args.len(),
                template.generics.len()
            ));
        }
        let found = self.family_compose(template, &args, mangled)?;
        Ok((self.family_record(template, &found), true))
    }

    /// The type a C name stands for, as the checker writes it. The emitter
    /// has lowered every type of the unit once; the reverse is read off
    /// those lowerings: primitives by their names, a declared type by its C
    /// struct, a specialization by its instance.
    fn family_typeref_of_c(&self, c: &str) -> Option<TypeRef> {
        let name = strip_pointer(c);
        {
            let mut table = self.family_c_types.borrow_mut();
            if table.is_empty() {
                *table = self.family_c_table();
            }
            if let Some(t) = table.get(&name) {
                return Some(t.clone());
            }
        }
        // What the table does not hold: a fixed array, by its length and its
        // element, and an instance the unit registered after the table was
        // built.
        if let Some((n, elem)) = Self::parse_mono_fixed_array_name(&name) {
            return self
                .family_typeref_of_c(&elem)
                .map(|e| TypeRef::FixedArray(n, Box::new(e), Span::default()));
        }
        let (base, args) = self.generic_type_instance_info.borrow().get(&name).cloned()?;
        let generics = args.iter().map(|a| self.family_typeref_of_c(&self.arg_c(a))).collect::<Option<Vec<_>>>()?;
        Some(TypeRef::Named { path: vec![base], generics, span: Span::default() })
    }

    /// The types of this unit by their C names: primitives, the declared types
    /// and the instances registered so far.
    fn family_c_table(&self) -> HashMap<String, TypeRef> {
        let named = |name: &str, generics: Vec<TypeRef>, span: Span| {
            TypeRef::Named { path: vec![name.to_string()], generics, span }
        };
        let mut table: HashMap<String, TypeRef> = HashMap::new();
        let lower = |tr: &TypeRef| self.type_ref_to_c(tr).ok().map(|c| strip_pointer(&c));
        let primitives = [
            "str", "int", "uint", "bool", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64",
            "char", "usize", "isize",
        ];
        for name in primitives {
            let tr = named(name, Vec::new(), Span::default());
            if let Some(key) = lower(&tr) {
                table.insert(key, tr);
            }
        }
        if let Some(module) = &self.family_module {
            use crate::ast::{Item, TypeDeclKind};
            let mut items: Vec<&Item> = module.items.iter().collect();
            for p in &module.peer_files {
                items.extend(p.items_here.iter());
            }
            for item in items {
                let Item::Type(td) = item else { continue };
                let plain = matches!(td.kind, TypeDeclKind::Record(_) | TypeDeclKind::Sum(_) | TypeDeclKind::Newtype(_));
                if td.generics.is_empty() && !plain {
                    continue;
                }
                let tr = named(&td.name, Vec::new(), td.span);
                if let Some(key) = lower(&tr) {
                    table.insert(key, tr);
                }
            }
        }
        for (mangled, (base, args)) in self.generic_type_instance_info.borrow().iter() {
            let generics: Vec<TypeRef> = args
                .iter()
                .map(|a| self.arg_c(a))
                .filter_map(|c| table.get(&strip_pointer(&c)).cloned())
                .collect();
            if generics.len() == args.len() {
                table.insert(mangled.clone(), named(base, generics, Span::default()));
            }
        }
        table
    }
}

fn strip_pointer(c: &str) -> String {
    c.trim_end_matches(['*', ' ']).trim_start_matches("const ").to_string()
}
