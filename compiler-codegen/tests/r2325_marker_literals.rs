//! #2325: finalization must leave constants alone, including markers
//! that precede their actual insertion point in the emitted C.
use nova_codegen::{codegen::CEmitter, lexer::lex, parser::Parser};
use std::fmt::Write;

#[test]
fn markers_in_string_constants() {
    const MARKERS: [&str; 24] = [
        "/*__BUILTIN_SUM_METHOD_FWD_DECLS__*/",
        "/*__CALLERLOC_STATICS__*/",
        "/*__EFFECT_COUNT_MARKER__*/",
        "/*__EXTERN_FN_PROTOS__*/",
        "/*__GENERIC_TYPE_DEFS__*/",
        "/*__INTERNED_STR_LITERALS__*/",
        "/*__LEGACY_TUPLE_TYPEDEFS__*/",
        "/*__MONO_FIXARR_TYPEDEFS__*/",
        "/*__MONO_FWD_DECLS__*/",
        "/*__MONO_TUPLE_TYPEDEFS__*/",
        "/*__NOVAOPT_EQ_FNS__*/",
        "/*__NOVAOPT_TYPEDEFS__*/",
        "/*__NOVAOPT_VR_TYPEDEFS__*/",
        "/*__NOVARES_TYPEDEFS__*/",
        "/*__NOVARES_VR_TYPEDEFS__*/",
        "/*__PER_E_FAIL_DECLS__*/",
        "/*__SCOPE_TIMEOUT_IMPL__*/",
        "/*__SCOPE_TIMEOUT_INIT__*/",
        "/*__STRUCT_EQ_PROTOS__*/",
        "/*__SUPERVISOR_DECIDE_IMPL__*/",
        "/*__SUPERVISOR_DECIDE_INIT__*/",
        "/*__USER_TYPE_FWD_DECLS__*/",
        "/*__VALUE_RECORD_DEFS__*/",
        "/*__VR_UEQ_PROTOS__*/",
    ];
    std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(|| {
            let mut source = String::from("module markers\n");
            for (i, marker) in MARKERS.iter().enumerate() {
                writeln!(source, r#"const M{i} str = "{marker}""#).unwrap();
            }
            source.push_str("fn main() Io -> () {\n");
            for i in 0..MARKERS.len() {
                writeln!(source, "    assert(true, M{i})").unwrap();
            }
            source.push_str("}\n");
            let tokens = lex(&source).unwrap();
            let module = Parser::new(tokens).parse_module().unwrap();
            let (c, _) = CEmitter::new().emit_module(&module).unwrap();
            let mut lost = Vec::new();
            for (i, marker) in MARKERS.iter().enumerate() {
                let prefix = format!("M{i} = {{(const uint8_t*)");
                let (_, value) = c.split_once(&prefix).expect("constant was not emitted");
                if !value.starts_with(&format!("\"{marker}\" , {}}};", marker.len())) {
                    lost.push(marker);
                }
            }
            assert!(
                lost.is_empty(),
                "{} literals rewritten: {lost:?}",
                lost.len()
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
