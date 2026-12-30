//! Reuse an expression's outer parentheses as the C condition delimiters.

use std::borrow::Cow;

pub(super) fn condition(expr: &str) -> Cow<'_, str> {
    if has_outer_group(expr) {
        Cow::Borrowed(expr)
    } else {
        Cow::Owned(format!("({expr})"))
    }
}

fn has_outer_group(expr: &str) -> bool {
    if !expr.starts_with('(') || !expr.ends_with(')') {
        return false;
    }

    let mut depth = 0;
    let mut quote = None;
    let mut bytes = expr.bytes().enumerate().peekable();
    while let Some((index, byte)) = bytes.next() {
        if let Some(delimiter) = quote {
            if byte == b'\\' {
                bytes.next();
            } else if byte == delimiter {
                quote = None;
            }
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'/' if matches!(bytes.peek(), Some((_, b'/' | b'*'))) => return false,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return index + 1 == expr.len();
                }
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::condition;

    #[test]
    fn reuses_only_a_complete_outer_group() {
        assert_eq!(condition("(a == b)"), "(a == b)");
        assert_eq!(condition("((a || b) && c)"), "((a || b) && c)");
        assert_eq!(condition("(a) || (b)"), "((a) || (b))");
        assert_eq!(condition("(int) f(x)"), "((int) f(x))");
        assert_eq!(condition("f(x)"), "(f(x))");
        assert_eq!(condition(r#"(f(")\\"))"#), r#"(f(")\\"))"#);
        assert_eq!(condition("(ch == ')')"), "(ch == ')')");
        assert_eq!(condition("(a /* ( */ == b)"), "((a /* ( */ == b))");
    }
}
