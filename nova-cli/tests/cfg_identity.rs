use nova_codegen::parser::parse;

#[test]
fn inactive_functions_retain_their_source_identity() {
    let source = r#"module probe
type Box { x int }
#cfg(os.windows && !os.windows)
fn read() -> int => missing()
#cfg(os.windows && !os.windows)
fn Box @read() -> int => missing()
#cfg(os.windows && !os.windows)
fn Box.new() -> int => missing()
fn read() -> int => 42
"#;
    let m = parse(source).unwrap();
    assert_eq!(m.items.len(), 2);
    let fs = &m.inactive_functions;
    assert_eq!(fs.len(), 3);
    assert!(fs[0].1.receiver.is_none());
    assert!(fs[1].1.receiver.is_some());
    assert!(fs
        .windows(2)
        .all(|pair| pair[0].1.span.start < pair[1].1.span.start));
    assert!(parse(&source.replace("missing()", "missing(")).is_err());
}

#[test]
fn imported_and_local_rows_keep_distinct_file_ids() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let path = root.join("spec_tests/conformance/r2352_identity/main.nv");
    let mut m = parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    nova_codegen::imports::resolve_imports_inline(&path, &mut m, root, &root.join("std")).unwrap();
    let rows: Vec<_> = m
        .peer_files
        .iter()
        .flat_map(|peer| {
            peer.inactive_functions
                .iter()
                .filter(|(_, f)| f.name == "pick")
                .map(move |(_, f)| {
                    assert_eq!(f.span.file_id, peer.file_id);
                    peer.file_id
                })
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0], rows[1]);
}
