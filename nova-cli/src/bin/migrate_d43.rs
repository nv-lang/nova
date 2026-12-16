// SPDX-License-Identifier: MIT OR Apache-2.0
use clap::Parser;
use nova_codegen::parser::migrate_method_closures;
use std::{fs, path::PathBuf, process::ExitCode};

/// Preview method closure migrations, or apply them with --write.
#[derive(Parser)]
struct Options {
    #[arg(long)]
    write: bool,
    #[arg(required = true)]
    files: Vec<PathBuf>,
}

fn main() -> Result<ExitCode, String> {
    let opts = Options::parse();
    std::thread::Builder::new()
        .stack_size(128 * 1024 * 1024)
        .spawn(move || migrate(opts))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "migration worker failed".to_string())?
}

fn migrate(opts: Options) -> Result<ExitCode, String> {
    let mut changes = Vec::new();
    for path in opts.files {
        let src = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let out = migrate_method_closures(&src)
            .map_err(|e| format!("{}: {}", path.display(), e.message))?;
        if out != src {
            changes.push((path, out));
        }
    }
    for (path, out) in &changes {
        println!("{}", path.display());
        if opts.write {
            fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(if opts.write || changes.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[test]
fn migrate_only_single_method_closures() {
    let source = r#"fn f() -> () {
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
            "filter(|p| p.active).map(|p| p.name)",
            "filter{|p| p.active}.map{|p| p.name}",
        )
        .replace("map(|x| { ro t = x; t })", "map{|x| { ro t = x; t }}");
    std::thread::Builder::new()
        .stack_size(128 * 1024 * 1024)
        .spawn(move || {
            let out = migrate_method_closures(source).unwrap();
            assert_eq!(out, expected);
            assert_eq!(migrate_method_closures(&out).unwrap(), out);
        })
        .unwrap()
        .join()
        .unwrap();
}
