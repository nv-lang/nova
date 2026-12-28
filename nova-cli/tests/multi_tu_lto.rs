// SPDX-License-Identifier: MIT OR Apache-2.0

//! Observe the compiler driver at the `nova test` split-C boundary.

#![cfg(target_os = "linux")]

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn split_test_uses_the_same_lto_mode_for_compile_and_link() {
    let base = std::env::var_os("BB_THREAD_STORAGE")
        .map(|path| PathBuf::from(path).join("scratchpad"))
        .unwrap_or_else(std::env::temp_dir);
    let scratch = Scratch(base.join(format!("nova-multi-tu-lto-{}", std::process::id())));
    let dir = &scratch.0;
    fs::create_dir_all(dir.join("standalone")).unwrap();

    // Cross the split function-count threshold with a small standalone CU.
    let mut source = String::from("module standalone.lto_probe\n");
    for i in 0..240 {
        writeln!(source, "fn step_{i}(x int) -> int => x + {i}").unwrap();
    }
    source.push_str("test \"split LTO\" {\n");
    for i in 0..240 {
        writeln!(source, "    assert(step_{i}(1) == {})", i + 1).unwrap();
    }
    source.push_str("}\n");
    let fixture = dir.join("standalone/lto_probe.nv");
    fs::write(&fixture, source).unwrap();

    let wrapper = dir.join("clang");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
if [ "$1" = -print-prog-name=ld.lld ] && [ "$HIDE_LLD" = 1 ]; then
    printf '%s\n' ld.lld
    exit 0
fi
printf '%s\n' "$*" >> "$CC_TRACE"
exec clang "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();

    let probe = Command::new("clang")
        .arg("-print-prog-name=ld.lld")
        .output()
        .unwrap();
    assert!(probe.status.success());
    let lld = std::str::from_utf8(&probe.stdout).unwrap().trim();
    let has_lld = lld != "ld.lld" && Path::new(lld).is_file();

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let trace = dir.join("cc.log");
    let cases = [
        ("release", None, false, Some("-flto=thin")),
        ("release", Some("full"), false, Some("-flto")),
        ("release", Some("off"), false, None),
        ("dev", Some("thin"), false, None),
        ("release", Some("thin"), true, Some("-flto=thin")),
    ];
    for (mode, setting, hide_lld, expected_flag) in cases {
        let case = (mode, setting, hide_lld);
        fs::write(&trace, "").unwrap();
        let mut nova = Command::new("timeout");
        nova.args(["60s", env!("CARGO_BIN_EXE_nova"), "test"])
            .arg(&fixture)
            .args(["--mode", mode, "--toolchain", "clang", "--clang"])
            .arg(&wrapper)
            .args(["--full", "--jobs", "1", "--timeout", "60", "--results-file"])
            .arg(dir.join("results.json"))
            .current_dir(repo)
            .env("TMPDIR", dir)
            .env("NOVA_MULTI_TU", "1")
            .env("NOVA_MULTI_TU_JOBS", "2")
            .env("CC_TRACE", &trace)
            .env("HIDE_LLD", if hide_lld { "1" } else { "0" })
            .env_remove("NOVA_MULTI_TU_LTO");
        if let Some(value) = setting {
            nova.env("NOVA_MULTI_TU_LTO", value);
        }
        let output = nova.output().expect("run nova test");
        assert!(
            output.status.success(),
            "{case:?}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );

        let log = fs::read_to_string(&trace).unwrap();
        let mut compiles = 0;
        let mut links = 0;
        for line in log.lines().filter(|line| line.contains("lto_probe_part")) {
            let args: Vec<_> = line.split_whitespace().collect();
            let lto: Vec<_> = args
                .iter()
                .copied()
                .filter(|arg| arg.starts_with("-flto"))
                .collect();
            assert_eq!(lto, expected_flag.as_slice(), "{case:?}: {line}");

            let is_compile = args.contains(&"-c");
            if is_compile {
                compiles += 1;
            } else {
                links += 1;
            }
            let use_lld =
                !is_compile && !hide_lld && has_lld && expected_flag == Some("-flto=thin");
            assert_eq!(args.contains(&"-fuse-ld=lld"), use_lld, "{case:?}: {line}");
            assert_eq!(
                args.iter().any(|arg| arg.starts_with("-Wl,--threads=")),
                use_lld,
                "{case:?}: {line}"
            );
        }
        assert!(compiles > 0, "{case:?}: missing split compile\n{log}");
        assert_eq!(links, 1, "{case:?}: expected one split link\n{log}");
    }
}
