//! D514 receiver edits are applied to the complete document.

use super::*;

/// The compiler's wording for an undeclared slice element parameter.
fn undeclared_element(dims: &str, name: &str) -> String {
    format!(
        "[E_UNDECLARED_TYPEVAR_IN_RECEIVER] undeclared element parameter `{name}`. \
         Declare it in the receiver type with `fn {dims}gen[{name}]` (D514)"
    )
}

/// The compiler's wording for an undeclared tuple receiver parameter.
fn undeclared_tuple(names: &[&str]) -> String {
    let listed = names.iter().map(|n| format!("`gen[{n}]`")).collect::<Vec<_>>().join(", ");
    format!(
        "[E_UNDECLARED_TYPEVAR_IN_RECEIVER] the tuple receiver of `@swap` uses \
         undeclared parameters. Write {listed} at their respective first \
         occurrences, then use the names alone (D514)"
    )
}

/// The compiler's wording for an undeclared bare receiver parameter.
fn undeclared_bare(name: &str) -> String {
    format!(
        "[E_BARE_TYPEVAR_NEEDS_PREFIX] undeclared receiver parameter `{name}`. \
         Declare it in the receiver type with `fn gen[{name}]` (D514)"
    )
}

/// The optional tail reports declarations still needed in the method list.
fn retracted(replacement: &str, tail: Option<&str>) -> String {
    let mut msg = format!(
        "[E_RETRACTED_RECEIVER_PREFIX] the generic prefix before a receiver is retracted (D514). \
         Declare parameters at their first use in the receiver type: `fn {replacement}`"
    );
    if let Some(tail) = tail {
        msg.push_str(tail);
    }
    msg
}

/// A diagnostic over `src[start..end]` (bytes), as the compiler maps it.
fn diag_bytes(code: &str, msg: String, rope: &Rope, start: usize, end: usize) -> Diagnostic {
    let to = |byte| crate::diagnostic_mapping::byte_offset_to_position(rope, byte);
    let mut diag = make_diag_with_code(code, &msg, 0, 0, 0);
    diag.range = Range { start: to(start), end: to(end) };
    diag
}

/// A diagnostic for the byte range of `part` in `src` (its first
/// occurrence).
fn diag_at(code: &str, msg: String, src: &str, rope: &Rope, part: &str) -> Diagnostic {
    let start = src.find(part).unwrap_or_else(|| panic!("{part:?} not in source"));
    diag_bytes(code, msg, rope, start, start + part.len())
}

/// Apply edits to the whole source, returning None when there is no action.
fn applied(src: &str, diag: &Diagnostic) -> Option<String> {
    use tower_lsp::lsp_types::CodeActionOrCommand;
    let rope = Rope::from_str(src);
    let actions = compute_code_actions(&uri(), src, &rope, std::slice::from_ref(diag));
    let CodeActionOrCommand::CodeAction(action) = actions.first()? else { panic!("expected a code action") };
    let edit = action.edit.as_ref().expect("the action carries an edit");
    let edits = edit.changes.as_ref().expect("changes")[&uri()].clone();
    // Edits do not overlap and are given from the start of the document.
    for pair in edits.windows(2) {
        assert!(pair[0].range.end <= pair[1].range.start, "overlapping edits");
    }
    let mut out = src.to_string();
    for e in edits.iter().rev() {
        let offset = |p: Position| crate::diagnostic_mapping::position_to_byte_offset(&rope, p.line, p.character);
        out.replace_range(offset(e.range.start)..offset(e.range.end), &e.new_text);
    }
    Some(out)
}

/// The source with `old` replaced by `new` once: the expected result.
fn expect(src: &str, old: &str, new: &str) -> String {
    let at = src.find(old).unwrap_or_else(|| panic!("{old:?} not in source"));
    format!("{}{}{}", &src[..at], new, &src[at + old.len()..])
}

const SLICE_METHOD: &str = "fn []T @map[U](f fn(T) -> U) -> []U => @";

