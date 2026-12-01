// Registry №1040 (K3): `nova test --filter <name>` that selects nothing used to
// print `PASS: 0  FAIL: 0` and exit 0 — an empty selection dressed as success.
// A CI step or a gate judging by the exit code went green without running a
// single test.
//
// Contract guarded here (registry №1040, acceptance item 2):
//   * a positive selector (`--filter`, `--filter-from`) that selects no test
//     is an ERROR: non-zero exit, a message on stderr, no success summary;
//   * a selector that selects only files the active lane excludes (SKIP) is an
//     ERROR too — they were selected, but nothing ran;
//   * `--rerun-failed` with nothing to fix is the one lawful empty run: exit 0,
//     and the emptiness is said out loud;
//   * a selector that matches something still runs it and exits 0.
//
// Every assertion runs the actually-built `nova` binary against the in-tree
// corpus, so this is an end-to-end guard on the CLI contract.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    // `CARGO_MANIFEST_DIR` is `nova-cli/`; the corpus lives in the repo root.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("nova-cli has a parent")
        .to_path_buf()
}

fn nova() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_nova"));
    c.current_dir(repo_root());
    c
}

fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

const NO_SUCH: &str = "zzz_no_such_fixture_at_all";
const NO_TESTS_MSG: &str = "selected no tests";

/// The in-tree corpus with a filter that cannot match any file.
fn empty_selection(extra: &[&str]) -> Output {
    let mut c = nova();
    c.args(["test", "spec_tests", "std", "--filter", NO_SUCH]);
    c.args(extra);
    c.output().expect("spawn `nova test --filter`")
}

/// NEGATIVE (text): an unmatched `--filter` is an error, not `PASS: 0  FAIL: 0`.
#[test]
fn unmatched_filter_exits_nonzero() {
    let out = empty_selection(&[]);
    let text = combined(&out);

    assert!(
        !out.status.success(),
        "`nova test --filter <no such name>` must exit non-zero; got success\n{text}"
    );
    assert!(
        text.contains(NO_TESTS_MSG),
        "the error must say the filter selected no tests; got:\n{text}"
    );
    assert!(
        text.contains(NO_SUCH),
        "the error must name the filter; got:\n{text}"
    );
    assert!(
        !text.contains("PASS: 0"),
        "an empty selection must not print a success summary; got:\n{text}"
    );
}

/// NEGATIVE (json): machine consumers get a non-zero exit and no `summary`
/// event that would read as a green run with zero tests.
#[test]
fn unmatched_filter_json_has_no_summary_event() {
    let out = empty_selection(&["--format", "json"]);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();

    assert!(!out.status.success(), "json: must exit non-zero\n{stdout}{stderr}");
    assert!(
        !stdout.contains("\"event\":\"summary\""),
        "json: no summary event for an empty selection; got:\n{stdout}"
    );
    assert!(
        stderr.contains(NO_TESTS_MSG),
        "json: the reason goes to stderr; got:\n{stderr}"
    );
}

/// NEGATIVE (junit): same as json — non-zero exit, no empty green report.
#[test]
fn unmatched_filter_junit_has_no_testsuites() {
    let out = empty_selection(&["--format", "junit"]);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();

    assert!(!out.status.success(), "junit: must exit non-zero\n{stdout}{stderr}");
    assert!(
        !stdout.contains("<testsuites"),
        "junit: no report for an empty selection; got:\n{stdout}"
    );
    assert!(
        stderr.contains(NO_TESTS_MSG),
        "junit: the reason goes to stderr; got:\n{stderr}"
    );
}

/// NEGATIVE: a filter that hits only files the default lane excludes (here:
/// `neg/` fixtures, which need `--full`) prints SKIP rows and runs nothing.
/// Before №1040 that was `PASS: 0  FAIL: 0  SKIP: 6` with exit 0.
#[test]
fn filter_matching_only_lane_excluded_files_exits_nonzero() {
    let out = nova()
        .args(["test", "spec_tests/conformance/neg", "--filter", "m234_bitnot_bool_neg"])
        .output()
        .expect("spawn `nova test` on neg/");
    let text = combined(&out);

    assert!(
        text.contains("SKIP"),
        "the lane-excluded file must still be listed as SKIP; got:\n{text}"
    );
    assert!(
        !out.status.success(),
        "a filter whose whole selection is SKIP ran no test and must exit non-zero; got\n{text}"
    );
    assert!(
        text.contains("nothing ran"),
        "the error must say that nothing ran; got:\n{text}"
    );
}

/// POSITIVE control: the same corpus, a filter that matches — the run is
/// normal and green. `std --filter float_parse` is the registry's own control.
#[test]
fn matching_filter_still_runs_and_exits_zero() {
    let out = nova()
        .args(["test", "std", "--filter", "float_parse"])
        .output()
        .expect("spawn `nova test std --filter float_parse`");
    let text = combined(&out);

    assert!(
        out.status.success(),
        "a matching filter must still pass; got:\n{text}"
    );
    assert!(
        text.contains("PASS: 1") && text.contains("FAIL: 0"),
        "expected the registry's `PASS: 1  FAIL: 0`; got:\n{text}"
    );
}

