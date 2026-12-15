//! #692: initializing the TypeId lookup must not rewrite string constants.
use nova_codegen::{codegen::CEmitter, lexer::lex, parser::Parser};

fn check_literal(extra: &'static str, registered: bool) {
    std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(move || {
            let source = format!(
                r#"
module marker
const MARKER str = "/*__TYPEID_INIT__*/"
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
                c.contains("\"/*__TYPEID_INIT__*/\""),
                "literal was rewritten"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn empty_registry() {
    check_literal("", false);
}

#[test]
fn user_type() {
    // The prelude's deadline error is registered during finalization.
    check_literal("type TimeoutError { deadline_ns int }", true);
}