#[test]
fn d514_retracted_bare_bounds_and_receiver_mode() {
    for (src, replacement, old, new) in [
        ("module p\nfn[T] T @id() -> T => @\n", "gen[T]", "fn[T] T", "fn gen[T]"),
        (
            "export fn[T Hash + Compare] T mut @m() -> int => 0\n",
            "gen[T Hash + Compare]",
            "fn[T Hash + Compare] T",
            "fn gen[T Hash + Compare]",
        ),
        ("fn[T] T consume @m() -> int => 0\n", "gen[T]", "fn[T] T", "fn gen[T]"),
        ("fn[T] T.m() -> int => 0\n", "gen[T]", "fn[T] T", "fn gen[T]"),
    ] {
        let rope = Rope::from_str(src);
        let msg = retracted(replacement, None);
        let diag = diag_at("E_RETRACTED_RECEIVER_PREFIX", msg, src, &rope, "[");
        assert_eq!(applied(src, &diag).as_deref(), Some(expect(src, old, new).as_str()), "{src}");
    }
}

#[test]
fn d514_retracted_slice_keeps_bounds_depth_and_method_list() {
    for (src, replacement, old, new) in [
        ("fn[T] []T @dedup() -> []T => @\n", "[]gen[T]", "fn[T] []T", "fn []gen[T]"),
        ("fn[T Hash] []T @dedup() -> []T => @\n", "[]gen[T Hash]", "fn[T Hash] []T", "fn []gen[T Hash]"),
        ("fn[U Hash] [][]U @m() -> int => 0\n", "[][]gen[U Hash]", "fn[U Hash] [][]U", "fn [][]gen[U Hash]"),
        ("#impl(View)\nfn[T] []T.m() -> int => 0\n", "[]gen[T]", "fn[T] []T", "fn []gen[T]"),
    ] {
        let rope = Rope::from_str(src);
        let msg = retracted(replacement, None);
        let diag = diag_at("E_RETRACTED_RECEIVER_PREFIX", msg, src, &rope, "[");
        assert_eq!(applied(src, &diag).as_deref(), Some(expect(src, old, new).as_str()), "{src}");
    }
    // The method's own list and parameters are not touched.
    let src = "export fn[T] []T @map[U](f fn(T) -> U) -> []U => @\n";
    let rope = Rope::from_str(src);
    let diag = diag_at("E_RETRACTED_RECEIVER_PREFIX", retracted("[]gen[T]", None), src, &rope, "[");
    let out = applied(src, &diag).expect("action");
    assert_eq!(out, "export fn []gen[T] @map[U](f fn(T) -> U) -> []U => @\n");
}

#[test]
fn d514_retracted_tuple_keeps_order_and_repeated_names() {
    for (src, replacement, new) in [
        ("fn[T, U] (T, U) @swap() -> (U, T) => (@1, @0)\n", "(gen[T], gen[U])", "fn (gen[T], gen[U])"),
        ("fn[T, U] (U, T) @swap() -> (U, T) => (@1, @0)\n", "(gen[U], gen[T])", "fn (gen[U], gen[T])"),
        ("fn[T, U] (U, T, U) @m() -> int => 0\n", "(gen[U], gen[T], U)", "fn (gen[U], gen[T], U)"),
        ("fn[T, U] (U, T) consume @m() -> int => 0\n", "(gen[U], gen[T])", "fn (gen[U], gen[T]) consume"),
        ("fn[U Hash] (int, U, U) @m() -> int => 0\n", "(int, gen[U Hash], U)", "fn (int, gen[U Hash], U)"),
        ("fn[K, T From[K]] (K, T) @m() -> int => 0\n", "(gen[K], gen[T From[K]])", "fn (gen[K], gen[T From[K]])"),
        ("fn[T Map[int, str]] (T, T) @m() -> int => 0\n", "(gen[T Map[int, str]], T)", "fn (gen[T Map[int, str]], T)"),
    ] {
        let rope = Rope::from_str(src);
        let diag = diag_at("E_RETRACTED_RECEIVER_PREFIX", retracted(replacement, None), src, &rope, "[");
        let at = src.find("@").unwrap();
        assert_eq!(applied(src, &diag).as_deref(), Some(format!("{new} {}", &src[at..]).as_str()), "{src}");
    }
}

#[test]
fn d514_retracted_leaves_the_rest_of_the_document_alone() {
    let src = "// fn[T] T was the old spelling\nfn[T] []T @m() -> int => 0\n// fn[T] T again\n";
    let second_line_at = src.find('\n').unwrap() + 1;
    let rope = Rope::from_str(src);
    let diag = diag_bytes(
        "E_RETRACTED_RECEIVER_PREFIX",
        retracted("[]gen[T]", None),
        &rope,
        second_line_at + src[second_line_at..].find("[T]").unwrap(),
        second_line_at + src[second_line_at..].find("[T]").unwrap() + 1,
    );
    assert_eq!(
        applied(src, &diag).as_deref(),
        Some("// fn[T] T was the old spelling\nfn []gen[T] @m() -> int => 0\n// fn[T] T again\n")
    );
}

