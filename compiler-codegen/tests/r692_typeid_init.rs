//! #692, #2325: initializing the TypeId lookup must not rewrite string constants.
use nova_codegen::{codegen::CEmitter, lexer::lex, parser::Parser};

fn check_literal(marker: &'static str, registered: bool) {
    // The prelude's deadline error is registered during finalization.
    let extra = if registered {
        "type TimeoutError { deadline_ns int }"
    } else {
        ""
    };
    std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(move || {
            let source = format!(
                r#"
module marker
const MARKER str = "{marker}"
{extra}
fn main() Io -> () {{
    panic(MARKER)
}}
"#
            );
            let tokens = lex(&source).unwrap();
            let module = Parser::new(tokens).parse_module().unwrap();
            let (c, _) = CEmitter::new().emit_module(&module).unwrap();
            assert_eq!(c.contains("#define NOVA_TID_USER_"), registered);
            let arm = c.find("nova_runtime_auto_arm();").unwrap();
            let init = c.find("nova_user_type_lookup = nova_typeid_user_name;");
            assert_eq!(init.is_some(), registered);
            assert!(c.find("nova_init_user_types();").unwrap() < arm);
            assert!(
                c.contains(&format!("\"{marker}\"")),
                "literal was rewritten"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn empty_registry() {
    check_literal("/*__TYPEID_INIT__*/", false);
}

#[test]
fn user_type() {
    check_literal("/*__TYPEID_INIT__*/", true);
}

#[test]
fn defines_literal_empty_registry() {
    check_literal("/*__TYPEID_DEFINES__*/", false);
}

#[test]
fn defines_literal_user_type() {
    check_literal("/*__TYPEID_DEFINES__*/", true);
}
