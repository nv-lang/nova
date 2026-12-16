//! №2348 — `[ffi]` providers of a build are collected from the TRANSITIVE
//! dependency graph, resolved the way `.nv` imports are.
//!
//! `imports::resolved_dependency_roots` used to stop at the entry package's
//! own `[dependencies]`, so a native shim of a package reached only through
//! another package (app → polaris → tls) never linked: `undefined symbol
//! tls_server_cfg_new`. The walk now follows the real resolution: every
//! edge, root `[replace]` by name, the ROOT lock only, each package once.
//!
//! Three local packages with path dependencies under a temporary root
//! carrying a `.git` entry (D420 `E_DEP_PATH_OUTSIDE_REPO` compares repo
//! roots; no real repository is needed — same remedy as the Plan 204
//! fixtures). No network.

use nova_codegen::imports::resolved_dependency_roots;
use nova_codegen::lockfile::{LockFile, LockedDep, LockedSource, LOCK_VERSION};
use nova_codegen::test_runner::ResolvedFfiConfig;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// `NOVA_HOME` is process-global; the one test that touches the git cache
/// holds this lock so no sibling resolves a git dependency meanwhile.
static NOVA_HOME_LOCK: Mutex<()> = Mutex::new(());

fn unique(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "nova_p2348_{}_{}_{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create_dir_all");
    }
    fs::write(path, content).expect("write fixture file");
}

/// A root whose packages may depend on each other by `path`.
fn workspace(tag: &str) -> PathBuf {
    let root = unique(tag);
    fs::create_dir_all(root.join(".git")).expect("create workspace root");
    root
}

/// A package `name` with `[dependencies]` `deps` (already TOML-formatted
/// table lines) and, when `shim` is `Some`, a `[ffi]` section with one
/// `c_shims` entry pointing at it.
fn package(dir: &Path, name: &str, deps: &str, shim: Option<&str>) {
    let ffi = match shim {
        Some(file) => format!("[ffi]\nc_shims = [\"{}\"]\n", file),
        None => String::new(),
    };
    write_file(
        &dir.join("nova.toml"),
        &format!(
            "[package]\nname = \"{}\"\n[lib]\nsrc = \".\"\n{}\n{}",
            name, deps, ffi
        ),
    );
    if let Some(file) = shim {
        write_file(&dir.join(file), "int nova_p2348_leaf(void) { return 7; }\n");
    }
}

/// Basenames of the collected dependency roots, in collection order.
fn root_names(root: &Path) -> Vec<String> {
    resolved_dependency_roots(root)
        .into_iter()
        .map(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string()
        })
        .collect()
}

/// Basenames of the `[ffi] c_shims` the two build call sites would link,
/// in their order: own package first, then every collected dependency
/// (`nova-cli/src/main.rs` cmd_build, `test_runner.rs` build_and_run_one).
fn linked_shims(app: &Path) -> Vec<String> {
    let mut shims = Vec::new();
    for dir in std::iter::once(app.to_path_buf()).chain(resolved_dependency_roots(app)) {
        let m = nova_codegen::manifest::parse_manifest(&dir.join("nova.toml"), &dir)
            .expect("dependency manifest");
        if let Some(ffi) = ResolvedFfiConfig::from_manifest(&m) {
            for shim in ffi.c_shims {
                shims.push(
                    shim.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string(),
                );
            }
        }
    }
    shims
}

/// Control: a DIRECT dependency's shim is collected — the pre-№2348
/// behaviour that must not change.
#[test]
fn direct_dependency_ffi_is_collected() {
    let root = workspace("direct");
    package(&root.join("leaf"), "leaf", "", Some("leaf_shim.c"));
    package(
        &root.join("app"),
        "app",
        "[dependencies]\nleaf = { path = \"../leaf\" }\n",
        None,
    );
    let app = root.join("app");
    assert_eq!(root_names(&app), ["leaf"]);
    assert_eq!(linked_shims(&app), ["leaf_shim.c"]);
    fs::remove_dir_all(&root).ok();
}

/// №2348 carrier: app → mid → leaf, the shim lives in `leaf`, the entry
/// never names `leaf`.
#[test]
fn transitive_dependency_ffi_is_collected() {
    let root = workspace("transitive");
    package(&root.join("leaf"), "leaf", "", Some("leaf_shim.c"));
    package(
        &root.join("mid"),
        "mid",
        "[dependencies]\nleaf = { path = \"../leaf\" }\n",
        Some("mid_shim.c"),
    );
    package(
        &root.join("app"),
        "app",
        "[dependencies]\nmid = { path = \"../mid\" }\n",
        Some("app_shim.c"),
    );
    let app = root.join("app");
    assert_eq!(root_names(&app), ["mid", "leaf"]);
    // Own package first, then the graph in discovery order.
    assert_eq!(linked_shims(&app), ["app_shim.c", "mid_shim.c", "leaf_shim.c"]);
    fs::remove_dir_all(&root).ok();
}

