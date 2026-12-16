// SPDX-License-Identifier: MIT OR Apache-2.0
use clap::Parser;
use nova_codegen::parser::migrate_d43_calls;
use std::{fs, path::PathBuf, process::ExitCode};

/// Preview D43 call migrations, or apply them with --write.
#[derive(Parser)]
struct Options {
    #[arg(long)]
    write: bool,
    /// Only move trailing fn closures. Use an Oracle build with the #2392 fix.
    #[arg(long)]
    trailing_fn_only: bool,
    /// Print the first replacement in each affected file and fail without writing.
    #[arg(long, conflicts_with = "write")]
    check: bool,
    #[arg(required = true)]
    files: Vec<PathBuf>,
}

fn main() -> Result<ExitCode, String> {
    let opts = Options::parse();
    std::thread::Builder::new()
        .stack_size(128 * 1024 * 1024)
        .spawn(move || migrate(opts))
        .map_err(|e| format!("{:#}", e))?
        .join()
        .map_err(|_| "migration worker failed".to_string())?
}

fn migrate(opts: Options) -> Result<ExitCode, String> {
    let mut changes = Vec::new();
    for path in opts.files {
        let src = fs::read_to_string(&path).map_err(|e| format!("{}: {:#}", path.display(), e))?;
        let out = migrate_d43_calls(&src, !opts.trailing_fn_only)
            .map_err(|e| format!("{}: {}", path.display(), e.message))?;
        if out != src {
            if opts.check {
                if let Some((line, (_, after))) = src
                    .lines()
                    .zip(out.lines())
                    .enumerate()
                    .find(|(_, (a, b))| a != b)
                {
                    eprintln!(
                        "{}:{}: D43: replace with {}",
                        path.display(),
                        line + 1,
                        after.trim()
                    );
                }
            }
            changes.push((path, out));
        }
    }
    if opts.write && !changes.is_empty() {
        eprintln!("D43: use Oracle with the #2392 fix. Older compilers can lose the result of an inline fn without an explicit return type.");
    }
    for (path, out) in &changes {
        if !opts.check {
            println!("{}", path.display());
        }
        if opts.write {
            fs::write(path, out).map_err(|e| format!("{}: {:#}", path.display(), e))?;
        }
    }
    Ok(if opts.write || changes.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[test]
fn migrate_d43_preserves_closure_signatures_and_call_boundaries() {
    use nova_codegen::parser::migrate_method_closures;
    let source = r#"fn f() -> () {
    ro u = apply(7) fn(x int) => x * 3
    ro v = xs.map() fn(s str) Fail -> int { parse(s)? }
    ro w = f(1,) fn(a int) { a }
    ro n = f() fn(a int) => g(a) fn(b int) => b
    ro q = f(1) fn(a int) => a // note
    ro a = items.filter(|p| p.active).map(|p| p.name)
    ro b = items.fold(0, |a, b| a + b)
    ro c = items.run(|| 3)
    ro d = make() { |x| x + 1 }
    ro e = f(|x| x)
    ro z = items.map(|x| { ro t = x; t })
    if items.any(|x| x) { println("items.map(|x| x)") }
    // items.map(|x| x)
}"#;
    let expected = source
        .replace(
            "apply(7) fn(x int) => x * 3",
            "apply(7, fn(x int) => x * 3)",
        )
        .replace(
            "xs.map() fn(s str) Fail -> int { parse(s)? }",
            "xs.map(fn(s str) Fail -> int { parse(s)? })",
        )
        .replace("f(1,) fn(a int) { a }", "f(1, fn(a int) { a })")
        .replace(
            "f() fn(a int) => g(a) fn(b int) => b",
            "f(fn(a int) => g(a, fn(b int) => b))",
        )
        .replace(
            "f(1) fn(a int) => a // note",
            "f(1, fn(a int) => a) // note",
        )
        .replace(
            "filter(|p| p.active).map(|p| p.name)",
            "filter{|p| p.active}.map{|p| p.name}",
        )
        .replace("map(|x| { ro t = x; t })", "map{|x| { ro t = x; t }}");
    std::thread::Builder::new()
        .stack_size(128 * 1024 * 1024)
        .spawn(move || {
            let compat = migrate_d43_calls(source, false).unwrap();
            assert!(compat.contains("items.filter(|p| p.active).map(|p| p.name)"));
            assert!(compat.contains("apply(7, fn(x int) => x * 3)"));
            assert_eq!(migrate_d43_calls(&compat, false).unwrap(), compat);
            let out = migrate_method_closures(source).unwrap();
            assert_eq!(out, expected);
            assert_eq!(migrate_method_closures(&out).unwrap(), out);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn migrate_interpolation_calls_at_file_offsets() {
    let source = r#"fn f() -> str => "π\n\${a.map(|x| x)} ${b.map(|x| x)} ${c.filter(|x| x > 0).count()}""#;
    let expected = r#"fn f() -> str => "π\n\${a.map(|x| x)} ${b.map{|x| x}} ${c.filter{|x| x > 0}.count()}""#;
    assert_eq!(migrate_d43_calls(source, false).unwrap(), source);
    let out = migrate_d43_calls(source, true).unwrap();
    assert_eq!(out, expected);
    assert_eq!(migrate_d43_calls(&out, true).unwrap(), out);
}
