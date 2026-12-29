//! D520: attributes a library declares. An attribute is an ordinary record
//! marked with `#attr` and its targets; an application `#name(...)` is read by
//! the parser as written and judged here, in one pass after the type check:
//! the declaration, then every application by the order of the decision —
//! name, target, repetition, arguments, required parameters. Reading (§4 of
//! the decision) waits for the field descriptors of task NovaUI 004.
use super::*;
use crate::alpha_rename::PackMetadataError;


/// D528: validated inputs to compile-time attribute evaluation, keyed by
/// the original function and attribute type declarations.
#[derive(Debug, Default)]
pub struct StaticFunctionAttributes {
    types: HashMap<Span, AttributeType>,
    functions: HashMap<Span, FunctionAttributes>,
}

#[derive(Debug)]
struct AttributeType {
    name: String,
    repeatable: bool,
    on_function: bool,
}

#[derive(Debug)]
struct FunctionAttributes {
    name: String,
    read_values: HashMap<Span, Vec<StaticAttributeValue>>,
}

#[derive(Debug)]
pub struct StaticAttributeValue {
    pub fields: Vec<(String, std::sync::Arc<StaticAttributeConstant>)>,
}

/// D528: the evaluated shape, with the original type at each position.
/// Shared defaults form a graph so a diamond is computed only once.
#[derive(Debug)]
pub struct StaticAttributeConstant {
    pub ty: TypeRef,
    pub span: Span,
    pub kind: StaticAttributeConstantKind,
}

#[derive(Debug)]
pub enum StaticAttributeConstantKind {
    Value(crate::const_fn_eval::ConstValue),
    UnitVariant { declaration: Span, original: Expr },
    Record {
        constructor: Option<Vec<String>>,
        fields: Vec<(String, std::sync::Arc<StaticAttributeConstant>)>,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum StaticAttributeAccess {
    Presence,
    Optional,
    Required,
    All,
}

#[derive(Debug)]
pub enum StaticAttributeRead<'a> {
    Presence(bool),
    One(Option<&'a StaticAttributeValue>),
    All(&'a [StaticAttributeValue]),
}

impl StaticFunctionAttributes {
    pub fn function_name(&self, declaration: Span) -> Option<&str> {
        self.functions.get(&declaration).map(|f| f.name.as_str())
    }

    pub fn read(
        &self,
        function: Span,
        attribute: Span,
        mode: StaticAttributeAccess,
        at: Span,
    ) -> Result<StaticAttributeRead<'_>, Diagnostic> {
        self.read_metadata(function, attribute, mode, at).map_err(PackMetadataError::into_diagnostic)
    }

    fn read_metadata(
        &self,
        function: Span,
        attribute: Span,
        mode: StaticAttributeAccess,
        at: Span,
    ) -> Result<StaticAttributeRead<'_>, PackMetadataError> {
        let fun = self.functions.get(&function)
            .ok_or_else(|| PackMetadataError::MissingDeclaration(
                Diagnostic::new("function attribute access requires a visible named declaration (D528)", at),
            ))?;
        let attr = self.types.get(&attribute)
            .ok_or_else(|| Diagnostic::new("attribute access requires a declared attribute type (D520)", at))?;
        if !attr.on_function {
            return Err(Diagnostic::new(format!(
                "[E_ATTR_TARGET_MISMATCH] attribute `{}` does not apply to functions (D520).", attr.name,
            ), at).into());
        }
        let values = fun.read_values.get(&attribute).map(Vec::as_slice).unwrap_or_default();
        match mode {
            StaticAttributeAccess::Presence => Ok(StaticAttributeRead::Presence(!values.is_empty())),
            StaticAttributeAccess::All if attr.repeatable => Ok(StaticAttributeRead::All(values)),
            StaticAttributeAccess::All => Err(Diagnostic::new(format!(
                "`attrs.all` requires a repeatable attribute. Read `{}` as a single value (D520).", attr.name,
            ), at).into()),
            StaticAttributeAccess::Optional | StaticAttributeAccess::Required if attr.repeatable =>
                Err(Diagnostic::new(format!(
                    "[E_ATTR_REQUIRES_ALL] attribute `{}` is repeatable. Read it with `attrs.all[{}]()` (D520).",
                    attr.name, attr.name,
                ), at).into()),
            StaticAttributeAccess::Required if values.is_empty() => Err(PackMetadataError::MissingAttribute(attribute, Diagnostic::new(format!(
                "function `{}` is missing required attribute `{}` (D528).", fun.name, attr.name,
            ), at).with_note_at("function declared here", function))),
            StaticAttributeAccess::Optional | StaticAttributeAccess::Required =>
                Ok(StaticAttributeRead::One(values.first())),
        }
    }
}

/// A declared attribute as a target of applications, reached under one name.
#[derive(Clone)]
struct DeclaredAttr<'a> {
    declaration: Span,
    type_name: String,
    fields: &'a [RecordField],
    repeatable: bool,
    targets: Vec<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Field,
    Variant,
    Fn,
    /// A type declaration: no target of this wave.
    Type,
}

impl Target {
    fn word(self) -> &'static str {
        match self {
            Target::Field => "field",
            Target::Variant => "variant",
            Target::Fn => "fn",
            Target::Type => "type",
        }
    }
}

