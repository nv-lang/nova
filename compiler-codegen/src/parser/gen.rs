//! D514. Lower input binders to ordinary generic parameters. Keep declarations
//! separate until the whole signature is known, so a hidden parameter never
//! shifts an explicit type argument. A result binder belongs to D515.
use super::*;
use crate::diag::{Applicability, Suggestion};

#[derive(Default)]
pub(super) struct Inputs {
    vars: Vec<GenericParam>,
    first_use: usize,
    // Receiver declarations precede all input declarations in source order.
    receiver_len: usize,
}

fn letter(name: &str) -> bool {
    name.len() == 1 && name.as_bytes()[0].is_ascii_uppercase()
}

pub(crate) fn check_name(name: &str, span: Span) -> Result<(), Diagnostic> {
    // Let D487 diagnose reserved names on the original token.
    if letter(name) || crate::types::reserved_names::reserved_prefix(name).is_some() {
        return Ok(());
    }
    Err(Diagnostic::new(
        format!("[E_GENERIC_NAME] generic parameter `{name}` must be a single uppercase Latin letter, e.g. `T` (D30)"),
        Span { end: span.start + name.len(), ..span },
    ))
}

impl Inputs {
    pub(super) fn declares(&self, name: &str) -> bool {
        self.vars.iter().any(|var| var.name == name)
    }

    pub(super) fn finish_receiver(&mut self) {
        self.receiver_len = self.vars.len();
    }
}

impl Parser {
    pub(super) fn gen_inputs(&self) -> Inputs {
        Inputs {
            first_use: self.type_uses.len(),
            ..Inputs::default()
        }
    }

    pub(super) fn at_gen(&self) -> bool {
        matches!(&self.peek().kind, TokenKind::Ident(s) if s == "gen")
            && matches!(self.peek_at(1).kind, TokenKind::LBracket)
    }

