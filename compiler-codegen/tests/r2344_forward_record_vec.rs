//! #2344: record declaration order must not change a vector field's C type.
use nova_codegen::{codegen::CEmitter, lexer::lex, parser::Parser};

#[test]
fn vector_field_preserves_forward_declared_element() {
    let owner = "type Holder { items []Later }";
    let element = "type Later { label str }";
    for (first, second) in [(element, owner), (owner, element)] {
        let src = format!("module probe\n{first}\n{second}\nfn main() {{}}\n");
        let module = Parser::new(lex(&src).unwrap()).parse_module().unwrap();
        let (c, _) = CEmitter::new().emit_module(&module).unwrap();
        let field = c.lines().find(|line| line.ends_with(" items;")).unwrap();
        assert_eq!(field.trim(), "Nova_Vec____Nova_Later_p* items;", "{src}");
    }
}