/// D520 §1 item 6: the name of an attribute is its type's name with a word
/// boundary before every capital letter, in snake_case.
pub(super) fn attr_name_of(type_name: &str) -> String {
    let mut out = String::new();
    for (i, ch) in type_name.char_indices() {
        if ch.is_ascii_uppercase() {
            if i > 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// D520 §3 item 5. The defaults met along the chains of one judgement.
/// `active` are being expanded: one met twice makes a cycle. `clean` are
/// expanded to a static value, which holds on every path: a default met
/// again is not walked twice, so a chain of diamonds costs the chain and
/// not two to the depth. No depth limit: a cycle is the only way a chain
/// does not end, and it is caught by field declaration.
#[derive(Default)]
struct DefaultWalk {
    active: HashSet<Span>,
    clean: HashMap<(Span, String), std::sync::Arc<StaticAttributeConstant>>,
}

/// The declared attribute nearest to an unknown name, for the hint.
fn nearest<'i>(name: &str, known: impl Iterator<Item = &'i String>) -> Option<String> {
    fn distance(a: &str, b: &str) -> usize {
        let a: Vec<char> = a.chars().collect();
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.iter().enumerate() {
            let mut next = vec![i + 1];
            for (j, cb) in b.iter().enumerate() {
                next.push((row[j] + usize::from(ca != cb)).min(row[j + 1] + 1).min(next[j] + 1));
            }
            row = next;
        }
        row[b.len()]
    }
    let mut best: Option<(usize, &String)> = None;
    for k in known {
        let d = distance(name, k);
        if d <= 3 && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, k));
        }
    }
    best.map(|(_, k)| k.clone())
}

impl<'a> TypeCheckCtx<'a> {
    pub(super) fn materialize_pack_metadata(
        &self,
        attributes: &StaticFunctionAttributes,
        position: &super::StaticPackPosition,
        query: crate::alpha_rename::PackMetadata,
        at: Span,
    ) -> Result<Expr, PackMetadataError> {
        use crate::alpha_rename::PackMetadata;
        let unavailable = || PackMetadataError::MissingDeclaration(Diagnostic::new(
            "function metadata requires a visible named declaration for this static pack argument (D528)",
            position.argument_span,
        ));
        let declaration = position.declaration.as_ref().map(|decl| decl.span)
            .ok_or_else(unavailable)?;
        let PackMetadata::Attribute(key, access) = query else {
            let name = attributes.function_name(declaration).ok_or_else(unavailable)?;
            return Ok(Expr::new(ExprKind::StrLit(name.to_owned()), at));
        };
        let TypeRef::Named { path, generics, span } = key.strip_modifiers() else {
            return Err(Diagnostic::new("an attribute key must be a declared attribute type (D520)", key.span()).into());
        };
        let attribute = if let [name] = path.as_slice() {
            self.attribute_type_at(name, *span)
        } else {
            self.select_type_decl_at(path, *span)
        }.filter(|_| generics.is_empty()).ok_or_else(|| Diagnostic::new(
            format!("`{}` is not a visible declared attribute type (D520)", path.join(".")), *span,
        ))?;
        let nominal = TypeRef::Named {
            path: vec![attribute.name.clone()], generics: Vec::new(), span: attribute.span,
        };
        let record = |value: &StaticAttributeValue| {
            self.materialize_attribute_record(Some(vec![attribute.name.clone()]), &value.fields, attribute.span)
        };
        let read = attributes.read_metadata(declaration, attribute.span, access, at).map_err(|error| {
            match error {
                PackMetadataError::MissingDeclaration(_) => unavailable(),
                PackMetadataError::MissingAttribute(attribute, mut diag) => {
                    diag.span = position.argument_span;
                    PackMetadataError::MissingAttribute(attribute, diag)
                }
                PackMetadataError::Other(diag) =>
                    PackMetadataError::Other(diag.with_note_at("static pack argument supplied here", position.argument_span)),
            }
        })?;
        let value = match read {
            StaticAttributeRead::Presence(value) => Expr::new(ExprKind::BoolLit(value), at),
            StaticAttributeRead::One(Some(value)) if matches!(access, StaticAttributeAccess::Required) => record(value),
            StaticAttributeRead::One(value) => {
                let base = Expr::new(ExprKind::TurboFish {
                    base: Box::new(Expr::new(ExprKind::Ident("Option".into()), at)),
                    type_args: vec![nominal],
                }, at);
                let ctor = |name: &str| Expr::new(ExprKind::Member {
                    obj: Box::new(base), name: name.into(),
                }, at);
                match value {
                    Some(value) => Expr::new(ExprKind::Call {
                        func: Box::new(ctor("Some")), args: vec![CallArg::Item(record(value))], trailing: None,
                    }, at),
                    None => ctor("None"),
                }
            }
            StaticAttributeRead::All(values) => {
                // An explicit type also gives the empty sequence its element type.
                let name = "__d528_attr_values";
                let array = Expr::new(ExprKind::ArrayLit(
                    values.iter().map(|value| ArrayElem::Item(record(value))).collect::<Vec<_>>().into(),
                ), at);
                Expr::new(ExprKind::Block(Block {
                    placement: None, span: at, is_unsafe: false,
                    stmts: vec![Stmt::Let(LetDecl {
                        thread_storage: None, mutable: false, span: at,
                        pattern: Pattern::Ident { name: name.into(), span: at, is_mut: false, is_consume: false },
                        ty: Some(TypeRef::Array(Box::new(nominal), at)), value: array,
                        is_ghost: false, consume: false,
                    })],
                    trailing: Some(Box::new(Expr::new(ExprKind::Ident(name.into()), at))),
                }), at)
            }
        };
        Ok(value)
    }

