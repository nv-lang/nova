// SPDX-License-Identifier: MIT OR Apache-2.0

use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn strict_effects_use_the_selected_free_function() {
    check_selected_free_function("Time");
}

#[test]
fn strict_effects_report_one_requirement_for_same_effect_namesakes() {
    check_selected_free_function("Fs");
}

fn check_selected_free_function(left_effect: &str) {
    let base = std::env::var_os("BB_THREAD_STORAGE")
        .map(|path| PathBuf::from(path).join("scratchpad"))
        .unwrap_or_else(std::env::temp_dir);
    let scratch = Scratch(base.join(format!(
        "nova-strict-callee-{left_effect}-{}",
        std::process::id()
    )));
    let dir = &scratch.0;
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("nova.toml"),
        "[package]\nname = \"callee_probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \"src\"\n",
    )
    .unwrap();

    let check = |strict| {
        let mut nova = Command::new(env!("CARGO_BIN_EXE_nova"));
        if strict {
            nova.arg("--strict-effects");
        }
        let output = nova
            .args(["check", "--color", "never", "src/main.nv"])
            .current_dir(dir)
            .env("TMPDIR", dir)
            .env("NOVA_HOME", dir.join("nova-home"))
            .env_remove("NOVA_STRICT_EFFECTS")
            .output()
            .expect("run nova check");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (output.status.success(), text)
    };

    for imports in [
        "import ./left.{left}\nimport ./right.{right}",
        "import ./right.{right}\nimport ./left.{left}",
    ] {
        fs::write(
            dir.join("src/main.nv"),
            format!(
                "module callee_probe.main\n{imports}\nfn main() Time Fs -> () {{ ro _ = left(); ro _ = right() }}\n"
            ),
        )
        .unwrap();
        for (left, right) in [(left_effect, "Fs"), ("", "Fs"), (left_effect, "")] {
            fs::write(
                dir.join("src/left.nv"),
                format!(
                    "module callee_probe.left\nfn same(x int) {left_effect} -> int => x\nexport fn left() {left} -> int => same(1)\n"
                ),
            )
            .unwrap();
            fs::write(
                dir.join("src/right.nv"),
                format!(
                    "module callee_probe.right\nfn same(x str) Fs -> str => x\nexport fn right() {right} -> str => same(\"right\")\n"
                ),
            )
            .unwrap();
            let (ok, output) = check(false);
            assert!(ok, "ordinary: {imports}, {left:?}, {right:?}\n{output}");
            let (ok, output) = check(true);
            let missing = if left.is_empty() {
                Some(("left.nv:3:", left_effect))
            } else if right.is_empty() {
                Some(("right.nv:3:", "Fs"))
            } else {
                None
            };
            if let Some((site, effect)) = missing {
                assert!(!ok, "strict accepted missing {effect}: {imports}");
                let errors: Vec<_> = output
                    .lines()
                    .filter(|line| line.contains(": error: ["))
                    .collect();
                assert_eq!(errors.len(), 1, "{output}");
                assert!(errors[0].contains(site), "{output}");
                assert!(
                    errors[0].contains(&format!(
                        "[E_UNDECLARED_TRANSITIVE_EFFECT] call to `same` requires effect `{effect}`"
                    )),
                    "{output}"
                );
            } else {
                assert!(ok, "strict: {imports}\n{output}");
            }
        }
    }
}
