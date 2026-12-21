//! D514. A receiver edit is confined to the indicated declaration. Reconstruct
//! it from the current text and compare it with the diagnostic before editing.

use super::{make_action, single_edit, CodeAction, CodeActionKind, Diagnostic, Range, Rope};
use crate::diagnostic_mapping::{byte_offset_to_position, position_to_byte_offset};
use tower_lsp::lsp_types::Url;

// Keep the full source spelling of each binder, including applied bounds.
// Taking its slot declares it exactly once, in receiver order.
#[derive(Default)]
struct Binders<'a>([Option<&'a str>; 26]);

fn index(word: &str) -> Option<usize> {
    let [letter @ b'A'..=b'Z'] = word.as_bytes() else {
        return None;
    };
    Some((letter - b'A') as usize)
}

impl<'a> Binders<'a> {
    fn add(&mut self, spelling: &'a str) -> Option<()> {
        let name = spelling.split_whitespace().next()?;
        self.0[index(name)?]
            .replace(spelling)
            .is_none()
            .then_some(())
    }

    fn prefix(&mut self, text: &'a str) -> Option<&'a str> {
        let mut depth = 0usize;
        let mut start = 1;
        for (i, c) in text.strip_prefix('[')?.char_indices() {
            let i = i + 1;
            match c {
                '[' => depth += 1,
                ',' | ']' if depth == 0 => {
                    self.add(text[start..i].trim())?;
                    if c == ']' {
                        return Some(text[i + 1..].trim_start());
                    }
                    start = i + 1;
                }
                ']' => depth -= 1,
                '/' | '"' | '\'' | '`' => return None,
                _ => {}
            }
        }
        None
    }

    // D296 requires a text-only action. Limit the descent even for incomplete
    // input and leave unfamiliar type forms for the user to migrate.
    fn render(&mut self, cursor: &mut &str, mut depth: usize) -> Option<String> {
        let mut out = String::new();
        while let Some(rest) = cursor.strip_prefix("[]") {
            depth = depth.checked_sub(1)?;
            *cursor = rest.trim_start();
            out.push_str("[]");
        }
        if let Some(rest) = cursor.strip_prefix('(') {
            let depth = depth.checked_sub(1)?;
            *cursor = rest.trim_start();
            out.push('(');
            out.push_str(&self.render(cursor, depth)?);
            let mut tuple = false;
            while let Some(rest) = cursor.trim_start().strip_prefix(',') {
                tuple = true;
                *cursor = rest.trim_start();
                out.push_str(", ");
                out.push_str(&self.render(cursor, depth)?);
            }
            if !tuple {
                return None;
            }
            *cursor = cursor.trim_start().strip_prefix(')')?;
            out.push(')');
        } else {
            let end = cursor.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')?;
            let (name, rest) = cursor.split_at(end);
            if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
                return None;
            }
            *cursor = rest;
            if let Some(spelling) = index(name).and_then(|i| self.0[i].take()) {
                out.push_str(&format!("gen[{spelling}]"));
            } else {
                out.push_str(name);
            }
        }
        Some(out)
    }
}

fn method_follows(rest: &str) -> bool {
    let rest = rest.trim_start();
    let marker = rest
        .strip_prefix("mut")
        .or_else(|| rest.strip_prefix("consume"))
        .unwrap_or(rest)
        .trim_start();
    marker
        .strip_prefix(['@', '.'])
        .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'))
}

pub(super) fn fix(
    uri: &Url,
    src: &str,
    rope: &Rope,
    diag: &Diagnostic,
    code: &str,
) -> Option<CodeAction> {
    let pos = diag.range.start;
    let anchor = position_to_byte_offset(rope, pos.line, pos.character);
    if byte_offset_to_position(rope, anchor) != pos {
        return None;
    }
    let start = rope.try_line_to_byte(pos.line as usize).ok()?;
    let line = src.get(start..)?.lines().next()?;
    let (before, header) = line.split_once("fn")?;
    if !before
        .split_whitespace()
        .all(|s| matches!(s, "export" | "unsafe"))
        || (!before.is_empty() && !before.ends_with(char::is_whitespace))
    {
        return None;
    }
    let fn_start = start + before.len();
    let fn_end = fn_start + 2;
    let msg = diag.message.as_str();
    let quoted = |prefix| {
        msg.split_once(prefix)?
            .1
            .split_once('`')
            .map(|(value, _)| value)
    };
    let mut names = Binders::default();
    let retracted = code == "E_RETRACTED_RECEIVER_PREFIX";
    let (mut cursor, expected) = if retracted {
        // Moving remaining parameters into the method list needs a separate
        // signature edit. Never discard such declarations.
        if msg.contains("Keep the other parameters") || anchor != fn_end {
            return None;
        }
        (names.prefix(header)?, Some(quoted("receiver type: `fn ")?))
    } else {
        let receiver = header.trim_start();
        if receiver == header {
            return None;
        }
        let at = start + line.len() - receiver.len();
        let mut legacy = false;
        let expected = if let Some(list) = msg.split_once("Write ") {
            if !receiver.starts_with('(') {
                return None;
            }
            for name in list.1.split_once(" at their")?.0.split(", ") {
                names.add(name.strip_prefix("`gen[")?.strip_suffix("]`")?)?;
            }
            None
        } else if let Some(name) = quoted("undeclared element parameter `")
            .or_else(|| quoted("undeclared receiver parameter `"))
        {
            names.add(name)?;
            Some(quoted("with `fn ")?)
        } else {
            // Older clients can still carry Plan 101 diagnostics anchored at fn.
            legacy = true;
            let old = quoted("`fn ")?.split_whitespace().next()?;
            let (dims, name) = match old.strip_prefix("[]{") {
                Some(n) => ("[]", n.strip_suffix('}')?),
                None => ("", old),
            };
            names.add(name)?;
            if !receiver.starts_with(&format!("{dims}{name}")) {
                return None;
            }
            None
        };
        if anchor != at && !(legacy && anchor == fn_start) {
            return None;
        }
        (receiver, expected)
    };
    let edit_start = if retracted {
        fn_end
    } else {
        start + line.len() - cursor.len()
    };
    let replacement = names.render(&mut cursor, 16)?;
    if names.0.iter().any(Option::is_some)
        || expected.is_some_and(|text| text != replacement)
        || !method_follows(cursor)
    {
        return None;
    }
    let range = Range {
        start: byte_offset_to_position(rope, edit_start),
        end: byte_offset_to_position(rope, start + line.len() - cursor.len()),
    };
    let title = format!("Declare parameters in `fn {replacement}`");
    let text = if retracted {
        format!(" {replacement}")
    } else {
        replacement
    };
    Some(make_action(
        &title,
        CodeActionKind::QUICKFIX,
        single_edit(uri, range, text),
        diag,
        true,
    ))
}