/// A package without a folder-module selects the same file by its runner
/// display name whether the input is a directory or an explicit source path.
#[test]
fn filter_matches_the_runner_name_on_directory_and_file_inputs() {
    let dir = std::env::temp_dir().join(format!("nova-filter-display-{}", std::process::id()));
    fs::create_dir_all(dir.join("src")).expect("create test project");
    fs::write(dir.join("nova.toml"), "[lib]\nsrc = \"src\"\n").expect("write manifest");
    fs::write(
        dir.join("src/alpha_test.nv"),
        "test \"alpha: the quick brown fox\" { assert(1 + 1 == 2) }\n",
    )
    .expect("write alpha");
    fs::write(
        dir.join("src/beta_test.nv"),
        "test \"beta: lazy dogs jump\" { assert(2 + 2 == 4) }\n",
    )
    .expect("write beta");

    let root = repo_root();
    let runs = ["src", "src/alpha_test.nv"].map(|input| {
        nova()
            .current_dir(&dir)
            .env("NOVA_STD_PATH", root.join("std"))
            .env("NOVA_CG_INCLUDE", root.join("compiler-codegen"))
            .env("NOVA_RT_DIR", root.join("compiler-codegen/nova_rt"))
            .args(["test", "--jobs", "1", "--filter", "src/alpha", input])
            .output()
    });
    fs::remove_dir_all(&dir).expect("remove test project");

    for out in runs {
        let out = out.expect("run nova test with a matching filter");
        let text = combined(&out);
        assert!(out.status.success(), "{text}");
        assert!(text.contains("src/alpha_test") && !text.contains("src/beta_test"), "{text}");
        assert!(text.contains("PASS: 1  FAIL: 0"), "{text}");
    }
}

/// POSITIVE: `--rerun-failed` against a results file with no failure is the
/// named exception — "nothing to fix" is exit 0, and it is said out loud
/// rather than left as a bare `PASS: 0  FAIL: 0`.
#[test]
fn rerun_failed_with_nothing_failed_exits_zero_and_says_so() {
    let results = repo_root().join("target").join("test-filter-empty-rerun-none.json");
    fs::create_dir_all(results.parent().unwrap()).expect("mkdir target");
    fs::write(
        &results,
        "{\"name\":\"some/passing_test\",\"passed\":true,\"elapsed_ms\":1,\"compile_ms\":1,\"run_ms\":1}\n",
    )
    .expect("write results file");
    let out = nova()
        .args(["test", "spec_tests", "--rerun-failed", "--results-file"])
        .arg(&results)
        .output()
        .expect("spawn `nova test --rerun-failed`");
    let _ = fs::remove_file(&results);
    let text = combined(&out);

    assert!(
        out.status.success(),
        "`--rerun-failed` with nothing to fix is a lawful empty run; got:\n{text}"
    );
    assert!(
        text.contains("nothing to rerun"),
        "the lawful empty run must be said out loud; got:\n{text}"
    );
    assert!(
        !text.contains(NO_TESTS_MSG),
        "the lawful empty run must not be reported as a failed selection; got:\n{text}"
    );
}

/// POSITIVE: `--filter-from` is the same class of selector as `--filter` —
/// a file of names none of which exist is an error, not a green zero.
#[test]
fn filter_from_with_no_matching_name_exits_nonzero() {
    let names = repo_root().join("target").join("test-filter-empty-names.txt");
    fs::create_dir_all(names.parent().unwrap()).expect("mkdir target");
    fs::write(&names, format!("{NO_SUCH}\n")).expect("write name list");
    let out = nova()
        .args(["test", "spec_tests", "--filter-from"])
        .arg(&names)
        .output()
        .expect("spawn `nova test --filter-from`");
    let _ = fs::remove_file(&names);
    let text = combined(&out);

    assert!(!out.status.success(), "`--filter-from` with no match must exit non-zero; got\n{text}");
    assert!(text.contains(NO_TESTS_MSG), "must say nothing was selected; got:\n{text}");
}

/// POSITIVE (registry №1040, acceptance item 1): `pow5_table` is a PEER of
/// the folder-module `std/src/runtime/float_parse`, not its alphabetically
/// first file — the filter used to be matched against the entry alone and
/// selected nothing. The compile unit is kept whole: it runs, the run passes,
/// and the run says that a peer was the match.
#[test]
fn filter_naming_a_folder_module_peer_runs_the_unit() {
    let out = nova()
        .args(["test", "std/src/runtime/float_parse", "--filter", "pow5_table"])
        .output()
        .expect("spawn `nova test` on a folder-module peer");
    let text = combined(&out);

    assert!(
        out.status.success(),
        "a filter naming a peer must select the folder-module; got:\n{text}"
    );
    assert!(
        text.contains("matched peer(s) of folder-module") && text.contains("pow5_table"),
        "the run must say which peer matched; got:\n{text}"
    );
    assert!(text.contains("PASS"), "expected the unit to run; got:\n{text}");
}
