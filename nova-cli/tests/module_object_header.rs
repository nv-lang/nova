// SPDX-License-Identifier: MIT OR Apache-2.0

#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn build(fixture: &Path) -> String {
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_nova"))
        .current_dir(fixture)
        .env("NOVA_STD_PATH", rt.join("std/src"))
        .env("NOVA_CG_INCLUDE", rt.join("compiler-codegen"))
        .env("NOVA_RT_DIR", rt.join("compiler-codegen/nova_rt"))
        .env("NOVA_MULTI_TU", "1")
        .env("NOVA_MULTI_TU_JOBS", "4")
        .env("NOVA_CACHE", "1")
        .env("NOVA_DAEMON", "0")
        .env("TMPDIR", fixture.join("tmp"))
        .args(["build", "src/main.nv", "--toolchain", "clang", "-o", "program"])
        .output()
        .expect("run nova build");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    stderr
        .lines()
        .find(|line| line.starts_with("nova: reusing "))
        .expect("module cache accounting")
        .to_owned()
}

fn fixture(name: &str, ffi: &str) -> Fixture {
    let base = std::env::var_os("BB_THREAD_STORAGE")
        .map(|path| PathBuf::from(path).join("scratchpad"))
        .unwrap_or_else(std::env::temp_dir);
    let path = base.join(format!("nova-module-{name}-{}", std::process::id()));
    fs::create_dir_all(path.join("src")).unwrap();
    fs::create_dir(path.join("tmp")).unwrap();
    fs::write(
        path.join("nova.toml"),
        format!("[package]\nname = \"header_probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \"src\"\n{ffi}"),
    )
    .unwrap();
    Fixture(path)
}

#[test]
fn changing_only_a_ffi_header_invalidates_cached_objects() {
    let fixture = fixture("ffi-header", "[ffi]\nc_shims = [\"values.h\"]\n");
    let path = &fixture.0;
    fs::write(
        path.join("src/main.nv"),
        "module header_probe.main\nfn main() Io { println(\"hello\") }\n",
    )
    .unwrap();
    let header = path.join("values.h");
    fs::write(&header, "#define HEADER_VALUE 1\n").unwrap();

    let clean = build(path);
    let count = clean
        .strip_prefix("nova: reusing 0 of ")
        .and_then(|line| line.strip_suffix(" module objects"))
        .expect("empty object cache");
    assert_ne!(count, "0");
    assert_eq!(build(path), format!("nova: reusing {count} of {count} module objects"));

    let modules = path.join("target/.nova-cache/modules");
    let target = fs::read_dir(modules).unwrap().next().unwrap().unwrap().path();
    let generated = target.join("source/module-header_probe.main.c");
    let original = fs::read(&generated).unwrap();
    let modified = fs::metadata(&generated).unwrap().modified().unwrap();
    let header_mtime = fs::metadata(&header).unwrap().modified().unwrap();
    fs::write(&header, "#define HEADER_VALUE 2\n").unwrap();
    fs::File::open(&header)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(header_mtime))
        .unwrap();

    assert_eq!(build(path), clean);
    assert_eq!(fs::read(&generated).unwrap(), original);
    assert_eq!(fs::metadata(generated).unwrap().modified().unwrap(), modified);
    assert_eq!(build(path), format!("nova: reusing {count} of {count} module objects"));
}

#[test]
fn private_helper_and_literal_leave_shared_header_unchanged() {
    let fixture = fixture("private-header", "");
    let path = &fixture.0;
    fs::write(
        path.join("src/main.nv"),
        "module header_probe.main\nimport header_probe.helper.{message}\nfn main() Io { println(message()) }\n",
    )
    .unwrap();
    let helper = path.join("src/helper.nv");
    fs::write(&helper, "module header_probe.helper\nexport fn message() -> str => \"first\"\n").unwrap();
    let clean = build(path);
    let count: usize = clean.strip_prefix("nova: reusing 0 of ").unwrap()
        .strip_suffix(" module objects").unwrap().parse().unwrap();
    assert!(count > 2);
    let modules = path.join("target/.nova-cache/modules");
    let target = fs::read_dir(modules).unwrap().next().unwrap().unwrap().path();
    let header = target.join("source/main_common.h");
    let original = fs::read_to_string(&header).unwrap();
    fs::write(
        &helper,
        "module header_probe.helper\nfn private_message() -> str => \"second\"\nexport fn message() -> str => private_message()\n",
    )
    .unwrap();
    let incremental = build(path);
    assert!(fs::read_to_string(&header).unwrap() == original, "private edit changed the common header");
    assert_eq!(incremental, format!("nova: reusing {} of {count} module objects", count - 2));
    let output = Command::new(path.join("program")).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"second\n");

    fs::write(
        &helper,
        "module header_probe.helper\nexport fn message(n int) -> str { if n == 42 { \"answer\" } else { \"wrong\" } }\n",
    )
    .unwrap();
    fs::write(
        path.join("src/main.nv"),
        "module header_probe.main\nimport header_probe.helper.{message}\nfn main() Io { println(message(42)) }\n",
    )
    .unwrap();
    assert_eq!(build(path), clean);
    assert_ne!(fs::read_to_string(header).unwrap(), original);
    let output = Command::new(path.join("program")).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"answer\n");
}