    fn materialize_attribute_record(
        &self,
        constructor: Option<Vec<String>>,
        fields: &[(String, std::sync::Arc<StaticAttributeConstant>)],
        span: Span,
    ) -> Expr {
        let fields = fields.iter().map(|(name, value)| {
            let expr = match &value.kind {
                StaticAttributeConstantKind::Value(constant) => constant.to_literal_expr(value.span),
                StaticAttributeConstantKind::UnitVariant { declaration, original } => {
                    let owner = self.file_local_types.get(&declaration.file_id).and_then(|types| {
                        types.values().find(|ty| ty.span == *declaration)
                    });
                    let variant = match &original.kind {
                        ExprKind::Member { name, .. } => Some(name),
                        ExprKind::Path(path) => path.last(),
                        _ => None,
                    };
                    match (owner, variant) {
                        (Some(owner), Some(variant)) => Expr::new(
                            ExprKind::Path(vec![owner.name.clone(), variant.clone()]), *declaration,
                        ),
                        _ => original.clone(),
                    }
                }
                StaticAttributeConstantKind::Record { constructor, fields } => {
                    let constructor = constructor.clone().or_else(|| {
                        let TypeRef::Named { path, .. } = value.ty.strip_modifiers() else { return None };
                        Some(path.clone())
                    });
                    self.materialize_attribute_record(constructor, fields, value.span)
                }
            };
            RecordLitField {
                name: name.clone(), span: value.span, value: Some(expr),
                is_spread: false, shorthand_id: Default::default(), at_shorthand: false,
            }
        }).collect();
        Expr::new(ExprKind::RecordLit {
            type_name: constructor, fields, inferred_map_v: None, inferred_target_type: None,
        }, span)
    }

    /// D520. Judge the declarations of this module and every application in it.
    pub(super) fn check_declared_attributes(
        &self,
        module: &Module,
        errors: &mut Vec<Diagnostic>,
    ) -> StaticFunctionAttributes {
        let mut static_attributes = StaticFunctionAttributes::default();
        let own_files: std::collections::HashSet<crate::diag::FileId> = std::iter::once(module.span.file_id)
            .chain(module.peer_files.iter().map(|p| p.file_id))
            .collect();

        // §1: the declarations. A type declared elsewhere is judged where it is
        // declared; here it only has to be well-formed enough to apply.
        let mut attrs: Vec<DeclaredAttr<'a>> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for (visible_as, td) in self.types.iter() {
            let Some(decl) = &td.attr_decl else { continue };
            let own = own_files.contains(&td.span.file_id);
            let Some((targets, repeatable)) = self.attr_declaration_words(decl, td, own, errors) else {
                continue;
            };
            let TypeDeclKind::Record(fields) = &td.kind else {
                if own {
                    errors.push(Diagnostic::new(format!(
                        "[E_ATTR_DECLARATION_TARGET] `#attr` declares an attribute of an ordinary record, and `{}` is not one (D520).",
                        td.name
                    ), decl.span));
                }
                continue;
            };
            if own && !td.generics.is_empty() {
                errors.push(Diagnostic::new(format!(
                    "[E_ATTR_DECLARATION_TARGET] `#attr` declares an attribute of a record without type parameters, and `{}` has them (D520).",
                    td.name
                ), decl.span));
                continue;
            }
            // The type is reached under the name it is imported by.
            let attr_name = attr_name_of(visible_as);
            if own && crate::ast::DIRECTIVE_NAMES.contains(&attr_name.as_str()) {
                errors.push(Diagnostic::new(format!(
                    "[E_ATTR_NAME_RESERVED] `#{attr_name}`, the attribute name of `{}`, is a directive of the compiler. Rename the type (D520).",
                    td.name
                ), decl.span));
                continue;
            }
            names.push(attr_name);
            static_attributes.types.insert(td.span, AttributeType {
                name: td.name.clone(), repeatable, on_function: targets.contains(&"fn"),
            });
            attrs.push(DeclaredAttr { declaration: td.span, type_name: visible_as.clone(), fields, repeatable, targets });
        }
        // §2 item 3: the name follows the import. `Ui as PanelUi` reaches the
        // same attribute under `#panel_ui`.
        let imports = module.imports.iter().chain(module.peer_files.iter().flat_map(|p| p.imports.iter()));
        let mut aliased: Vec<(String, String)> = Vec::new();
        for import in imports {
            for item in import.items.iter().flatten() {
                let Some(alias) = &item.alias else { continue };
                let pair = (item.name.clone(), alias.clone());
                // The entry file is listed once more as a peer of its own module.
                if attrs.iter().any(|a| &a.type_name == &item.name) && !aliased.contains(&pair) {
                    aliased.push(pair);
                }
            }
        }
        for (under, alias) in aliased {
            if let Some(a) = attrs.iter().find(|a| a.type_name == under).cloned() {
                names.push(attr_name_of(&alias));
                attrs.push(DeclaredAttr { type_name: alias, ..a });
            }
        }
        let attrs = std::rc::Rc::new(attrs);