/// A package reached along two edges (app → left → base, app → right →
/// base) is collected exactly once: its shim must not reach the link line
/// twice.
#[test]
fn diamond_dependency_is_collected_once() {
    let root = workspace("diamond");
    package(&root.join("base"), "base", "", Some("base_shim.c"));
    package(
        &root.join("left"),
        "left",
        "[dependencies]\nbase = { path = \"../base\" }\n",
        None,
    );
    package(
        &root.join("right"),
        "right",
        "[dependencies]\nbase = { path = \"../base\" }\n",
        None,
    );
    package(
        &root.join("app"),
        "app",
        "[dependencies]\nleft = { path = \"../left\" }\nright = { path = \"../right\" }\n",
        None,
    );
    let app = root.join("app");
    assert_eq!(root_names(&app), ["left", "right", "base"]);
    assert_eq!(linked_shims(&app), ["base_shim.c"]);
    fs::remove_dir_all(&root).ok();
}

/// app → a → b → a: the walk stops at the visited package instead of
/// looping. The cycle itself stays the lock step's own diagnostic
/// (`lockfile::collect_dep_graph` errors on it); this collector only
/// gathers `[ffi]`.
#[test]
fn dependency_cycle_terminates_with_each_package_once() {
    let root = workspace("cycle");
    package(
        &root.join("a"),
        "a",
        "[dependencies]\nb = { path = \"../b\" }\n",
        Some("a_shim.c"),
    );
    package(
        &root.join("b"),
        "b",
        "[dependencies]\na = { path = \"../a\" }\n",
        Some("b_shim.c"),
    );
    package(
        &root.join("app"),
        "app",
        "[dependencies]\na = { path = \"../a\" }\n",
        None,
    );
    let app = root.join("app");
    assert_eq!(root_names(&app), ["a", "b"]);
    assert_eq!(linked_shims(&app), ["a_shim.c", "b_shim.c"]);
    fs::remove_dir_all(&root).ok();
}

/// The entry's own dependencies keep their declaration order and all come
/// before anything reached through them.
#[test]
fn direct_dependencies_keep_declaration_order_before_transitive() {
    let root = workspace("order");
    package(&root.join("deep"), "deep", "", Some("deep_shim.c"));
    package(&root.join("zeta"), "zeta", "[dependencies]\ndeep = { path = \"../deep\" }\n", None);
    package(&root.join("alpha"), "alpha", "", None);
    package(
        &root.join("app"),
        "app",
        "[dependencies]\nzeta = { path = \"../zeta\" }\nalpha = { path = \"../alpha\" }\n",
        None,
    );
    let app = root.join("app");
    assert_eq!(root_names(&app), ["zeta", "alpha", "deep"]);
    fs::remove_dir_all(&root).ok();
}

/// D420 go-scope, дофикс №3: the ROOT's `[replace]` (here from the
/// uncommitted `nova.override.toml`) overrides a same-named package on a
/// TRANSITIVE edge too — the shim of the replacement is the one linked.
#[test]
fn root_replace_overrides_transitive_edge_by_name() {
    let root = workspace("root_replace");
    package(&root.join("libx_wrong"), "libx", "", Some("wrong_shim.c"));
    package(&root.join("libx_right"), "libx", "", Some("right_shim.c"));
    package(
        &root.join("mid"),
        "mid",
        "[dependencies]\nlibx = { path = \"../libx_wrong\" }\n",
        None,
    );
    let app = root.join("app");
    package(
        &app,
        "app",
        "[dependencies]\nmid = { path = \"../mid\" }\n",
        None,
    );
    write_file(
        &app.join("nova.override.toml"),
        "[replace]\nlibx = { path = \"../libx_right\" }\n",
    );
    let names = root_names(&app);
    assert_eq!(names, ["mid", "libx_right"], "root replace must reach the transitive edge");
    assert_eq!(linked_shims(&app), ["right_shim.c"]);
    fs::remove_dir_all(&root).ok();
}

/// The mirror case: a DEPENDENCY's own `[replace]` stays inert (Go scope)
/// — the declared source is what the build links.
#[test]
fn dependency_own_replace_stays_inert() {
    let root = workspace("dep_replace");
    package(&root.join("libx_wrong"), "libx", "", Some("wrong_shim.c"));
    package(&root.join("libx_right"), "libx", "", Some("right_shim.c"));
    let mid = root.join("mid");
    package(
        &mid,
        "mid",
        "[dependencies]\nlibx = { path = \"../libx_wrong\" }\n",
        None,
    );
    write_file(
        &mid.join("nova.override.toml"),
        "[replace]\nlibx = { path = \"../libx_right\" }\n",
    );
    package(
        &root.join("app"),
        "app",
        "[dependencies]\nmid = { path = \"../mid\" }\n",
        None,
    );
    let app = root.join("app");
    assert_eq!(root_names(&app), ["mid", "libx_wrong"]);
    assert_eq!(linked_shims(&app), ["wrong_shim.c"]);
    fs::remove_dir_all(&root).ok();
}

