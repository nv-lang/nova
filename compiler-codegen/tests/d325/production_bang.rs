// SPDX-License-Identifier: MIT OR Apache-2.0
//! D325's production-stdlib policy. The parser distinguishes postfix bangs
//! from prefix negation, and records bangs in actual test bodies separately.

use nova_codegen::ast::{ExprKind, FnBody, FnDecl, Item, ReceiverKind, Stmt, TypeRef};
use nova_codegen::diag::{byte_to_line_col, Diagnostic, Span};
use nova_codegen::lexer::{lex, TokenKind};
use nova_codegen::parser::parse_with_postfix_bangs;
use std::fs;
use std::path::{Path, PathBuf};

fn named(ty: &TypeRef, name: &str) -> bool {
    matches!(ty, TypeRef::Named { path, generics, .. } if path == &[name] && generics.is_empty())
}

fn is_cleanup(f: &FnDecl, receiver: &str, file_cleanup: bool) -> bool {
    let Some(recv) = &f.receiver else {
        return false;
    };
    let [param] = f.params.as_slice() else {
        return false;
    };
    let fail = if file_cleanup {
        let [fs, fail] = f.effects.as_slice() else {
            return false;
        };
        if !named(fs, "Fs") {
            return false;
        }
        fail
    } else {
        let [fail] = f.effects.as_slice() else {
            return false;
        };
        fail
    };
    let receiver_args_match = if file_cleanup {
        recv.generics.is_empty() && recv.carrier_bounds.is_empty()
    } else {
        matches!(recv.generics.as_slice(), [ty] if named(ty, "W"))
            && matches!(recv.carrier_bounds.as_slice(), [param] if param.name == "W"
                && matches!(param.bounds.as_slice(), [ty] if named(ty, "Write"))
                && !param.consume_bound && !param.effects_bound && param.forbid.is_empty())
    };
    f.is_export
        && f.name.trim_start_matches('@') == "cleanup"
        && recv.type_name == receiver
        && recv.kind == ReceiverKind::Instance
        && recv.consume
        && receiver_args_match
        && f.generics.is_empty()
        && named(&param.ty, "ScopeOutcome")
        && matches!(&f.return_type, Some(TypeRef::Unit(_)))
        && matches!(fail, TypeRef::Named { path, generics, .. } if path == &["Fail"]
            && matches!(generics.as_slice(), [ty] if named(ty, "IoError")))
}

/// The entire body must be the one consuming close. An extra statement or an
/// extra bang in the same method cannot borrow this exemption.
fn close_body(f: &FnDecl) -> Option<Span> {
    let FnBody::Block(block) = &f.body else {
        return None;
    };
    let expr = match (block.stmts.as_slice(), block.trailing.as_deref()) {
        ([], Some(expr)) | ([Stmt::Expr(expr)], None) => expr,
        _ => return None,
    };
    let ExprKind::Bang(call) = &expr.kind else {
        return None;
    };
    let ExprKind::Call {
        func,
        args,
        trailing: None,
    } = &call.kind
    else {
        return None;
    };
    if args.is_empty()
        && matches!(&func.kind, ExprKind::Member { obj, name }
        if name == "close" && matches!(obj.kind, ExprKind::SelfAccess))
    {
        Some(block.span)
    } else {
        None
    }
}

fn violations(path: &str, source: &str) -> Result<Vec<Span>, Diagnostic> {
    // A parser-negative fixture need not parse when the lexer proves a bang
    // impossible. Interpolation can contain Nova tokens inside a string token.
    let tokens = lex(source)?;
    if !tokens.iter().any(|token| match &token.kind {
        TokenKind::Bang => true,
        TokenKind::Str { text, .. } | TokenKind::Backtick(text) => text.contains('!'),
        _ => false,
    }) {
        return Ok(Vec::new());
    }
    let (module, bangs) = parse_with_postfix_bangs(source)?;
    let exception = match (path, module.name.as_slice()) {
        ("fs/fs.nv", [std, fs]) if std == "std" && fs == "fs" => Some(("File", true)),
        ("io/buffered.nv", [std, io]) if std == "std" && io == "io" => Some(("BufWriter", false)),
        _ => None,
    };
    let mut allowed = exception.and_then(|(receiver, file_cleanup)| {
        let mut bodies = module.items.iter().filter_map(|item| match item {
            Item::Fn(f) if is_cleanup(f, receiver, file_cleanup) => close_body(f),
            _ => None,
        });
        let body = bodies.next()?;
        bodies.next().is_none().then_some(body)
    });

    Ok(bangs
        .production
        .into_iter()
        .filter(|at| {
            if allowed.is_some_and(|body| body.start <= at.start && at.end <= body.end) {
                allowed = None;
                false
            } else {
                true
            }
        })
        .collect())
}

fn collect_nv(dir: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_symlink() {
            return Err(std::io::Error::other(format!(
                "unexpected symlink {}",
                path.display()
            )));
        }
        if kind.is_dir() {
            collect_nv(&path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "nv") {
            files.push(path);
        }
    }
    Ok(())
}