#[test]
fn d514_retracted_not_auto_applicable() {
    let tail = ". Keep the other parameters and their bounds in the method's own generic list: `[K]`";
    let kept = "fn[K, T From[K]] T @m() -> int => 0\n";
    let cases: Vec<(&str, String, &str, &str)> = vec![
        // parameters stay for the method's own list
        (kept, retracted("gen[T From[K]]", Some(tail)), "[", "E_RETRACTED_RECEIVER_PREFIX"),
        // a name first mentioned inside another declaration's constraint
        (
            "fn[T From[K], K] (T, K) @m() -> int => 0\n",
            retracted("(gen[T From[K]], K)", Some(tail)),
            "[",
            "E_RETRACTED_RECEIVER_PREFIX",
        ),
        // the diagnostic names another receiver than the one in the source
        ("fn[T] T @m() -> int => 0\n", retracted("gen[U]", None), "[", "E_RETRACTED_RECEIVER_PREFIX"),
        // a multi-letter name is not a parameter (D30)
        ("fn[Tx] Tx @m() -> int => 0\n", retracted("gen[Tx]", None), "[", "E_RETRACTED_RECEIVER_PREFIX"),
        // the document changed since the diagnostic: the range is elsewhere
        ("fn[T] T @m() -> int => 0\n", retracted("gen[T]", None), "T @m", "E_RETRACTED_RECEIVER_PREFIX"),
        // the keyword is quoted, not declared
        ("// fn[T] T @m()\n", retracted("gen[T]", None), "[", "E_RETRACTED_RECEIVER_PREFIX"),
        ("s = \"fn[T] T @m()\"\n", retracted("gen[T]", None), "[", "E_RETRACTED_RECEIVER_PREFIX"),
        // a comment inside the prefix
        ("fn[T /*c*/] T @m() -> int => 0\n", retracted("gen[T]", None), "[", "E_RETRACTED_RECEIVER_PREFIX"),
    ];
    for (src, msg, at, code) in cases {
        let rope = Rope::from_str(src);
        let diag = diag_at(code, msg, src, &rope, at);
        assert!(applied(src, &diag).is_none(), "{src}");
    }
    // a prefix spread over two lines
    let src = "fn[T,\n U] (T, U) @m() -> int => 0\n";
    let rope = Rope::from_str(src);
    let diag = diag_at("E_RETRACTED_RECEIVER_PREFIX", retracted("(gen[T], gen[U])", None), src, &rope, "[");
    assert!(applied(src, &diag).is_none(), "{src}");
}

#[test]
fn d514_undeclared_slice_element() {
    for (src, dims, old, new) in [
        ("fn []T @m() -> T => @[0]\n", "[]", "[]T", "[]gen[T]"),
        ("fn [][]T @m() -> int => 0\n", "[][]", "[][]T", "[][]gen[T]"),
        ("export fn []T mut @m() -> int => 0\n", "[]", "[]T", "[]gen[T]"),
        ("fn []T.m() -> int => 0\n", "[]", "[]T", "[]gen[T]"),
        // An independent method parameter stays in its own list.
        ("export fn []T @m[U](x U) -> T => @[0]\n", "[]", "[]T", "[]gen[T]"),
        (SLICE_METHOD, "[]", "[]T", "[]gen[T]"),
    ] {
        let rope = Rope::from_str(src);
        let diag = diag_at("E_UNDECLARED_TYPEVAR_IN_RECEIVER", undeclared_element(dims, "T"), src, &rope, old);
        assert_eq!(applied(src, &diag).as_deref(), Some(expect(src, old, new).as_str()), "{src}");
    }
}