/// A dependency whose `[package].name` differs from its key is skipped at
/// any depth, as it was for a direct edge.
#[test]
fn name_mismatch_is_skipped_transitively() {
    let root = workspace("mismatch");
    package(&root.join("lied"), "not_leaf", "", Some("lied_shim.c"));
    package(
        &root.join("mid"),
        "mid",
        "[dependencies]\nleaf = { path = \"../lied\" }\n",
        None,
    );
    package(
        &root.join("app"),
        "app",
        "[dependencies]\nmid = { path = \"../mid\" }\n",
        None,
    );
    let app = root.join("app");
    assert_eq!(root_names(&app), ["mid"]);
    assert!(linked_shims(&app).is_empty());
    fs::remove_dir_all(&root).ok();
}

fn git(args: &[&str], cwd: Option<&Path>) -> String {
    let mut cmd = Command::new("git");
    cmd.args(args);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let out = cmd.output().expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Only the ROOT lock describes the graph. `mid` carries a `nova.lock.toml`
/// pinning `deepdep` to v1.0.0; the entry has no lock. The build must
/// resolve `deepdep` live (the newest matching tag, v2.0.0) exactly as a
/// direct edge would — a dependency's lock must not pin the root's graph.
#[test]
fn dependency_lock_does_not_pin_the_root_graph() {
    let _guard = NOVA_HOME_LOCK.lock().unwrap_or_else(|p| p.into_inner());

    // Git repeats the repository basename in its cache and worktree paths.
    // Keep it short for Windows hosts with a long temporary directory.
    let cache_home = unique("home");
    let deepdep = cache_home.join("deepdep");
    fs::create_dir_all(&deepdep).unwrap();
    let dd = deepdep.to_string_lossy().to_string();
    fs::write(
        deepdep.join("nova.toml"),
        "[package]\nname = \"deepdep\"\nversion = \"1.0.0\"\n[lib]\nsrc = \".\"\n",
    )
    .unwrap();
    fs::write(deepdep.join("core.nv"), "module deepdep.core\n").unwrap();
    git(&["init", "--quiet", &dd], None);
    git(&["-C", &dd, "config", "user.email", "t@t"], None);
    git(&["-C", &dd, "config", "user.name", "t"], None);
    git(&["-C", &dd, "add", "core.nv", "nova.toml"], None);
    git(&["-C", &dd, "commit", "--quiet", "-m", "v1"], None);
    git(&["-C", &dd, "tag", "v1.0.0"], None);
    let old_commit = git(&["-C", &dd, "rev-list", "-n", "1", "v1.0.0"], None);
    fs::write(deepdep.join("core.nv"), "module deepdep.core\n\n// v2\n").unwrap();
    git(&["-C", &dd, "add", "core.nv"], None);
    git(&["-C", &dd, "commit", "--quiet", "-m", "v2"], None);
    git(&["-C", &dd, "tag", "v2.0.0"], None);
    let new_commit = git(&["-C", &dd, "rev-list", "-n", "1", "v2.0.0"], None);
    assert_ne!(old_commit, new_commit);
    let url = deepdep.to_string_lossy().replace('\\', "/");

    let root = workspace("foreign_lock");
    let mid = root.join("mid");
    package(
        &mid,
        "mid",
        &format!("[dependencies]\ndeepdep = {{ git = \"{}\", version = \">=1.0.0\" }}\n", url),
        None,
    );
    // `mid`'s own lock, as `nova update` would have written it at v1.0.0.
    fs::write(
        &mid.join("nova.lock.toml"),
        LockFile {
            version: LOCK_VERSION,
            packages: vec![LockedDep {
                name: "deepdep".to_string(),
                source: LockedSource::Git {
                    url: url.clone(),
                    pin: "version:>=1.0.0".to_string(),
                    commit: old_commit.clone(),
                    version: Some("1.0.0".to_string()),
                },
            }],
        }
        .render(),
    )
    .unwrap();
    let app = root.join("app");
    package(
        &app,
        "app",
        "[dependencies]\nmid = { path = \"../mid\" }\n",
        None,
    );

    std::env::set_var("NOVA_HOME", &cache_home);
    let roots = resolved_dependency_roots(&app);
    // Resolve before the cache is removed.
    let deep = roots.get(1).map(|p| p.canonicalize().expect("deepdep checkout exists"));
    std::env::remove_var("NOVA_HOME");

    fs::remove_dir_all(&root).ok();
    fs::remove_dir_all(&cache_home).ok();

    assert_eq!(roots.len(), 2, "mid + deepdep, got {:?}", roots);
    assert_eq!(
        roots[0].file_name().and_then(|s| s.to_str()),
        Some("mid")
    );
    let deep = deep.expect("deepdep root collected");
    let on_path = |commit: &str| deep.components().any(|c| c.as_os_str() == commit);
    assert!(
        on_path(&new_commit),
        "unlocked root must resolve deepdep live to v2.0.0 ({}), got {}",
        new_commit,
        deep.display()
    );
    assert!(
        !on_path(&old_commit),
        "a dependency's own nova.lock.toml must not pin the root graph to v1.0.0 ({}): {}",
        old_commit,
        deep.display()
    );
}