#[test]
fn std_production_has_no_unapproved_postfix_bang() {
    // Match the CLI check worker. Parsing the real std in a Windows debug
    // build exceeds the default Rust test thread stack.
    let worker = std::thread::Builder::new()
        .name("d325-std-parser".into())
        .stack_size(64 * 1024 * 1024)
        .spawn(check_std_sources)
        .expect("start the std parser");
    if let Err(failure) = worker.join() {
        std::panic::resume_unwind(failure);
    }
}

fn check_std_sources() {
    // The policy is about the checked-in std tree, independently of SDK imports.
    let root = super::repo_root().join("std/src");
    let mut files = Vec::new();
    collect_nv(&root, &mut files).expect("scan checked-in std");
    assert!(
        !files.is_empty(),
        "{} contains no Nova source files",
        root.display()
    );
    files.sort();
    let mut failures = Vec::new();
    for file in files {
        let path = file
            .strip_prefix(&root)
            .expect("scanned std path")
            .to_string_lossy()
            .replace('\\', "/");
        let source =
            fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        match violations(&path, &source) {
            Ok(spans) => failures.extend(spans.into_iter().map(|at| {
                let (line, col) = byte_to_line_col(&source, at.start);
                format!("{path}:{line}:{col}: D325 forbids postfix `!!` in production std; handle the value explicitly")
            })),
            Err(err) => failures.push(format!("{path}: could not audit source: {}", err.render(&source, &path))),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

const FILE_CLEANUP: &str = r#"
module std.fs
export fn File consume @cleanup(_outcome ScopeOutcome) Fs Fail[IoError] -> () {
    @close()!!
}
"#;

#[test]
fn postfix_is_a_parser_decision() {
    let source = r#"
module sample
// Some(1)!!
/// Some(2)!!
fn negation(b bool) -> bool => !!b
fn literal() -> str => "Some(3)!!"
fn escaped() -> str => "\${Some(4)!!}"
fn interpolated() -> str => "${Some(5)!!}"
fn nested() -> str => "${"${Some(6)!!}"}"
fn spaced() -> int => (Some(7)) ! !
"#;
    let spans = violations("sample.nv", source).unwrap();
    let locations: Vec<_> = spans
        .into_iter()
        .map(|s| byte_to_line_col(source, s.start).0)
        .collect();
    assert_eq!(locations, [8, 9, 10]);
}

#[test]
fn only_test_bodies_are_excluded_even_in_negative_files() {
    let source = r#"
// EXPECT_COMPILE_ERROR
module neg.civil
test "fixture !!" { ro _ = Some(1)!! }
#cfg(feature.never_enabled_for_this_guard)
test "inactive fixture" { ro _ = Some(2)!! }
#cfg(feature.never_enabled_for_this_guard)
fn inactive_helper() -> int => Some(3)!!
// nova:allow D325 -- deliberate attempt to bypass the guard
fn helper() -> int => Some(4)!!
"#;
    let (_, bangs) = parse_with_postfix_bangs(source).unwrap();
    assert_eq!(bangs.tests.len(), 2);
    for path in [
        "time/civil/neg/case.nv",
        "case_test.nv",
        "_experimental/case.nv",
    ] {
        assert_eq!(violations(path, source).unwrap().len(), 2, "{path}");
    }
}

#[test]
fn cleanup_exemptions_match_only_the_two_operations() {
    let buffered = r#"
module std.io
export fn BufWriter[W Write] consume @cleanup(_outcome ScopeOutcome) Fail[IoError] -> () {
    @close()!!
}
"#;
    assert!(violations("fs/fs.nv", FILE_CLEANUP).unwrap().is_empty());
    assert!(violations("io/buffered.nv", buffered).unwrap().is_empty());
    for (path, source) in [
        ("other/fs.nv", FILE_CLEANUP.to_owned()),
        (
            "fs/fs.nv",
            FILE_CLEANUP.replace("module std.fs", "module other"),
        ),
        ("fs/fs.nv", FILE_CLEANUP.replace("@close()", "@flush()")),
        ("fs/fs.nv", FILE_CLEANUP.replace("@cleanup", "@other")),
        ("fs/fs.nv", FILE_CLEANUP.replace("consume", "mut")),
        (
            "fs/fs.nv",
            FILE_CLEANUP.replace("Fail[IoError]", "Fail[str]"),
        ),
        (
            "fs/fs.nv",
            FILE_CLEANUP.replace("@close()!!", "ro _ = Some(0)!!\n    @close()!!"),
        ),
        (
            "fs/fs.nv",
            FILE_CLEANUP.replace("@close()!!", "@close()!!!!"),
        ),
        (
            "io/buffered.nv",
            buffered.replace("BufWriter", "OtherWriter"),
        ),
    ] {
        assert!(!violations(path, &source).unwrap().is_empty(), "{source}");
    }
    let separate = format!("{FILE_CLEANUP}\nfn helper() -> int => Some(1)!!\n");
    assert_eq!(violations("fs/fs.nv", &separate).unwrap().len(), 1);
}

#[test]
fn unparseable_source_fails_closed() {
    assert!(violations("some_test.nv", "fn invalid() -> int => Some(1)!! +").is_err());
}