#[test]
fn d514_undeclared_tuple_parameters() {
    for (src, names, old, new) in [
        ("fn (T, U) @swap() -> (U, T) => (@1, @0)\n", vec!["T", "U"], "(T, U)", "(gen[T], gen[U])"),
        ("fn (U, T) @swap() -> (U, T) => (@1, @0)\n", vec!["T", "U"], "(U, T)", "(gen[U], gen[T])"),
        // a repeated name is declared at its first occurrence only
        ("fn (T, T) @m() -> T => @0\n", vec!["T"], "(T, T)", "(gen[T], T)"),
        ("fn (T, U, T) @m() -> int => 0\n", vec!["T", "U"], "(T, U, T)", "(gen[T], gen[U], T)"),
        ("fn (int, U) @m() -> U => @1\n", vec!["U"], "(int, U)", "(int, gen[U])"),
        ("fn (T,U) @m() -> int => 0\n", vec!["T", "U"], "(T,U)", "(gen[T], gen[U])"),
    ] {
        let rope = Rope::from_str(src);
        let diag = diag_at("E_UNDECLARED_TYPEVAR_IN_RECEIVER", undeclared_tuple(&names), src, &rope, old);
        assert_eq!(applied(src, &diag).as_deref(), Some(expect(src, old, new).as_str()), "{src}");
    }
}

#[test]
fn d514_undeclared_bare_receiver() {
    for msg in [undeclared_bare("T"), "[E_BARE_TYPEVAR_NEEDS_PREFIX] `fn T @bar` — T used bare".to_string()] {
        let src = "fn T @bar(self T) => ()\n";
        let rope = Rope::from_str(src);
        let diag = diag_at("E_BARE_TYPEVAR_NEEDS_PREFIX", msg.clone(), src, &rope, "T @bar");
        assert_eq!(applied(src, &diag).as_deref(), Some("fn gen[T] @bar(self T) => ()\n"), "{msg}");
    }
    let src = "export fn T consume @m() -> int => 0\n";
    let rope = Rope::from_str(src);
    let diag = diag_at("E_BARE_TYPEVAR_NEEDS_PREFIX", undeclared_bare("T"), src, &rope, "T consume");
    assert_eq!(applied(src, &diag).as_deref(), Some("export fn gen[T] consume @m() -> int => 0\n"));
}

#[test]
fn d514_undeclared_no_action_when_the_header_does_not_match() {
    let cases: Vec<(&str, String, &str)> = vec![
        // the message names a letter the receiver does not use
        ("fn []T @m() -> int => 0\n", undeclared_element("[]", "U"), "[]T"),
        // the receiver names a concrete type, not a parameter
        ("fn []u8 @m() -> int => 0\n", undeclared_element("[]", "T"), "[]u8"),
        ("fn foo @bar() => ()\n", undeclared_bare("foo"), "foo"),
        // the tuple message names a parameter the receiver lacks
        ("fn (T, int) @m() -> int => 0\n", undeclared_tuple(&["T", "U"]), "(T, int)"),
        // the document changed since the diagnostic
        ("fn []T @m() -> int => 0\n", undeclared_element("[]", "T"), "T @m"),
        ("fn T @bar(self T) => ()\n", undeclared_bare("T"), "T)"),
        // the keyword is quoted, not declared
        ("// fn []T @m()\n", undeclared_element("[]", "T"), "[]T"),
    ];
    for (src, msg, at) in cases {
        let code =
            if msg.contains("E_BARE") { "E_BARE_TYPEVAR_NEEDS_PREFIX" } else { "E_UNDECLARED_TYPEVAR_IN_RECEIVER" };
        let rope = Rope::from_str(src);
        let diag = diag_at(code, msg, src, &rope, at);
        assert!(applied(src, &diag).is_none(), "{src}");
    }
}

#[test]
fn d514_undeclared_old_wording_still_declares_in_place() {
    let src = "fn []T @foo(self []T) => ()\n";
    let rope = Rope::from_str(src);
    let msg = "[E_UNDECLARED_TYPEVAR_IN_RECEIVER] `fn []{T} @foo` — T not declared in generic prefix";
    let diag = diag_at("E_UNDECLARED_TYPEVAR_IN_RECEIVER", msg.to_string(), src, &rope, "[]T");
    assert_eq!(applied(src, &diag).as_deref(), Some("fn []gen[T] @foo(self []T) => ()\n"));
}

