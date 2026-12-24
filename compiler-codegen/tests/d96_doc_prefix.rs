//! D96 as amended (2026-12-24): the doc-comment blocks of one declaration's
//! prefix are one text, in the order of the source, whatever blank lines and
//! directives stand between them. The fixture `d96_doc_after_attrs.nv` only
//! compiles; the texts are checked here, in the JSON of `nova doc`.

use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("compiler-codegen has parent")
        .join("spec_tests/conformance/standalone/d96_doc_after_attrs.nv")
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

/// (name, summary, description) of every documented type of the fixture.
fn documented() -> Vec<(String, Option<String>, Option<String>)> {
    let path = fixture();
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let mut module = nova_codegen::parser::parse(&src)
        .unwrap_or_else(|d| panic!("parse {}: {}", path.display(), d.message));
    let _ = nova_codegen::types::check_module(&module);
    nova_codegen::types::infer_effects(&mut module);
    let mut tree = nova_codegen::doc::build(&module);
    nova_codegen::doc::strip_private(&mut tree);
    let mut out = Vec::new();
    fn walk_module(m: &nova_codegen::doc::doctree::DocModule, out: &mut Vec<(String, Option<String>, Option<String>)>) {
        for item in &m.items {
            out.push((item.name.clone(), item.summary.clone(), item.description.clone()));
        }
    }
    for m in &tree.modules {
        walk_module(m, &mut out);
    }
    out
}

#[test]
fn four_blank_line_combinations_keep_the_order_and_add_no_line() {
    on_big_stack(|| {
        let docs = documented();
        let of = |name: &str| {
            docs.iter()
                .find(|(n, _, _)| n == name)
                .unwrap_or_else(|| panic!("{name} is not documented: {:?}", docs.iter().map(|d| &d.0).collect::<Vec<_>>()))
        };
        // summary = the first sentence, description = the rest, in the order written
        for name in ["Blank0", "Blank1", "Blank2", "Blank3"] {
            let (_, summary, description) = of(name);
            assert_eq!(summary.as_deref(), Some("before the directive."), "{name}");
            assert_eq!(description.as_deref(), Some("after the directive."), "{name}: a blank line of the source adds no line");
        }
        let (_, summary, description) = of("Between");
        assert_eq!(summary.as_deref(), Some("before both."));
        assert_eq!(description.as_deref(), Some("between both.\nafter both."));
    });
}

#[test]
fn the_declaration_and_the_application_of_an_attribute_and_the_summary() {
    on_big_stack(|| {
        let docs = documented();
        let of = |name: &str| docs.iter().find(|(n, _, _)| n == name).unwrap_or_else(|| panic!("{name} is not documented"));
        let (_, summary, description) = of("DeclBefore");
        assert_eq!((summary.as_deref(), description.as_deref()), (Some("before the declaration of an attribute."), None));
        let (_, summary, description) = of("DeclAfter");
        assert_eq!((summary.as_deref(), description.as_deref()), (Some("after the declaration of an attribute."), None));
        // D105: the summary replaces the first sentence wherever the attribute stands;
        // the description keeps the rest of the text after that sentence, as before
        let of = |name: &str| docs.iter().find(|(n, _, _)| n == name).unwrap_or_else(|| panic!("{name} is not documented"));
        let (_, summary, description) = of("SummaryBefore");
        assert_eq!((summary.as_deref(), description.as_deref()), (Some("A summary written before the comment."), Some("More.")));
        let (_, summary, description) = of("SummaryAfter");
        assert_eq!((summary.as_deref(), description.as_deref()), (Some("A summary written after the comment."), Some("More.")));
        // an application of an attribute between two doc lines of a function
        let (_, summary, _) = of("go");
        assert_eq!(summary.as_deref(), Some("after the directive, before the application."));
    });
}