        // §2–§3: the applications.
        let judge = |uses: &[&crate::ast::AttrUse], target: Target, on: &str, errors: &mut Vec<Diagnostic>| {
            self.judge_attr_uses(&attrs, &names, module, uses, target, on, errors)
        };
        // The entry file is listed once more as a peer of its own module; its
        // items are judged once.
        let mut items = module.items.iter().chain(
            module.peer_files.iter()
                .filter(|p| p.file_id != module.span.file_id)
                .flat_map(|p| p.items_here.iter()),
        );
        while let Some(item) = items.next() {
            match item {
                Item::Type(td) => {
                    let on = format!("the type declaration `{}`", td.name);
                    let uses: Vec<&crate::ast::AttrUse> = td.attr_uses.iter().collect();
                    judge(&uses, Target::Type, &on, errors);
                    if let TypeDeclKind::Sum(variants) = &td.kind {
                        for v in variants {
                            let uses: Vec<_> = v.attr_uses.iter().collect();
                            judge(&uses, Target::Variant, &format!("variant `{}`", v.name), errors);
                            if let crate::ast::SumVariantKind::Record(fields) = &v.kind {
                                for f in fields {
                                    let uses: Vec<_> = f.attr_uses.iter().collect();
                                    judge(&uses, Target::Field, &format!("field `{}`", f.name), errors);
                                }
                            }
                        }
                    }
                    if let TypeDeclKind::Record(fields) = &td.kind {
                        for field in fields {
                            let on = format!("field `{}`", field.name);
                            let uses: Vec<&crate::ast::AttrUse> = field.attr_uses.iter().collect();
                            judge(&uses, Target::Field, &on, errors);
                        }
                    }
                }
                Item::Fn(f) => {
                    let on = match &f.receiver {
                        Some(_) => format!("method `{}`", f.name),
                        None => format!("function `{}`", f.name),
                    };
                    let uses: Vec<&crate::ast::AttrUse> = f.attr_uses.iter().collect();
                    let read_values = judge(&uses, Target::Fn, &on, errors);
                    static_attributes.functions.insert(f.span, FunctionAttributes {
                        name: f.name.clone(), read_values,
                    });
                }
                _ => {}
            }
        }
        static_attributes
    }

    /// §1 items 2–3 and §6: the words of `#attr`. `None` when the declaration
    /// is not well-formed.
    pub(super) fn attr_declaration_words(
        &self,
        decl: &crate::ast::AttrDecl,
        td: &TypeDecl,
        own: bool,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<(Vec<&'static str>, bool)> {
        const RESERVED: [&str; 4] = ["type", "variant", "param", "module"];
        let mut targets: Vec<&'static str> = Vec::new();
        let mut repeatable = false;
        let mut well = true;
        if decl.words.is_empty() {
            well = false;
            if own {
                errors.push(Diagnostic::new(
                    "[E_ATTR_DECLARATION_SYNTAX] `#attr` names no target: `field`, `variant` or `fn` is required (D520).",
                    decl.span,
                ));
            }
        }
        for (word, span) in &decl.words {
            match word.as_str() {
                "field" | "fn" | "variant" => {
                    if targets.contains(&word.as_str()) {
                        well = false;
                        if own {
                            errors.push(Diagnostic::new(format!(
                                "[E_ATTR_DECLARATION_SYNTAX] target `{word}` is given twice in `#attr` (D520)."
                            ), *span));
                        }
                    } else {
                        targets.push(if word == "field" { "field" } else if word == "variant" { "variant" } else { "fn" });
                    }
                }
                "repeatable" => {
                    if repeatable {
                        well = false;
                        if own {
                            errors.push(Diagnostic::new(
                                "[E_ATTR_DECLARATION_SYNTAX] `repeatable` is given twice in `#attr` (D520).",
                                *span,
                            ));
                        }
                    }
                    repeatable = true;
                }
                reserved if RESERVED.contains(&reserved) => {
                    well = false;
                    if own {
                        errors.push(Diagnostic::new(format!(
                            "[E_ATTR_DECLARATION_SYNTAX] target `{reserved}` of `#attr` is not available yet (D520)."
                        ), *span));
                    }
                }
                other => {
                    well = false;
                    if own {
                        errors.push(Diagnostic::new(format!(
                            "[E_ATTR_DECLARATION_SYNTAX] `{other}` is not a target of an attribute: `field`, `variant`, `fn` or `repeatable` (D520)."
                        ), *span));
                    }
                }
            }
        }
        if targets.is_empty() {
            if well && own {
                errors.push(Diagnostic::new(
                    "[E_ATTR_DECLARATION_SYNTAX] `#attr` names no target: `field`, `variant` or `fn` is required (D520).",
                    decl.span,
                ));
            }
            well = false;
        }
        let _ = td;
        (well && !targets.is_empty()).then_some((targets, repeatable))
    }

    /// §2–§3: the applications of one name on one target, in the order of §6.
    fn judge_attr_uses(
        &self,
        attrs: &[DeclaredAttr<'a>],
        names: &[String],
        module: &Module,
        uses: &[&crate::ast::AttrUse],
        target: Target,
        on: &str,
        errors: &mut Vec<Diagnostic>,
    ) -> HashMap<Span, Vec<StaticAttributeValue>> {
        let mut values: HashMap<Span, Vec<StaticAttributeValue>> = HashMap::new();
        let mut groups: Vec<(&DeclaredAttr, Vec<&crate::ast::AttrUse>)> = Vec::new();
        let mut rejected = HashSet::new();
        for &usage in uses {
            let name = &usage.name;
            if rejected.contains(name) {
                continue;
            }
            // Resolve the spelling first. Group by declaration so an
            // imported alias and the original spelling name the same value.
            let mut found: Vec<&DeclaredAttr> = Vec::new();
            for attr in attrs.iter().filter(|a| attr_name_of(&a.type_name) == *name) {
                if !found.iter().any(|other| other.declaration == attr.declaration) {
                    found.push(attr);
                }
            }
            let [attr] = found.as_slice() else {
                let hint = nearest(name, names.iter());
                let hint = hint.map(|h| format!(" The nearest declared attribute is `#{h}`.")).unwrap_or_default();
                let why = if found.is_empty() {
                    format!("`#{name}` is not an attribute visible in this module (D520).{hint}")
                } else {
                    format!("`#{name}` names {} declared attributes; import all but one under another name (D520).", found.len())
                };
                errors.push(Diagnostic::new(format!("[E_ATTR_UNKNOWN] {why}"), usage.span));
                rejected.insert(name.clone());
                continue;
            };
            if !attr.targets.contains(&target.word()) {
                let places: Vec<&str> = attr.targets.iter().map(|t| match *t {
                    "field" => "fields",
                    _ => "functions",
                }).collect();
                errors.push(Diagnostic::new(format!(
                    "[E_ATTR_TARGET_MISMATCH] `#{name}` is declared for {} and is applied to {on} (D520).",
                    places.join(" and ")
                ), usage.span));
                rejected.insert(name.clone());
                continue;
            }
            match groups.iter_mut().find(|(other, _)| other.declaration == attr.declaration) {
                Some((_, group)) => group.push(usage),
                None => groups.push((attr, vec![usage])),
            }
        }
        for (attr, group) in groups {
            let name = &group[0].name;
            // Repetition, then arguments.
            if attr.repeatable {
                for u in &group {
                    let application = std::slice::from_ref(u);
                    let value = self.judge_one_application(attr, module, application, on, errors);
                    if target == Target::Fn {
                        values.entry(attr.declaration).or_default().extend(value);
                    }
                }
            } else {
                let before = errors.len();
                let bare: Vec<&&crate::ast::AttrUse> = group.iter().filter(|u| u.args.is_empty()).collect();
                if let [first, second, ..] = bare.as_slice() {
                    let text = format!(
                        "[E_ATTR_REPEATED] `#{name}` is applied bare twice to {on}; one value is made of all its applications, and a bare one marks presence once (D520)."
                    );
                    errors.push(Diagnostic::new(text.clone(), first.span));
                    errors.push(Diagnostic::new(text, second.span));
                }
                let value = self.judge_one_application(attr, module, &group, on, errors);
                if target == Target::Fn && errors.len() == before {
                    values.entry(attr.declaration).or_default().extend(value);
                }
            }
        }
        values
    }

    /// §3: one value — a single application, or all applications of a single
    /// attribute merged.
    fn judge_one_application(
        &self,
        attr: &DeclaredAttr<'a>,
        module: &Module,
        uses: &[&crate::ast::AttrUse],
        on: &str,
        errors: &mut Vec<Diagnostic>,
    ) -> Option<StaticAttributeValue> {
        let before_application = errors.len();
        let mut constants = HashMap::new();
        let name = attr_name_of(&attr.type_name);
        let at = uses[0].span;
        // §3 item 1: every argument of every application, as written.
        let mut given: Vec<(&String, Option<&Expr>, Span)> = Vec::new();
        for u in uses {
            for arg in &u.args {
                given.push((&arg.name, arg.value.as_ref(), arg.span));
            }
        }
        // §6: name, then type, then static value.
        let mut named: Vec<usize> = Vec::new();
        for (i, (arg_name, value, span)) in given.iter().enumerate() {
            let Some(field) = attr.fields.iter().find(|f| f.name == **arg_name) else {
                errors.push(Diagnostic::new(format!(
                    "[E_ATTR_UNKNOWN_ARGUMENT] `{}` is not a parameter of `#{name}`; its parameters are: {} (D520).",
                    arg_name,
                    attr.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")
                ), *span));
                continue;
            };
            named.push(i);
            let scope = HashMap::new();
            let gs = GenericScope::default();
            let value = match value {
                None => {
                    if !matches!(&field.ty, TypeRef::Named { path, .. } if path.last().is_some_and(|p| p == "bool")) {
                        errors.push(Diagnostic::new(format!(
                            "[E_ATTR_ARGUMENT_TYPE] the flag `{arg_name}` of `#{name}` needs the parameter to be `bool`, and it is `{}` (D520).",
                            typeref_display(&field.ty)
                        ), *span));
                    } else {
                        constants.insert((*arg_name).clone(), std::sync::Arc::new(StaticAttributeConstant {
                            ty: field.ty.clone(), span: *span,
                            kind: StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Bool(true)),
                        }));
                    }
                    continue;
                }
                Some(v) => v,
            };
            if let Some(actual) = self.attribute_unit_variant(value, &scope) {
                if let Some(expected) = self.attribute_enum_type(&field.ty) {
                    if actual.span != expected.span {
                        errors.push(Diagnostic::new(format!(
                            "[E_ATTR_ARGUMENT_TYPE] the parameter `{arg_name}` of `#{name}` is `{}`, and the variant belongs to `{}` (D520).",
                            expected.name, actual.name,
                        ), value.span).with_note_at("the variant's type is declared here", actual.span));
                        continue;
                    }
                }
            }
            if let Some(found) = self.infer_expr_type(value, &scope) {
                match self.assignable(value, &field.ty, &gs, &gs, &scope) {
                    Compat::Ok | Compat::Unknown => {}
                    Compat::Bad { .. } | Compat::OutOfRange { .. } | Compat::Narrowing { .. } => {
                        errors.push(Diagnostic::new(format!(
                            "[E_ATTR_ARGUMENT_TYPE] the parameter `{arg_name}` of `#{name}` is `{}`, and the value is `{}` (D520).",
                            typeref_display(&field.ty), typeref_display(&found)
                        ), value.span));
                        continue;
                    }
                    _ => {}
                }
            }
            // The value takes the checks of an explicit value of its type,
            // then is computed by the rules of `const fn` (D199).
            let before = errors.len();
            self.check_default_value(value, &field.ty, &gs, &scope, errors);
            // A value that failed a check has none to compute.
            if errors.len() == before {
                match self.static_value(value, &field.ty, &scope, module, &mut DefaultWalk::default()) {
                    Ok(value) => { constants.insert((*arg_name).clone(), value); }
                    Err((why, at)) => errors.push(Diagnostic::new(format!(
                        "[E_ATTR_ARGUMENT_NOT_STATIC] the value of `{arg_name}` in `#{name}` {why}: an argument of an attribute is a constant expression without effects (D520)."
                    ), at)),
                }
            }
        }
        // §3 item 4: the defaults after the merge, and the required ones last.
        let mut default_walk = DefaultWalk::default();
        for field in attr.fields {
            if given.iter().any(|(n, _, _)| *n == &field.name) {
                continue;
            }
            match &field.default {
                None => errors.push(Diagnostic::new(format!(
                    "[E_ATTR_REQUIRED_ARGUMENT] `#{name}` on {on} does not receive `{}`, which has no default (D520).",
                    field.name
                ), at)),
                // §3 item 5: the default an application really takes is judged here.
                Some(value) => {
                    let scope = HashMap::new();
                    match self.static_value(value, &field.ty, &scope, module, &mut default_walk) {
                        Ok(value) => { constants.insert(field.name.clone(), value); }
                        Err((why, where_)) => errors.push(
                            Diagnostic::new(format!(
                                "[E_ATTR_ARGUMENT_NOT_STATIC] the default that `#{name}` on {on} takes for `{}` {why}: a default taken by an attribute is a constant expression without effects (D520).",
                                field.name
                            ), at)
                            .with_note_at("this application takes the default, which is declared here", where_),
                        ),
                    }
                }
            }
        }
        // §3 item 3, judged last (§6: name, type, static value, then this):
        // a name given twice, with both positions.
        // parameter has no name to repeat: it was refused as unknown.
        for i in &named {
            let (arg_name, _, span) = &given[*i];
            if let Some((_, _, first)) = given[..*i].iter().find(|(n, _, _)| n == arg_name) {
                let text = format!(
                    "[E_ATTR_DUPLICATE_ARGUMENT] `{arg_name}` is given twice to `#{name}` on {on} (D520)."
                );
                errors.push(Diagnostic::new(text.clone(), *first));
                errors.push(Diagnostic::new(text, *span));
            }
        }
        if errors.len() != before_application {
            return None;
        }
        let fields = attr.fields.iter().map(|field| {
            Some((field.name.clone(), constants.remove(&field.name)?))
        }).collect::<Option<_>>()?;
        Some(StaticAttributeValue { fields })
    }

    pub(super) fn attribute_type_at(&self, name: &str, at: Span) -> Option<&'a TypeDecl> {
        // Attribute arguments preserve the written expression. Unlike a
        // normal type position, its qualifier may still be a selective alias.
        let alias = self.attr_type_aliases.get(&at.file_id).and_then(|names| names.get(name))
            .or_else(|| self.import_alias_refs.get(&at).filter(|r| r.name == name));
        let Some(alias) = alias else { return self.type_decl_at_ref(name, at) };
        let modules = self.file_modules.borrow();
        let candidates = self.file_local_types.iter().filter_map(|(file, types)| {
            Some((file, *types.get(&alias.name)?))
        });
        let mut physical = candidates.clone().filter(|(file, _)| {
            self.file_paths.get(file).is_some_and(|path| Self::path_matches_import(path, &alias.path))
        });
        if let Some((_, decl)) = physical.next() {
            return physical.next().is_none().then_some(decl);
        }
        let mut logical = candidates.filter(|(file, _)| modules.get(file) == Some(&alias.path));
        let (_, decl) = logical.next()?;
        logical.next().is_none().then_some(decl)
    }

    fn attribute_enum_type(&self, ty: &TypeRef) -> Option<&'a TypeDecl> {
        let mut ty = ty;
        let mut seen = HashSet::new();
        loop {
            let TypeRef::Named { path, generics, span } = ty.strip_modifiers() else { return None };
            if !generics.is_empty() {
                return None;
            }
            let decl = self.attribute_type_at(path.last()?, *span)?;
            if !seen.insert(decl.span) {
                return None;
            }
            match &decl.kind {
                TypeDeclKind::Sum(_) => return Some(decl),
                TypeDeclKind::Alias(inner) => ty = inner,
                _ => return None,
            }
        }
    }

    fn attribute_unit_variant(
        &self,
        value: &Expr,
        scope: &HashMap<String, TypeRef>,
    ) -> Option<&'a TypeDecl> {
        let (owner, variant, at) = match &value.kind {
            ExprKind::Path(parts) => {
                let [owner, variant] = parts.as_slice() else { return None };
                (owner, variant, value.span)
            }
            ExprKind::Member { obj, name } => {
                let ExprKind::Ident(owner) = &obj.kind else { return None };
                (owner, name, obj.span)
            }
            _ => return None,
        };
        if scope.contains_key(owner) || scope.contains_key(&local_shadow_key(owner))
            || self.has_visible_module_value(owner, at)
        {
            return None;
        }
        let decl = self.attribute_type_at(owner, at)?;
        if !decl.generics.is_empty() || decl.assoc_consts.iter().any(|c| c.name == *variant) {
            return None;
        }
        let TypeDeclKind::Sum(variants) = &decl.kind else { return None };
        variants.iter().any(|v| v.name == *variant && matches!(v.kind, SumVariantKind::Unit))
            .then_some(decl)
    }

    /// Compute the D520 value once, preserving nominal variant identity and
    /// sharing the recursively filled defaults of record literals.
    fn static_value(
        &self,
        value: &Expr,
        declared: &TypeRef,
        scope: &HashMap<String, TypeRef>,
        module: &Module,
        walk: &mut DefaultWalk,
    ) -> Result<std::sync::Arc<StaticAttributeConstant>, (String, Span)> {
        let _file = self.enter_file(value.span.file_id);
        let wrap = |kind| std::sync::Arc::new(StaticAttributeConstant {
            ty: declared.clone(), span: value.span, kind,
        });
        if let Some(declaration) = self.attribute_unit_variant(value, scope) {
            return Ok(wrap(StaticAttributeConstantKind::UnitVariant {
                declaration: declaration.span, original: value.clone(),
            }));
        }
        let lit = self.empty_brace_record_view(value).unwrap_or_else(|| value.clone());
        let ExprKind::RecordLit { type_name, fields, .. } = &lit.kind else {
            let mut evaluator = self.static_evaluator(module);
            return evaluator.eval(value)
                .map(|value| wrap(StaticAttributeConstantKind::Value(value)))
                .map_err(|d| (format!("is not a constant expression: {}", self.plain_reason(&d)), d.span));
        };
        let schema = match type_name {
            Some(path) => self.named_lit_schema(path, lit.span).map(|(s, _)| s),
            None => match declared.strip_modifiers() {
                TypeRef::Named { path, generics, span, .. } => path
                    .last()
                    .and_then(|last| self.record_schema_of_type(last, generics, *span, 0)),
                _ => None,
            },
        };
        let Some(schema) = schema else {
            return Err(("is not a constant expression".to_string(), lit.span));
        };
        if fields.iter().any(|f| f.is_spread) {
            return Err(("spreads a value, which is not a constant expression".to_string(), lit.span));
        }
        let mut evaluated = Vec::new();
        for field in fields {
            let Some(decl) = schema.fields.iter().find(|d| d.name == field.name) else {
                return Err((
                    format!("has the field `{}`, which `{}` does not have", field.name, schema.display),
                    field.span,
                ));
            };
            let inner_declared = subst_typeref(&decl.ty, &schema.subst);
            let name;
            let inner = match &field.value {
                Some(inner) => inner,
                None => {
                    name = Expr::new(ExprKind::Ident(field.name.clone()), field.span);
                    &name
                }
            };
            evaluated.push((field.name.clone(), self.static_value(inner, &inner_declared, scope, module, walk)?));
        }
        for decl in super::record_lit_schema::omitted_defaults(&schema.fields, fields).into_iter().flatten() {
            let Some(inner) = &decl.default else { continue };
            let ty = subst_typeref(&decl.ty, &schema.subst);
            let key = (decl.span, format!("{ty:?}"));
            if let Some(previous) = walk.clean.get(&key) {
                evaluated.push((decl.name.clone(), previous.clone()));
                continue;
            }
            if !walk.active.insert(decl.span) {
                return Err(("expands the defaults it takes in a cycle".to_string(), inner.span));
            }
            let computed = self.static_value(inner, &ty, scope, module, walk);
            walk.active.remove(&decl.span);
            let computed = computed?;
            walk.clean.insert(key, computed.clone());
            evaluated.push((decl.name.clone(), computed));
        }
        Ok(wrap(StaticAttributeConstantKind::Record {
            constructor: type_name.clone(),
            fields: evaluated,
        }))
    }

    /// The evaluator's reason without its code, in the words of D520: a
    /// function that is not a `const fn` is named with its first effect.
    fn plain_reason(&self, d: &Diagnostic) -> String {
        let inner = d.message.rsplit_once("] ").map_or(d.message.as_str(), |(_, r)| r);
        const NOT_FOUND: (&str, &str) = ("const fn `", "` not found (D199).");
        if let Some(name) = inner.strip_prefix(NOT_FOUND.0).and_then(|r| r.strip_suffix(NOT_FOUND.1)) {
            let effect = self
                .sig
                .fn_decls
                .get(name)
                .and_then(|fs| fs.first())
                .and_then(|f| f.effects.first())
                .map(|e| format!(" and has effect `{}`", typeref_display(e)))
                .unwrap_or_default();
            return format!("calls `{name}`, which is not a `const fn`{effect}");
        }
        inner.trim_end_matches('.').to_string()
    }

    /// D520. The evaluator of `const fn` (D199) for the values of the
    /// applications of this module: its fully-const functions — from every
    /// module in view, a default resolves in the one that declared it — and
    /// its module-level constants, each computed from the ones before it.
    pub(super) fn static_evaluator(&self, module: &Module) -> crate::const_fn_eval::StaticEvaluator {
        let mut fns: Vec<crate::ast::FnDecl> = Vec::new();
        for decls in self.sig.fn_decls.values() {
            for f in decls {
                let all_const = !f.params.is_empty() && f.params.iter().all(|p| p.is_const);
                if (all_const || f.params.is_empty()) && f.return_is_const && !fns.iter().any(|g| g.span == f.span) {
                    fns.push((**f).clone());
                }
            }
        }
        let mut ev = crate::const_fn_eval::StaticEvaluator::new(fns);
        let items = module.items.iter().chain(module.peer_files.iter().flat_map(|p| p.items_here.iter()));
        for item in items {
            if let crate::ast::Item::Const(c) = item {
                let _ = ev.add_const(&c.name, &c.value);
            }
        }
        ev
    }
}