#[test]
fn d514_edits_are_utf16_positions() {
    // A non-ASCII line precedes the declaration: byte columns and UTF-16
    // columns differ from here on.
    let src = "// примет: \"…\" и emoji 😀\nfn[T Hash] []T @m() -> int => 0\n";
    let rope = Rope::from_str(src);
    let diag = diag_at("E_RETRACTED_RECEIVER_PREFIX", retracted("[]gen[T Hash]", None), src, &rope, "[");
    let out = applied(src, &diag).expect("action");
    assert_eq!(out, "// примет: \"…\" и emoji 😀\nfn []gen[T Hash] @m() -> int => 0\n");

    let actions = compute_code_actions(&uri(), src, &rope, &[diag]);
    let tower_lsp::lsp_types::CodeActionOrCommand::CodeAction(action) = &actions[0] else { panic!("action") };
    let edits = action.edit.as_ref().unwrap().changes.as_ref().unwrap()[&uri()].clone();
    // One edit from just past `fn` to the end of the receiver:
    // "fn[T Hash] []T" keeps its separating space.
    assert_eq!(edits.len(), 1);
    assert_eq!((edits[0].range.start.line, edits[0].range.start.character), (1, 2));
    assert_eq!((edits[0].range.end.line, edits[0].range.end.character), (1, 14));
    assert_eq!(edits[0].new_text, " []gen[T Hash]");
}

#[test]
fn d514_undeclared_edit_positions_from_the_receiver_range() {
    // "fn []T @m()": the receiver is line 0, characters 3..6.
    let src = "fn []T @m() -> T => @[0]\n";
    let rope = Rope::from_str(src);
    let diag = diag_at("E_UNDECLARED_TYPEVAR_IN_RECEIVER", undeclared_element("[]", "T"), src, &rope, "[]T");
    let out = applied(src, &diag).expect("action");
    assert_eq!(out, "fn []gen[T] @m() -> T => @[0]\n");
    let tower_lsp::lsp_types::CodeActionOrCommand::CodeAction(action) =
        &compute_code_actions(&uri(), src, &rope, &[diag])[0]
    else {
        panic!("action")
    };
    let edits = action.edit.as_ref().unwrap().changes.as_ref().unwrap()[&uri()].clone();
    assert_eq!(edits.len(), 1);
    assert_eq!((edits[0].range.start.line, edits[0].range.start.character), (0, 3));
    assert_eq!((edits[0].range.end.line, edits[0].range.end.character), (0, 6));
    assert_eq!(edits[0].new_text, "[]gen[T]");

    // "fn T @bar": the bare receiver is characters 3..4.
    let src = "fn T @bar(self T) => ()\n";
    let rope = Rope::from_str(src);
    let diag = diag_at("E_BARE_TYPEVAR_NEEDS_PREFIX", undeclared_bare("T"), src, &rope, "T @bar");
    let tower_lsp::lsp_types::CodeActionOrCommand::CodeAction(action) =
        &compute_code_actions(&uri(), src, &rope, &[diag])[0]
    else {
        panic!("action")
    };
    let edits = action.edit.as_ref().unwrap().changes.as_ref().unwrap()[&uri()].clone();
    assert_eq!(edits.len(), 1);
    assert_eq!((edits[0].range.start.line, edits[0].range.start.character), (0, 3));
    assert_eq!((edits[0].range.end.line, edits[0].range.end.character), (0, 4));
    assert_eq!(edits[0].new_text, "gen[T]");

    // The export modifier shifts the receiver to characters 10..13.
    let src = "export fn []T @m[U](x U) -> T => @[0]\n";
    let rope = Rope::from_str(src);
    let diag = diag_at("E_UNDECLARED_TYPEVAR_IN_RECEIVER", undeclared_element("[]", "T"), src, &rope, "[]T");
    let tower_lsp::lsp_types::CodeActionOrCommand::CodeAction(action) =
        &compute_code_actions(&uri(), src, &rope, &[diag])[0]
    else {
        panic!("action")
    };
    let edits = action.edit.as_ref().unwrap().changes.as_ref().unwrap()[&uri()].clone();
    assert_eq!((edits[0].range.start.character, edits[0].range.end.character), (10, 13));
}

