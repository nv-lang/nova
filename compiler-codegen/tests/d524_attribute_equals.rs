//! D524 section 5: where the refusal of the former spelling stands and what it
//! replaces. The runner of fixtures pins the line of an error only; the sign
//! `=` itself, the notes of the other signs of one application and the
//! replacement are checked here, on the parser.

use nova_codegen::diag::Applicability;
use nova_codegen::parser::parse;

const HEAD: &str = "module p\n\n#attr(field)\nexport type Ui {\n    label str = \"\"\n    hidden bool = false\n    order int = 0\n}\n\n";

fn refusal(src: &str) -> nova_codegen::Diagnostic {
    parse(src).expect_err("the former spelling is refused")
}

/// Runs on a thread with a guaranteed stack, as the other tests of the crate do.
fn on_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("join")
}

/// The error is on a `=`, its notes are on the other `=` in the order of the
/// text, and every position carries the replacement `:`.
fn check(src: &'static str, equals: usize) {
    let d = refusal(src);
    assert!(d.message.starts_with("[E_ATTR_ARGUMENT_EQUALS]"), "{}", d.message);
    assert_eq!(&src[d.span.start..d.span.end], "=", "the error stands on the sign");
    assert_eq!(d.notes.len(), equals - 1, "one error, the rest are its notes");
    // only the application: the defaults of the declaration (` = ""`) are not arguments
    let app = src.strip_prefix(HEAD).unwrap_or(src);
    let base = src.len() - app.len();
    let signs: Vec<(usize, usize)> = app.match_indices(" = ").map(|(i, _)| (base + i + 1, base + i + 2)).collect();
    assert_eq!(signs.len(), equals, "the application has that many old spellings");
    let all = std::iter::once((d.span.start, d.span.end))
        .chain(d.notes.iter().map(|n| (n.span.expect("a note on a sign").start, n.span.expect("a note on a sign").end)))
        .collect::<Vec<_>>();
    assert_eq!(all, signs, "the error and its notes are the `=` of the application, in the order of the text");
    let s = d.suggestion.expect("a replacement");
    assert_eq!((s.span.start, s.span.end), (d.span.start, d.span.end));
    assert_eq!(s.replacement, ":");
    assert_eq!(s.applicability, Applicability::MachineApplicable);
    for n in &d.notes {
        assert_eq!(n.message, d.message);
    }
}

#[test]
fn three_old_spellings_are_one_error_and_two_notes() {
    on_big_stack(|| {
        let src: &'static str = Box::leak(
            format!("{HEAD}type Task {{\n    #ui(order = 1, label = \"x\", hidden = true)\n    title str\n}}\n\nfn main() -> () {{}}\n").into_boxed_str(),
        );
        check(src, 3);
    });
}

#[test]
fn two_old_spellings_of_serde_and_of_the_module_attribute() {
    on_big_stack(|| {
        let serde: &'static str = Box::leak(
            format!("{HEAD}#serde(tag = \"t\", content = \"c\")\nexport type Ser {{\n    a int\n}}\n").into_boxed_str(),
        );
        check(serde, 2);
        let budget: &'static str = Box::leak(
            String::from("#proof_budget(timeout_ms = 5000, vc_count_max = 100)\nmodule p\n\nfn main() -> () {}\n").into_boxed_str(),
        );
        check(budget, 2);
    });
}

#[test]
fn the_replacements_make_the_application_parse() {
    on_big_stack(|| {
        let src = format!("{HEAD}type Task {{\n    #ui(order = 1, label = \"x\", hidden = true)\n    title str\n}}\n\nfn main() -> () {{}}\n");
        let d = refusal(&src);
        let mut fixed = src.clone();
        let mut at = (d.span.start, d.span.end);
        for _ in 0..3 {
            assert_eq!(&fixed[at.0..at.1], "=");
            fixed.replace_range(at.0..at.1, ":");
            match parse(&fixed) {
                Ok(_) => break,
                Err(next) => {
                    assert!(next.message.starts_with("[E_ATTR_ARGUMENT_EQUALS]"));
                    assert_eq!(&fixed[next.span.start..next.span.end], "=");
                    at = (next.span.start, next.span.end);
                }
            }
        }
        assert!(parse(&fixed).is_ok(), "after the replacement: {fixed}");
        assert_eq!(fixed.matches(':').count() - src.matches(':').count(), 3);
    });
}

#[test]
fn a_key_of_since_is_removed_by_the_replacement() {
    on_big_stack(|| {
        let src = "module p\n\n#since(version = \"1.0\")\nexport type T {\n    a int\n}\n";
        let d = refusal(src);
        assert_eq!(&src[d.span.start..d.span.end], "=");
        let s = d.suggestion.expect("a replacement");
        assert_eq!(&src[s.span.start..s.span.end], "version =", "the replacement removes the key and its sign");
        assert_eq!(s.replacement, "");
        let mut fixed = src.to_string();
        fixed.replace_range(s.span.start..s.span.end, "");   // the replacement over its own span
        let again = parse(&fixed);
        assert!(again.is_ok(), "{fixed} :: {:?}", again.err().map(|d| d.message));
    });
}
