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

fn probe(first_disabled: bool, multi: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let dir = std::env::temp_dir().join(format!("nova-field-cache-{}-{multi}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let _fixture = Fixture(dir.clone());
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(
        dir.join("nova.toml"),
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \"src\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/main.nv"),
        r#"module probe.main
type Box { value int }
fn Box.new(v int) -> Box => { value: v }
fn Box @total() -> int { @value + @value + @value }
fn main() Io { println(Box.new(7).total()) }
"#,
    )
    .unwrap();

    let hit = |flags: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_nova"))
            .current_dir(&dir)
            .env("NOVA_STD_PATH", root.join("std/src"))
            .env("NOVA_CG_INCLUDE", root.join("compiler-codegen"))
            .env("NOVA_RT_DIR", root.join("compiler-codegen/nova_rt"))
            .env("NOVA_DAEMON", "0")
            .env("NOVA_CACHE", "1")
            .env("NOVA_MULTI_TU", multi)
            .env("NOVA_MULTI_TU_JOBS", "2")
            .env("NOVA_FIELD_CACHE", "1")
            .env_remove("NOVA_FIELD_CACHE_THRESHOLD")
            .args(["build", "src/main.nv", "--mode", "dev", "-o", "program"])
            .args(flags)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        stderr.contains("build cache hit")
    };
    let on: &[&str] = &[];
    let off: &[&str] = &["--no-field-cache"];
    let (a, b) = if first_disabled { (off, on) } else { (on, off) };
    assert!(!hit(a));
    assert!(!hit(b), "reused {a:?} for {b:?}");
    assert!(hit(b));
    assert!(hit(a));
    assert!(!hit(&["--field-cache-threshold=9"]));
}

#[test]
fn disabling_field_cache_misses_warm_c() {
    probe(false, "0");
}

#[test]
fn enabling_field_cache_misses_warm_modules() {
    probe(true, "1");
}