#[test]
fn d514_long_slice_run_has_no_auto_fix() {
    // The document changes while typing, so a diagnostic can be stale and
    // sit on a receiver longer than any written one. No edit is offered.
    let src = format!("fn {}T @m() -> int => 0\n", "[]".repeat(64));
    let rope = Rope::from_str(&src);
    let diag = diag_at("E_UNDECLARED_TYPEVAR_IN_RECEIVER", undeclared_element("[]", "T"), &src, &rope, "[]");
    assert!(applied(&src, &diag).is_none());

    let src = format!("fn[T] {}T @m() -> int => 0\n", "[]".repeat(64));
    let rope = Rope::from_str(&src);
    let diag = diag_at("E_RETRACTED_RECEIVER_PREFIX", retracted("gen[T]", None), &src, &rope, "[");
    assert!(applied(&src, &diag).is_none());

    let src = format!("fn ({}T, int) @m() -> int => 0\n", "[]".repeat(64));
    let rope = Rope::from_str(&src);
    let receiver = &src[3..src.find(" @m").unwrap()];
    let diag = diag_at("E_UNDECLARED_TYPEVAR_IN_RECEIVER", undeclared_tuple(&["T"]), &src, &rope, receiver);
    assert!(applied(&src, &diag).is_none());
}

#[test]
fn d514_stale_ranges_do_not_edit() {
    let retracted_t = retracted("gen[T]", None);
    let cases: Vec<(&str, String, u32, u32, &str)> = vec![
        // a lone `]` before the range: `xs[0]` is not a prefix
        ("xs[0] T @m()\n", retracted_t.clone(), 0, 6, "E_RETRACTED_RECEIVER_PREFIX"),
        // the range sits on the letter after `[]`: the receiver does not start there
        ("fn []T @m() -> int => 0\n", undeclared_element("[]", "T"), 0, 5, "E_UNDECLARED_TYPEVAR_IN_RECEIVER"),
        // inside the emoji: not a character boundary
        ("// 😀\nfn[T] T @m()\n", retracted_t.clone(), 0, 3, "E_RETRACTED_RECEIVER_PREFIX"),
        // past the end of the document
        ("fn[T] T @m()\n", retracted_t.clone(), 0, 40, "E_RETRACTED_RECEIVER_PREFIX"),
        // the prefix already declares the name the message calls undeclared
        ("fn[T] T @m()\n", undeclared_bare("T"), 0, 6, "E_BARE_TYPEVAR_NEEDS_PREFIX"),
        // a prefix is glued to `fn`; a space makes the line something else
        ("fn [T] T @m()\n", retracted_t.clone(), 0, 4, "E_RETRACTED_RECEIVER_PREFIX"),
        // nested past what a receiver type is written with
        ("fn [[[[[[[[[[[[[[[[[[[[T @m()\n", undeclared_element("[]", "T"), 0, 3, "E_UNDECLARED_TYPEVAR_IN_RECEIVER"),
        ("fn[U] []U @m() -> int => 0\n", undeclared_element("[]", "U"), 0, 6, "E_UNDECLARED_TYPEVAR_IN_RECEIVER"),
        ("fn[U] []T @m(x U) -> int => 0\n", undeclared_element("[]", "T"), 0, 6, "E_UNDECLARED_TYPEVAR_IN_RECEIVER"),
        ("fn [][]T @m() -> int => 0\n", undeclared_element("[]", "T"), 0, 5, "E_UNDECLARED_TYPEVAR_IN_RECEIVER"),
        ("fn [][]T @m() -> int => 0\n", undeclared_element("[]", "T"), 0, 3, "E_UNDECLARED_TYPEVAR_IN_RECEIVER"),
        ("fn[T, T] T @m() -> int => 0\n", retracted_t.clone(), 0, 2, "E_RETRACTED_RECEIVER_PREFIX"),
    ];
    for (src, msg, line, character, code) in cases {
        let diag = make_diag_with_code(code, &msg, line, character, character);
        assert!(applied(src, &diag).is_none(), "{src}");
    }
}

#[test]
fn d30_shadowing_never_inserts_an_invalid_suffix() {
    let src = "fn[Foo] Foo @bar(x Foo) => ()\n";
    let diag = make_diag_with_code(
        "E_PREFIX_SHADOWS_NAMED_TYPE",
        "[E_PREFIX_SHADOWS_NAMED_TYPE] `fn[Foo]` shadows named type `Foo`",
        0,
        3,
        6,
    );
    let actions = compute_code_actions(&uri(), src, &Rope::from_str(src), &[diag]);
    let [tower_lsp::lsp_types::CodeActionOrCommand::CodeAction(action)] = &actions[..] else {
        panic!("expected a rename hint")
    };
    assert!(action.edit.is_none());
    assert!(action.title.contains("uppercase letter"));
}