    // `fn gen[T](...)` still declares a free function. Look past the whole
    // bracket group (including nested protocol arguments) before committing.
    pub(super) fn at_gen_receiver(&self) -> bool {
        if !self.at_gen() {
            return false;
        }
        let mut depth = 0;
        for (i, tok) in self.tokens[self.pos + 1..].iter().enumerate() {
            match tok.kind {
                TokenKind::LBracket => depth += 1,
                TokenKind::RBracket => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(
                            self.peek_at(i + 2).kind,
                            TokenKind::At
                                | TokenKind::Dot
                                | TokenKind::KwMut
                                | TokenKind::KwConsume
                        );
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn gen_head(
        &mut self,
        result: bool,
    ) -> Result<(Span, Option<String>, Vec<TypeRef>), Diagnostic> {
        let start = self.bump().span;
        self.expect(&TokenKind::LBracket)?;
        self.skip_newlines();
        let mut name = None;
        if let TokenKind::Ident(id) = &self.peek().kind {
            if matches!(self.peek_at(1).kind, TokenKind::Ident(_))
                || ((letter(id) || crate::types::reserved_names::reserved_prefix(id).is_some())
                    && matches!(
                        self.peek_at(1).kind,
                        TokenKind::RBracket | TokenKind::Newline
                    ))
            {
                if result {
                    return Err(Diagnostic::new(
                        format!("[E_GEN_RESULT_NAME] a result cannot introduce `{id}`. Declare it in the generic list or on an input and return `{id}`, or write `-> gen[View]` for a hidden result"),
                        self.peek().span,
                    ));
                }
                check_name(id, self.peek().span)?;
                name = Some(self.parse_ident()?.0);
                self.skip_newlines();
            }
        }
        let mut bounds = Vec::new();
        if name.is_none() || !matches!(self.peek().kind, TokenKind::RBracket) {
            bounds.push(self.parse_type()?);
            while !result && self.eat(&TokenKind::Plus).is_some() {
                self.skip_newlines();
                bounds.push(self.parse_type()?);
            }
        }
        self.skip_newlines();
        let end = self.expect(&TokenKind::RBracket).map_err(|error| {
            Diagnostic::new(format!("[E_PARSE] {} to close `gen[...]`", error.message), error.span)
        })?.span;
        Ok((start.merge(end), name, bounds))
    }

    /// Keep differently constrained anonymous receivers in distinct method
    /// families. The ordinal still keeps same-bound inputs independent within
    /// a signature, and equivalent bound lists keep the same duplicate key.
    pub(super) fn anonymous_gen_name(index: usize, bounds: &[TypeRef]) -> String {
        use std::fmt::Write as _;

        let mut keys: Vec<String> = bounds.iter().map(crate::types::render_type_ref).collect();
        keys.sort_unstable();
        keys.dedup();
        let mut name = format!("__gen{index}");
        for key in keys {
            name.push('_');
            for byte in key.bytes() {
                write!(&mut name, "{byte:02x}").expect("writing to a String cannot fail");
            }
        }
        name
    }

    pub(super) fn gen_input(&mut self, inputs: &mut Inputs) -> Result<(String, Span), Diagnostic> {
        let first_bound_use = self.type_uses.len();
        let (span, name, bounds) = self.gen_head(false)?;
        let anonymous = name.is_none();
        let name = name.unwrap_or_else(|| Self::anonymous_gen_name(inputs.vars.len(), &bounds));
        let mut var = GenericParam::unbounded(name.clone(), span);
        var.origin = if anonymous {
            GenericOrigin::AnonymousInput
        } else {
            GenericOrigin::NamedInput
        };
        var.bounds = bounds;
        var.bound_type_parameters = self.bound_type_parameters_since(first_bound_use);
        inputs.vars.push(var);
        Ok((name, span))
    }

    pub(super) fn bound_type_parameters_since(&self, first_use: usize) -> Vec<String> {
        let mut names: Vec<_> = self.type_uses[first_use..].iter()
            .map(|&(name, _)| char::from(name).to_string()).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    pub(super) fn parse_decl_result(&mut self) -> Result<TypeRef, Diagnostic> {
        if !self.at_gen() {
            return self.parse_type();
        }
        let (span, _, generics) = self.gen_head(true)?;
        Ok(TypeRef::Named {
            path: vec!["gen".into()],
            generics,
            span,
        })
    }

    // Only references parsed as types participate. In particular variable
    // names, field names, strings and comments never suppress the warning.
    pub(super) fn record_type_use(&mut self, path: &[String], span: Span) {
        if let [name] = path {
            if letter(name) {
                self.type_uses.push((name.as_bytes()[0], span));
            }
        }
    }

    pub(super) fn collect_input_typevars(ty: &TypeRef, out: &mut Vec<(String, Span)>) {
        // D514 only reserves single letters for implicit input declarations.
        // The legacy carrier collector also recognizes two-letter names.
        Self::collect_free_typevars(ty, out);
        out.retain(|(name, _)| letter(name));
    }

    pub(super) fn finish_inputs(
        &mut self,
        inputs: Inputs,
        generics: &mut Vec<GenericParam>,
        receiver: Option<&Receiver>,
        ordinary_inputs: Vec<(String, Span)>,
        input_effects: &[(String, Span)],
    ) -> Result<(), Diagnostic> {
        let uses = &self.type_uses[inputs.first_use..];
        let mut receiver_names = Vec::new();
        if let Some(recv) = receiver {
            match &recv.receiver_ty {
                Some(ty @ (TypeRef::Tuple(..) | TypeRef::Array(..))) => {
                    Self::collect_input_typevars(ty, &mut receiver_names);
                }
                None if letter(&recv.type_name) => {
                    receiver_names.push((recv.type_name.clone(), recv.span));
                }
                _ => {}
            }
        }

        // A lowered gen[T] node is already a declaration. Merge ordinary
        // occurrences with inline declarations in source order, preserving
        // list parameters' precedence and the call slots of named inputs.
        let mut declarations: Vec<_> = inputs.vars.iter().enumerate()
            .map(|(i, var)| (var.clone(), i < inputs.receiver_len, true))
            .collect();
        for (names, recv) in [(receiver_names, true), (ordinary_inputs, false)] {
            for (name, span) in names {
                if inputs.vars.iter().any(|var| var.span == span && var.name == name) {
                    continue;
                }
                let mut var = GenericParam::unbounded(name, span);
                var.origin = GenericOrigin::NamedInput;
                var.effects_bound = !recv && input_effects.iter().any(|(name, _)| name == &var.name);
                declarations.push((var, recv, false));
            }
        }
        declarations.sort_by_key(|(var, _, _)| var.span.start);

        let mut inferred: Vec<GenericParam> = Vec::new();
        for (mut var, recv, inline) in declarations {
            let name = &var.name;
            let bound = generics.iter().chain(&inferred).any(|g| g.name == *name)
                || receiver.is_some_and(|r| r.generics.iter().any(|ty| {
                    matches!(ty, TypeRef::Named { path, .. } if path.as_slice() == [name.as_str()])
                }));
            if !inline && bound {
                continue;
            }
            if inline && !var.is_anonymous_input() {
                if bound {
                    return Err(Diagnostic::new(format!(
                        "[E_GEN_REDECLARED] generic parameter `{name}` is already declared. Use `{name}` here"), var.span));
                }
                if let Some((_, span)) = uses.iter().find(|(c, _)| *c == name.as_bytes()[0]) {
                    if span.start < var.span.start {
                        return Err(Diagnostic::new(format!(
                            "[E_GEN_FORWARD] `{name}` is referenced in a bound before its declaration. Declare it in the generic list or introduce it on an earlier input (D514)"), *span));
                    }
                } else if let (Some(first), Some(last)) = (var.bounds.first(), var.bounds.last()) {
                    let bound = self.src_substring(first.span().merge(last.span()));
                    let replacement = format!("gen[{bound}]");
                    self.warnings.push(Diagnostic::new(format!(
                        "[W_GEN_UNUSED_NAME] generic name `{name}` is unused. Write `{replacement}` instead"), var.span)
                        .with_suggestion(Suggestion {
                            message: "Remove the unused generic name".into(), span: var.span,
                            replacement,
                            // A named input may have explicit callers outside this file.
                            applicability: if recv { Applicability::MachineApplicable } else { Applicability::MaybeIncorrect },
                        }));
                }
            }
            if recv {
                var.origin = if receiver.is_some_and(|r| matches!(r.receiver_ty, Some(TypeRef::Array(..)))) {
                    GenericOrigin::SliceElement
                } else {
                    GenericOrigin::Receiver
                };
            }
            if recv || var.is_anonymous_input() {
                inferred.push(var);
            } else {
                generics.push(var);
            }
        }
        generics.extend(inferred);
        self.type_uses.truncate(inputs.first_use);
        Ok(())
    }
}

impl Parser {
    /// D514. Read binders in receiver order. The prefix order can differ,
    /// e.g. `fn[K, T From[K]] T`. Only the first occurrence declares a name.
    pub(super) fn receiver_prefix_error(
        &self,
        prefix: &[GenericParam],
        receiver: &Receiver,
        lbracket: Span,
    ) -> Option<Diagnostic> {
        use crate::types::reserved_names::{reserved_name_diagnostic, reserved_prefix};

        if !matches!(receiver.receiver_ty, Some(TypeRef::Tuple(..) | TypeRef::Array(..)))
            && !(letter(&receiver.type_name) && receiver.generics.is_empty())
        {
            return None;
        }
        if let Some(param) = prefix.iter().find(|p| reserved_prefix(&p.name).is_some()) {
            let at = Span { end: param.span.start + param.name.len(), ..param.span };
            return Some(reserved_name_diagnostic(&param.name, "generic parameter", at));
        }

        fn render(ty: &TypeRef, declare: &mut impl FnMut(&str) -> String) -> String {
            match ty {
                TypeRef::Array(elem, _) => format!("[]{}", render(elem, declare)),
                TypeRef::Tuple(items, _) => {
                    let parts: Vec<_> = items.iter().map(|t| render(t, declare)).collect();
                    format!("({})", parts.join(", "))
                }
                TypeRef::Named { path, generics, .. } if path.len() == 1 && generics.is_empty() =>
                    declare(&path[0]),
                _ => crate::types::render_type_ref(ty),
            }
        }

        let spelling = |p: &GenericParam| {
            let source = self.src_substring(p.span);
            if !source.is_empty() {
                return source.to_owned();
            }
            let bounds: Vec<_> = p.bounds.iter().map(crate::types::render_type_ref).collect();
            if bounds.is_empty() { p.name.clone() }
            else { format!("{} {}", p.name, bounds.join(" + ")) }
        };
        let mut used = std::collections::HashSet::new();
        let mut in_bounds = std::collections::HashSet::new();
        let mut declare = |name: &str| {
            let Some(p) = prefix.iter().find(|p| p.name == name) else {
                return name.to_owned();
            };
            // A name already mentioned by an earlier element's constraint
            // cannot be introduced by a later inline binder (E_GEN_FORWARD).
            // Leave it in the explicit list, where D72 allows both orders.
            if in_bounds.contains(&p.name.as_bytes()[0]) || !used.insert(p.name.as_str()) {
                return name.to_owned();
            }
            for &(letter, at) in &self.type_uses {
                if p.span.start <= at.start && at.end <= p.span.end {
                    in_bounds.insert(letter);
                }
            }
            format!("gen[{}]", spelling(p))
        };
        let replacement = match &receiver.receiver_ty {
            Some(ty) => render(ty, &mut declare),
            None => declare(&receiver.type_name),
        };
        let mut message = format!(
            "[E_RETRACTED_RECEIVER_PREFIX] the generic prefix before a receiver is retracted (D514). \
             Declare parameters at their first use in the receiver type: `fn {replacement}`"
        );
        if used.len() != prefix.len() {
            let rest: Vec<_> = prefix.iter()
                .filter(|p| !used.contains(p.name.as_str()))
                .map(spelling)
                .collect();
            message.push_str(&format!(
                ". Keep the other parameters and their bounds in the method's own generic list: `[{}]`",
                rest.join(", "),
            ));
        }
        Some(Diagnostic::new(message, lbracket))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retraction_preserves_receiver_order_shape_and_bounds() {
        for (prefix, replacement) in [
            ("fn[T] T", "fn gen[T]"),
            ("fn[T Hash + Compare] T", "fn gen[T Hash + Compare]"),
            ("fn[K, T From[K]] T", "fn gen[T From[K]]"),
            ("fn[U Hash] [][]U", "fn [][]gen[U Hash]"),
            ("fn[T, U] (U, T)", "fn (gen[U], gen[T])"),
            ("fn[U Hash] (int, U, U)", "fn (int, gen[U Hash], U)"),
            ("fn[T From[K], K] (T, K)", "fn (gen[T From[K]], K)"),
            ("fn[K, T From[K]] (K, T)", "fn (gen[K], gen[T From[K]])"),
        ] {
            let src = format!("module p\nexport {prefix} @test_receiver() -> int => 1\n");
            let err = crate::parser::parse(&src).expect_err("old receiver prefix accepted");
            assert!(err.message.contains("[E_RETRACTED_RECEIVER_PREFIX]"), "{}", err.message);
            assert!(err.message.contains(&format!("`{replacement}`")), "{}", err.message);
            assert_eq!(err.span.start, src.find('[').unwrap());
            assert_eq!(err.span.end, err.span.start + 1);
            if matches!(prefix, "fn[K, T From[K]] T" | "fn[T From[K], K] (T, K)") {
                assert!(err.message.contains("other parameters"));
                assert!(err.message.contains("`[K]`"));
            }
        }
    }

    #[test]
    fn failed_receiver_does_not_bind_names_in_the_next_declaration() {
        let src = "fn (gen[T], gen[U) @broken() -> int => 0\nfn []gen[T] @ok() -> T => @[0]\n";
        let mut p = Parser::with_src(crate::lexer::lex(src).unwrap(), src.to_owned());
        let err = p.parse_item(&mut Vec::new()).unwrap_err();
        assert!(err.message.contains("[E_PARSE]"), "{}", err.message);
        // Resume at the next item, as an editor recovering from a parse error would.
        p.pos = p.tokens.iter().position(|t| t.span.start == src.find("fn []").unwrap()).unwrap();
        let Some(Item::Fn(f)) = p.parse_item(&mut Vec::new()).unwrap() else { panic!("expected method") };
        assert_eq!(f.generics.len(), 1);
        assert_eq!(f.generics[0].name, "T");
        assert_eq!(f.generics[0].origin, GenericOrigin::SliceElement);
    }
}
