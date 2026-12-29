// SPDX-License-Identifier: MIT OR Apache-2.0

//! Exercise the CLI and the runner's real child-process timeouts with a
//! controlled native toolchain. Delegate runtime setup to the real clang.

#![cfg(target_os = "linux")]

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CLANG: &str = r#"#!/bin/sh
set -eu
out=
previous=
for arg do
    if [ "$previous" = -o ]; then out=$arg; fi
    previous=$arg
done
case "$out" in
    */t-*/obj/*.o) stage=compile ;;
    */t-*/timeout_probe)
        stage=single
        for arg do
            case "$arg" in */t-*/obj/*.o) stage=link ;; esac
        done
        ;;
    *) exec clang "$@" ;;
esac
echo "$stage" >> "$PROBE_LOG"
if [ "$stage" = "${PROBE_STALL:-}" ]; then
    sleep 3
elif [ "${PROBE_SLOW_BUILD:-}" = 1 ]; then
    sleep 0.6
fi
if [ "$stage" = compile ]; then
    touch "$out"
else
    cat > "$out" <<'PROGRAM'
#!/bin/sh
set -eu
echo run >> "$PROBE_LOG"
if [ "${PROBE_STALL:-}" = run ]; then sleep 3; fi
echo finished
PROGRAM
    chmod +x "$out"
fi
"#;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Fixture {
    fn new(path: PathBuf) -> Self {
        fs::create_dir(&path).unwrap();
        let dir = Self(path);
        let clang = dir.0.join("clang");
        fs::write(&clang, CLANG).unwrap();
        fs::set_permissions(clang, fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    fn run(&self, multi: bool, cli_secs: &str, marker: &str, stall: &str, slow: bool) -> Report {
        let source = self.0.join("timeout_probe.nv");
        let mut code = format!("{marker}\n// EXPECT_STDOUT finished\nfn main() -> () {{}}\n");
        // Force a real split when multi-TU is enabled.
        for n in 0..250 {
            writeln!(code, "export fn padding_{n}() -> int {{ {n} }}").unwrap();
        }
        fs::write(&source, code).unwrap();

        let log = self.0.join("stages");
        fs::write(&log, "").unwrap();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_nova"))
            .current_dir(repo)
            .args(["test", "--positive", "--toolchain", "clang", "--clang"])
            .arg(self.0.join("clang"))
            .args(["--jobs", "1", "--timeout", cli_secs, "--results-file"])
            .arg(self.0.join("results.json"))
            .arg(&source)
            .env("NOVA_DAEMON", "0")
            .env("NOVA_MULTI_TU", if multi { "1" } else { "0" })
            .env("NOVA_MULTI_TU_JOBS", "2")
            .env("NOVA_MULTI_TU_LTO", "none")
            .env("PROBE_LOG", &log)
            .env("PROBE_STALL", stall)
            .env("PROBE_SLOW_BUILD", if slow { "1" } else { "0" })
            .output()
            .expect("run nova test");
        Report {
            success: output.status.success(),
            timing: serde_json::from_str(&fs::read_to_string(self.0.join("results.json")).unwrap())
                .unwrap(),
            stages: fs::read_to_string(&log).unwrap(),
            output: format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        }
    }
}

#[derive(Debug)]
struct Report {
    success: bool,
    timing: serde_json::Value,
    stages: String,
    output: String,
}

impl Report {
    fn ms(&self, field: &str) -> u64 {
        self.timing[field].as_u64().unwrap()
    }

    fn killed_after_ms(&self) -> u64 {
        self.output
            .lines()
            .find_map(|line| line.split_once("# killed after "))
            .and_then(|(_, time)| time.strip_suffix("ms"))
            .and_then(|time| time.parse().ok())
            .unwrap_or_else(|| panic!("missing timeout duration: {self:?}"))
    }

    fn assert_build_timeout_timing(&self) {
        assert!(self.ms("compile_ms") >= 1000, "{self:?}");
        assert_eq!(self.ms("run_ms"), 0, "{self:?}");
        assert!(self.ms("elapsed_ms") >= self.ms("compile_ms"), "{self:?}");
    }

    fn saw(&self, stage: &str) -> bool {
        self.stages.lines().any(|line| line == stage)
    }
}

#[test]
fn existing_fixture_directory_is_preserved() {
    let path = std::env::temp_dir().join(format!(
        "nova-timeout-budget-collision-{}",
        std::process::id()
    ));
    fs::create_dir(&path).unwrap();
    let owner = Fixture(path);
    let sentinel = owner.0.join("sentinel");
    fs::write(&sentinel, "existing data").unwrap();

    let result = std::panic::catch_unwind(|| Fixture::new(owner.0.clone()));

    assert!(result.is_err());
    assert_eq!(fs::read_to_string(sentinel).unwrap(), "existing data");
}

#[test]
fn separates_native_and_executable_timeouts() {
    let path = std::env::temp_dir().join(format!("nova-timeout-budget-{}", std::process::id()));
    let fixture = Fixture::new(path);
    let short = "// EXPECT_TIMEOUT_MS 250";
    let long = "// EXPECT_TIMEOUT_MS 8000";

    for (multi, compile_stage) in [(false, "single"), (true, "compile")] {
        let slow_build = fixture.run(multi, "8", short, "", true);
        assert!(
            slow_build.success && slow_build.saw("run"),
            "{slow_build:?}"
        );
        assert!(slow_build.saw(compile_stage), "{slow_build:?}");
        assert_eq!(slow_build.saw("link"), multi, "{slow_build:?}");

        let hung_program = fixture.run(multi, "8", short, "run", true);
        assert!(
            !hung_program.success && hung_program.saw("run"),
            "{hung_program:?}"
        );
        assert!(hung_program.output.contains("TIMEOUT"), "{hung_program:?}");

        let killed_ms = hung_program.killed_after_ms();
        let run_ms = hung_program.ms("run_ms");
        let compile_ms = hung_program.ms("compile_ms");
        assert!((250..=run_ms).contains(&killed_ms), "{hung_program:?}");
        assert!(compile_ms >= 500, "{hung_program:?}");
        assert!(
            hung_program.ms("elapsed_ms") >= compile_ms + run_ms,
            "{hung_program:?}"
        );

        let hung_compiler = fixture.run(multi, "1", long, compile_stage, false);
        assert!(!hung_compiler.success, "{hung_compiler:?}");
        assert!(
            hung_compiler.saw(compile_stage) && !hung_compiler.saw("run"),
            "{hung_compiler:?}"
        );
        hung_compiler.assert_build_timeout_timing();
        if multi {
            assert!(
                hung_compiler.output.contains("compiler timed out"),
                "{hung_compiler:?}"
            );
            let hung_linker = fixture.run(true, "1", long, "link", false);
            assert!(
                !hung_linker.success && hung_linker.saw("link"),
                "{hung_linker:?}"
            );
            assert!(
                hung_linker.output.contains("linker timed out"),
                "{hung_linker:?}"
            );
            assert!(!hung_linker.saw("run"), "{hung_linker:?}");
            hung_linker.assert_build_timeout_timing();
        } else {
            assert!(
                hung_compiler.output.contains("TIMEOUT"),
                "{hung_compiler:?}"
            );
            assert!(
                (1000..=hung_compiler.ms("compile_ms")).contains(&hung_compiler.killed_after_ms()),
                "{hung_compiler:?}"
            );
            assert!(
                hung_compiler.killed_after_ms() < hung_compiler.ms("elapsed_ms"),
                "{hung_compiler:?}"
            );
        }

        let unmarked_program = fixture.run(multi, "1", "", "run", false);
        assert!(
            !unmarked_program.success && unmarked_program.saw("run"),
            "{unmarked_program:?}"
        );
        assert!(
            unmarked_program.output.contains("TIMEOUT"),
            "{unmarked_program:?}"
        );
    }
}