#[cfg(test)]
mod static_function_attribute_tests {
    use super::*;

    #[test]
    fn d528_reads_checked_attributes_by_original_declaration() {
        let module = crate::parser::parse(r#"module descriptors
#attr(fn)
type Http {
    ro path str
    ro cache bool = false
    ro method str = "GET"
}

#attr(fn, repeatable)
type Tag { ro text str }

#attr(field)
type FieldOnly { ro label str = "" }

#http(path: "/users")
#http(cache)
#tag(text: "first")
#tag(text: "second")
fn users(req int) -> int => req

#http(path: "/admins")
fn admins(req int) -> int => req

fn health(req int) -> int => req
"#).expect("attribute declarations parse");
        let sig = crate::sig_registry::SigRegistry::build_base(&module);
        let arena = FnDeclArena::new();
        let ctx = TypeCheckCtx::build(&module, &arena, &sig);
        let mut errors = Vec::new();
        let index = ctx.check_declared_attributes(&module, &mut errors);
        assert!(errors.is_empty(), "{errors:?}");
        let ty = |name| module.items.iter().find_map(|item| match item {
            Item::Type(t) if t.name == name => Some(t.span),
            _ => None,
        }).unwrap();
        let decl = |name| sig.fn_decls[name][0].span;
        let http = ty("Http");
        let tag = ty("Tag");
        let users = decl("users");
        let admins = decl("admins");
        let health = decl("health");
        let at = Span::dummy();

        assert_eq!(index.function_name(admins), Some("admins"));
        for (function, path, cache) in [(users, "/users", true), (admins, "/admins", false)] {
            let StaticAttributeRead::One(Some(value)) =
                index.read(function, http, StaticAttributeAccess::Required, at).unwrap()
            else { panic!("missing HTTP attribute") };
            let field = |name| &value.fields.iter().find(|(key, _)| key == name).unwrap().1.kind;
            assert!(matches!(field("path"), StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Str(actual)) if actual == path));
            assert!(matches!(field("method"), StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Str(actual)) if actual == "GET"));
            assert!(matches!(field("cache"), StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Bool(actual)) if *actual == cache));
        }

        let error = index.read(health, http, StaticAttributeAccess::Required, at).unwrap_err();
        assert!(error.message.contains("`health`") && error.message.contains("`Http`"));
        assert!(matches!(index.read(health, http, StaticAttributeAccess::Optional, at).unwrap(),
                         StaticAttributeRead::One(None)));
        assert!(matches!(index.read(users, tag, StaticAttributeAccess::Presence, at).unwrap(),
                         StaticAttributeRead::Presence(true)));
        let StaticAttributeRead::All(tags) = index.read(users, tag, StaticAttributeAccess::All, at).unwrap()
        else { panic!("expected repeatable values") };
        assert_eq!(tags.len(), 2);
        for (value, expected) in tags.iter().zip(["first", "second"]) {
            assert!(matches!(&value.fields[0].1.kind, StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Str(actual)) if actual == expected));
        }
        assert!(matches!(index.read(health, tag, StaticAttributeAccess::All, at).unwrap(),
                         StaticAttributeRead::All([])));
        assert!(index.read(health, tag, StaticAttributeAccess::Required, at).unwrap_err()
                     .message.contains("E_ATTR_REQUIRES_ALL"));
        assert!(index.read(users, ty("FieldOnly"), StaticAttributeAccess::Presence, at).unwrap_err()
                     .message.contains("E_ATTR_TARGET_MISMATCH"));
    }

    #[test]
    fn d528_materializes_nested_and_computed_attribute_values() {
        let mut module = crate::parser::parse(r#"module descriptors
type Choice enum First | Second

type Limits {
    ro count int = 20 + 22
}

#attr(fn)
type Config {
    ro choice Choice = Choice.Second
    ro left Limits = Limits {}
    ro right Limits = Limits {}
}

#config
fn run() {}
"#).expect("attribute declarations parse");
        crate::number_exprs::number_exprs(&mut module);
        let sig = crate::sig_registry::SigRegistry::build_base(&module);
        let arena = FnDeclArena::new();
        let ctx = TypeCheckCtx::build(&module, &arena, &sig);
        let mut errors = Vec::new();
        let index = ctx.check_declared_attributes(&module, &mut errors);
        assert!(errors.is_empty(), "{errors:?}");
        let attr = module.items.iter().find_map(|item| match item {
            Item::Type(t) if t.name == "Config" => Some(t.span),
            _ => None,
        }).unwrap();
        let run = sig.fn_decls["run"][0].span;
        let StaticAttributeRead::One(Some(value)) =
            index.read(run, attr, StaticAttributeAccess::Required, run).unwrap()
        else {
            panic!("expected materialized Config attribute");
        };
        let field = |name| &value.fields.iter().find(|(key, _)| key == name).unwrap().1.kind;
        assert!(matches!(field("choice"), StaticAttributeConstantKind::UnitVariant { .. }));
        let record_count = |name| {
            let StaticAttributeConstantKind::Record { constructor, fields } = field(name) else {
                panic!("expected materialized Limits record");
            };
            assert_eq!(constructor.as_deref().unwrap(), ["Limits"]);
            &fields[0].1
        };
        let left_count = record_count("left");
        let right_count = record_count("right");
        assert!(std::sync::Arc::ptr_eq(left_count, right_count));
        assert!(matches!(left_count.kind, StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Int(42))));
    }

    #[test]
    fn d528_attribute_aliases_share_declaration_and_source_order() {
        let mut caller = crate::parser::parse_with_file_id(r#"module descriptors
import metadata.{Tag, Tag as Marker, Http, Http as Route}
#tag(text: "first")
#marker(text: "second")
#tag(text: "third")
#http(path: "/users")
#route(method: "POST")
fn users(req int) -> int => req
"#, 1).unwrap();
        let metadata = crate::parser::parse_with_file_id(r#"module metadata
#attr(fn, repeatable)
export type Tag { ro text str }
#attr(fn)
export type Http {
    ro path str
    ro method str
}
"#, 2).unwrap();
        caller.items.extend(metadata.items.iter().cloned());
        let sig = crate::sig_registry::SigRegistry::build_base(&caller);
        let arena = FnDeclArena::new();
        let ctx = TypeCheckCtx::build(&caller, &arena, &sig);
        let mut errors = Vec::new();
        let index = ctx.check_declared_attributes(&caller, &mut errors);
        assert!(errors.is_empty(), "{errors:?}");
        let ty = |name| metadata.items.iter().find_map(|item| match item {
            Item::Type(t) if t.name == name => Some(t.span),
            _ => None,
        }).unwrap();
        let function = sig.fn_decls["users"][0].span;
        let StaticAttributeRead::All(tags) = index.read(function, ty("Tag"), StaticAttributeAccess::All, Span::dummy()).unwrap()
        else { panic!("expected repeatable values") };
        assert_eq!(tags.len(), 3);
        for (value, expected) in tags.iter().zip(["first", "second", "third"]) {
            assert!(matches!(&value.fields[0].1.kind, StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Str(actual)) if actual == expected));
        }
        let StaticAttributeRead::One(Some(http)) = index.read(function, ty("Http"), StaticAttributeAccess::Required, Span::dummy()).unwrap()
        else { panic!("expected merged attribute") };
        assert!(matches!(&http.fields[0].1.kind, StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Str(path)) if path == "/users"));
        assert!(matches!(&http.fields[1].1.kind, StaticAttributeConstantKind::Value(crate::const_fn_eval::ConstValue::Str(method)) if method == "POST"));
    }

}
