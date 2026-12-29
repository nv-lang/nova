//! Plan 28: `nova` CLI — единая точка входа для пользователя.
//!
//! `nova test`, `nova build`, `nova run`, `nova check`, `nova regen-runtime`.
//! Заменяет run_tests.ps1 / run_tests.sh / regen_runtime.ps1.
//!
//! `nova-codegen` CLI сохраняется нетронутым — используется IDE, CI, отладкой.

use anyhow::{anyhow, bail, Result};
use clap::{Parser, Subcommand};
use std::hash::{Hash, Hasher};
use std::collections::hash_map::DefaultHasher;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use nova_codegen::test_runner;

mod bench;
mod build_cache;
#[cfg(target_os = "windows")]
#[allow(dead_code)] // compatibility build path superseded by cmd_build_oracle (task 092); kept for reference
mod carina_build;
mod daemon;
mod features_args;

// ---------- Plan 36 R7: structured CLI error types ----------

/// Plan 36 R7: usage error — bad flag, path not found, wrong extension,
/// no nova.toml. Mapped to exit code **2** (distinct from diagnostic
/// failures which are exit=1).
///
/// Cargo-style: 0 = success, 1 = diagnostic, 2 = usage, 101 = panic.
#[derive(Debug)]
struct UsageError(String);

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for UsageError {}

/// Helper: создаёт UsageError-wrapped anyhow::Error.
fn usage_err(msg: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(UsageError(msg.into()))
}

/// The one place that answers "is this path a Nova entry point?".
///
/// Registry 821: the rule lived as a COPIED LINE in eight commands, and the copy
/// is exactly why it was both missing and too strict. `cmd_doc` had no copy at
/// all -- `nova doc hello.txt` exited 0 and printed an empty document, a silent
/// success on garbage input, which is the worst outcome this project recognises
/// (class 770). And every copy compared case-SENSITIVELY, so `nova check HELLO.NV`
/// was refused on a case-insensitive filesystem while `nova check hello.nv` on the
/// SAME file succeeded: the answer depended on how the user typed the argument,
/// not on what the file is. One door means the eight commands cannot disagree,
/// because there is no longer anything for them to disagree about.
///
/// Case-insensitive on purpose: `.NV` and `.Nv` name the same file as `.nv` on
/// Windows and on macOS's default filesystem, and refusing one spelling of a file
/// we would happily compile under another is a refusal with no meaning behind it.
pub(crate) fn require_nova_source(p: &std::path::Path) -> anyhow::Result<()> {
    let is_nv = p
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("nv"));
    if is_nv {
        Ok(())
    } else {
        Err(usage_err(format!("not a Nova source: {}", p.display())))
    }
}

// ---------- CLI definition ----------

#[derive(Parser)]
#[command(
    name = "nova",
    version,
    about = "Nova language CLI — build, run, test Nova programs"
)]
struct Cli {
    /// Plan 36 R10: color control. `auto` (default) detects via env,
    /// `always` forces ANSI even in pipes, `never` disables completely.
    /// Respects NO_COLOR, CLICOLOR, CLICOLOR_FORCE, CI, TERM=dumb env vars.
    #[arg(long, global = true, default_value = "auto",
          value_parser = ["auto", "always", "never"])]
    color: String,

    /// D99 amendment 2026-12-15: the enabled feature set for `feature.<name>`
    /// in `#cfg`. The list replaces `NOVA_FEATURES` outright -- it does not
    /// add to it. Comma-separated; `--features=` is the empty set. Without the
    /// flag the variable is used as inherited.
    #[arg(long = "features", global = true, value_name = "LIST[,LIST...]")]
    features: Vec<String>,

    /// Plan 197 (EXPERIMENTAL, owner-approved): opt-in strict effect
    /// checking. Adds one diagnostic on top of the normal checker:
    /// `E_UNDECLARED_TRANSITIVE_EFFECT` (calling a fn/method whose signature
    /// carries effect `E` from a fn that neither declares `E` nor handles it
    /// via an enclosing `with E = …` block -- D62 §Rule 1's default
    /// warning promoted to a hard error). No language-semantics
    /// change: OFF by default, `nova check`/`build`/`test` behavior is
    /// byte-identical without this flag. See spec/decisions/04-effects.md
    /// D62 and spec/open-questions.ru.md.
    #[arg(long = "strict-effects", global = true)]
    strict_effects: bool,

    /// Enable SMT verification of contracts (`requires`/`ensures`/`invariant`/
    /// `axiom`) during compilation. **OFF BY DEFAULT** -- decision
    /// of the owner 2026-08-08 (registry 221.1 #437): a phased measurement showed that
    /// `verify_module` consumed **47 % of all checker time**, running on every
    /// module, including modules without a single contract.
    ///
    /// SAFETY IS NOT AFFECTED: the verification result is used ONLY to
    /// REMOVE runtime checks (proven contracts, index bounds,
    /// overflows → zero-cost release). No proof → nothing is
    /// elided → EVERYTHING is checked at runtime. The flag affects the speed
    /// of compilation and the speed of the resulting program, not its correctness.
    ///
    /// Enable for release builds that need check elision, and for measurements.
    #[arg(long = "verify", global = true)]
    verify: bool,

    // ─────────────────────────────────────────────────────────────────────
    // Plan 123.6.1 (V6.1): field-cache sugar CLI flags — global. Translate
    // to NOVA_FIELD_CACHE_* env vars before subcommand dispatch.
    // Env vars still respected when CLI flags absent.
    // ─────────────────────────────────────────────────────────────────────
    /// Disable Plan 123 field caching entirely (umbrella escape hatch).
    /// Equivalent to `NOVA_FIELD_CACHE=0`.
    #[arg(long = "no-field-cache", global = true)]
    no_field_cache: bool,
    /// Disable Plan 123.2 LICM phase (D218).
    #[arg(long = "no-field-cache-licm", global = true)]
    no_field_cache_licm: bool,
    /// Disable Plan 123.3 pure-call cache phase (D219).
    #[arg(long = "no-field-cache-pure", global = true)]
    no_field_cache_pure: bool,
    /// Disable Plan 123.4 chain cache phase (D217 amend V4).
    #[arg(long = "no-field-cache-chain", global = true)]
    no_field_cache_chain: bool,
    /// Disable Plan 123.7 IPA refinements (D223 amend V7.1).
    #[arg(long = "no-field-cache-ipa", global = true)]
    no_field_cache_ipa: bool,
    /// D217 V1 cache threshold (default 2). Min reads to cache @field.
    #[arg(long = "field-cache-threshold", global = true, value_name = "N")]
    field_cache_threshold: Option<usize>,
    /// D218 LICM threshold (default 2). Min reads inside loop.
    #[arg(long = "field-cache-licm-threshold", global = true, value_name = "N")]
    field_cache_licm_threshold: Option<usize>,
    /// D219 pure-call threshold (default 2). Min @<method>() calls.
    #[arg(long = "field-cache-pure-threshold", global = true, value_name = "N")]
    field_cache_pure_threshold: Option<usize>,
    /// D217 V4 chain threshold (default 2). Min chain occurrences.
    #[arg(long = "field-cache-chain-threshold", global = true, value_name = "N")]
    field_cache_chain_threshold: Option<usize>,
    /// Per-fn cap across all layers (default 8).
    #[arg(long = "field-cache-max", global = true, value_name = "N")]
    field_cache_max: Option<usize>,
    /// Per-loop LICM cap (default 4).
    #[arg(long = "field-cache-licm-max", global = true, value_name = "N")]
    field_cache_licm_max: Option<usize>,
    /// Chain max depth (default 4, min 2).
    #[arg(long = "field-cache-chain-depth", global = true, value_name = "N")]
    field_cache_chain_depth: Option<usize>,
    /// Plan 123.6.3 (V6.3, 2026-06-02): IPA iterative-closure cap
    /// (default 10, range 1..=1024). Forensic-only — converges in ≤3
    /// for typical call graphs; Plan 123.7.3 SCC will supersede.
    #[arg(long = "field-cache-ipa-iter", global = true, value_name = "N")]
    field_cache_ipa_iter: Option<usize>,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Type-check Nova source files or directories.
    ///
    /// Polymorphic positional path: file → single check, directory → recursive walk.
    /// Multiple paths supported. Empty → check current workspace (walks parents
    /// up to nova.toml).
    Check {
        /// Paths to check (files or directories). If empty, uses workspace root.
        #[arg(num_args = 0..)]
        paths: Vec<PathBuf>,
        /// Number of parallel workers (0 = num_cpus, default 0).
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Show only failures and summary (no per-file `ok:` lines).
        #[arg(long, short = 'q', conflicts_with = "verbose")]
        quiet: bool,
        /// Show extra info per file (timing, expanded warnings).
        #[arg(long, short = 'v', conflicts_with = "quiet")]
        verbose: bool,
        /// List files that would be checked, without checking. Useful for
        /// debugging --skip / implicit-excludes.
        #[arg(long)]
        list: bool,
        /// Output format. `human` (default) — colored per-file; `short` —
        /// `file:line:col: msg` for grep. JSON/SARIF/JUnit -- sub-plan 36.A.
        #[arg(long, default_value = "human", value_parser = ["human", "short"])]
        format: String,
        /// Include std/runtime/ (auto-gen, normally skipped).
        #[arg(long = "include-runtime")]
        include_runtime: bool,
        /// Skip files whose path matches this substring (repeatable).
        #[arg(long = "skip", value_name = "PATTERN")]
        skip: Vec<String>,
        /// Plan 123.5 (D217 §6 amend V5): emit field-cache analysis
        /// report per method. Shows D217/D218/D219/chain cache
        /// decisions that would be inserted at codegen.
        #[arg(long = "explain-cache")]
        explain_cache: bool,
        /// Plan 123.6 (V6): emit aggregated telemetry — % methods
        /// affected, median/p99 caches/method, per-layer breakdown.
        /// Human-readable summary on stdout.
        #[arg(long = "telemetry-cache")]
        telemetry_cache: bool,
        /// Plan 123.6 (V6): emit telemetry in JSON format (machine-
        /// readable). Requires --telemetry-cache.
        #[arg(long = "telemetry-json")]
        telemetry_json: bool,
        /// Plan 123.6.1 (V6.1): compare current telemetry with baseline
        /// JSON file. If methods_affected_pct drops >5% OR
        /// caches_total drops >10% → exit code 1 (CI regression
        /// gate). Requires --telemetry-cache.
        #[arg(long = "telemetry-baseline", value_name = "FILE")]
        telemetry_baseline: Option<PathBuf>,
        /// Plan 123.6.3 (V6.3): override the V6.1 affected-percentage
        /// drop gate. Default 5.0 (percentage points). Negative drops
        /// larger than this magnitude fail. Requires --telemetry-baseline.
        #[arg(long = "telemetry-gate-affected-drop", value_name = "F")]
        telemetry_gate_affected_drop: Option<f64>,
        /// Plan 123.6.3 (V6.3): override the V6.1 caches-total drop
        /// gate. Default 10.0 (percent of baseline). Requires
        /// --telemetry-baseline.
        #[arg(long = "telemetry-gate-caches-drop", value_name = "F")]
        telemetry_gate_caches_drop: Option<f64>,
        /// Plan 185: run convention W_* rules (the `nova lint` registry)
        /// inside check -- the same rules over the SAME registry.
        #[arg(long = "lint")]
        lint: bool,
    },
    /// Plan 185: machine checks of conventions (registry W_* rules).
    ///
    /// Runs the registry of convention rules (lints.rs::CONV_RULES) over
    /// .nv files WITHOUT type-check/codegen. Output -- check format
    /// (`file:line:col: warning: text [W_ID]`). Without `--deny` findings --
    /// are informational (`warning`, exit 0); with `--deny` -- a CI/acceptance
    /// hard gate (`error`, exit 1 on any hit).
    Lint {
        /// Paths (files or directories). If empty, uses workspace root.
        #[arg(num_args = 0..)]
        paths: Vec<PathBuf>,
        /// Run only the selected rules: `--rule W_X,W_Y`.
        #[arg(long = "rule", value_name = "W_ID[,W_ID...]")]
        rule: Option<String>,
        /// Show the rule registry (id + description) and exit.
        #[arg(long = "list-rules")]
        list_rules: bool,
        /// Include std/runtime/ (auto-gen, normally skipped).
        #[arg(long = "include-runtime")]
        include_runtime: bool,
        /// Skip files whose path matches this substring (repeatable).
        #[arg(long = "skip", value_name = "PATTERN")]
        skip: Vec<String>,
        /// Show only findings and the summary (no per-file ok).
        #[arg(long, short = 'q')]
        quiet: bool,
        /// Plan 185 Ph.3 ([M-185-lint-deny-gate]): CI/acceptance gate (W→E).
        /// Without a value -- deny ALL rules; `--deny=W_X,W_Y` -- only
        /// the listed ones (other findings stay info-`warning`, they do not
        /// fail the run). Denied findings print as `error` and flip
        /// the exit code to 1. Requires `=` for the value (`--deny=W_X`), otherwise
        /// the next token would go into `paths`.
        #[arg(
            long = "deny",
            value_name = "W_ID[,W_ID...]",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = ""
        )]
        deny: Option<String>,
    },
    /// [UNSUPPORTED] Run a Nova file via the interpreter — the
    /// tree-walking interpreter is currently NOT supported; use
    /// `nova build <file>` or `nova test` (C codegen) instead.
    Run {
        file: PathBuf,
    },
    /// Plan 03.1 Ph.5: add a dependency to `[dependencies]` in nova.toml
    /// of the current package and update nova.lock.toml.
    Add {
        /// Dependency name (must match the package's `[package].name`).
        name: String,
        /// Local path dependency: path to the package directory.
        #[arg(long, value_name = "DIR", conflicts_with = "git")]
        path: Option<String>,
        /// Plan 204 follow-up fix #2 (owner correction #3): allow a `--path`
        /// that leaves the current git repository, writing it as a bare
        /// `path` in `[dependencies]` (old behaviour). Without the flag such a
        /// `--path` is rejected with a hint (git form + nova.override.toml
        /// [replace]) -- a path outside the repo is not clone-safe.
        #[arg(long, requires = "path")]
        allow_external_path: bool,
        /// Git dependency: repository URL.
        #[arg(long, value_name = "URL")]
        git: Option<String>,
        /// Git pin: tag (only with --git).
        #[arg(long, requires = "git", conflicts_with_all = ["branch", "rev", "version"])]
        tag: Option<String>,
        /// Git pin: branch (only with --git).
        #[arg(long, requires = "git", conflicts_with_all = ["tag", "rev", "version"])]
        branch: Option<String>,
        /// Git pin: commit / rev (only with --git).
        #[arg(long, requires = "git", conflicts_with_all = ["tag", "branch", "version"])]
        rev: Option<String>,
        /// Plan 03.2: git pin by semver range (`^1.2`) -- only with --git.
        #[arg(long, requires = "git", conflicts_with_all = ["tag", "branch", "rev"])]
        version: Option<String>,
    },
    /// Plan 03.1 Ph.5 / 03.2 Ph.4: re-resolve git dependencies and
    /// update nova.lock.toml. Without an argument -- all git dependencies.
    Update {
        /// Dependency name to update (optional -- otherwise all git ones).
        name: Option<String>,
        /// Plan 03.2: pin an exact version --
        /// `nova update --precise foo@1.2.3`.
        #[arg(long, value_name = "NAME@VERSION", conflicts_with = "name")]
        precise: Option<String>,
    },
    /// Plan 03.4: effect-surface of a package -- the aggregated effects of its
    /// public API ("uses Net, Fs").
    Info {
        /// Path to the package (.nv file / directory) or a dependency name from
        /// `[dependencies]` of the current package.
        target: String,
        /// Output format.
        #[arg(long, default_value = "human", value_parser = ["human", "json"])]
        format: String,
        /// Plan 03.4 Ph.2: compare the effect-surface with a baseline
        /// package/version (a path or a dependency name).
        #[arg(long, value_name = "PATH|dep")]
        diff: Option<String>,
        /// With `--diff`: a non-zero exit code if new
        /// effects appeared (a CI gate against supply-chain risk).
        #[arg(long = "fail-on-new", requires = "diff")]
        fail_on_new: bool,
    },
    /// Plan 45 / D107: produce documentation for a Nova source file.
    ///
    /// MVP: one file at a time, output to stdout. Supported formats:
    /// `markdown` (default), `json` (D107 schema v1).
    Doc {
        /// Path to a `.nv` file or directory. Optional when `--json-schema` is used.
        #[arg(num_args = 0..=1)]
        file: Option<PathBuf>,
        /// Output format: `markdown` (default) or `json`.
        #[arg(long = "format", default_value = "markdown")]
        format: String,
        /// Print the embedded JSON Schema 2020-12 and exit (offline-
        /// validation, IDE auto-completion, LLM prompt context).
        #[arg(long = "json-schema")]
        json_schema: bool,
        /// Include private (non-exported) items in output.
        /// By default only items marked `export` are documented.
        #[arg(long = "include-private")]
        include_private: bool,
        /// Plan 45 Ph.7: run doc-tests (`nova` fenced code blocks) instead
        /// of rendering. Reports pass/fail/skipped per test.
        #[arg(long = "test")]
        run_doc_tests: bool,
        /// Plan 45 Ph.14: validate doc-content without rendering. Reports
        /// broken intra-doc-links and missing summaries; exits non-zero
        /// on any issue. Useful in CI.
        #[arg(long = "check")]
        check: bool,
        /// Plan 45 Ph.15: re-render on file change (mtime poll, 500ms).
        /// Ctrl-C to exit. Works with --format and --check.
        #[arg(long = "watch")]
        watch: bool,
        /// Plan 45 Ph.21.6 / D105: report doc-coverage metrics
        /// (% items with summary, broken down by kind). Useful in CI.
        #[arg(long = "coverage")]
        coverage: bool,
        /// Plan 45 Ph.33.2: doc-coverage CI gate. If `--coverage-threshold N`
        /// is given (0-100), exit with a non-zero code if % documented items <
        /// threshold. Useful as a CI step: `nova doc <dir> --coverage --coverage-threshold 80`.
        #[arg(long = "coverage-threshold", value_name = "PERCENT")]
        coverage_threshold: Option<u32>,
        /// Plan 45 Ph.24.13: number of parallel parse jobs for workspace mode.
        /// Default 0 = auto (uses all logical CPUs). Ignored for single-file.
        #[arg(long = "jobs", default_value = "0")]
        jobs: usize,
        /// Plan 45 Ph.24.10: diff two JSON doc outputs for semver change detection.
        /// Usage: nova doc --diff old.json new.json
        /// Exit code: 0 = no breaking changes, 1 = major, 2 = minor, 3 = patch.
        #[arg(long = "diff", num_args = 2, value_names = ["OLD", "NEW"])]
        diff: Option<Vec<PathBuf>>,
        /// Plan 45 Ph.24.9: scan workspace directory for call-sites and attach
        /// top-3 usage examples to each documented fn. Accepts a path to the
        /// workspace root (all *.nv files scanned recursively).
        #[arg(long = "scrape-examples", value_name = "WORKSPACE")]
        scrape_examples: Option<PathBuf>,
        /// Plan 45 Ph.25.1: treat diagnostic warnings as errors. With
        /// `--strict`, the command exits non-zero if any warnings were
        /// produced (malformed doc-attrs, unknown doc-test modifiers,
        /// ambiguous intra-doc-links). Useful in CI to enforce clean docs.
        #[arg(long = "strict")]
        strict: bool,
        /// Plan 45 Ph.25.4: mutation testing for contracts. Generates
        /// mutants (`>` ↔ `>=`, `==` ↔ `!=`, drop `requires`) for each
        /// function with contracts; reports survived mutants (under-tested
        /// boundaries). Nova-unique -- none of rustdoc/godoc/typedoc
        /// does mutation testing for specifications.
        ///
        /// Default -- a text-based heuristic (fast, ~1ms per mutant).
        /// `--real-exec` — actually run mutated doc-tests (true positive
        /// guarantee, ~100ms per mutant per test).
        #[arg(long = "mutate-contracts")]
        mutate_contracts: bool,
        /// Plan 45 Ph.28.2: enable real-exec mode for `--mutate-contracts`.
        /// Substitutes mutated_expr in the source and actually runs doc-tests
        /// through test_runner. Slower (~100ms per mutant per test) but
        /// gives a true positive guarantee. Without the flag -- the text heuristic.
        #[arg(long = "real-exec", requires = "mutate_contracts")]
        real_exec: bool,
        /// Plan 45 Ph.31.4: write multi-page HTML output to directory.
        /// Each module → separate file (`<module.path>.html`). `index.html`
        /// -- workspace overview. Only valid with `--format html`.
        #[arg(long = "output-dir", value_name = "DIR")]
        output_dir: Option<PathBuf>,
    },
    /// Plan 45 Ph.32.1 -- query JSON doc output via DSL.
    ///
    /// Reads `nova doc --format json` output, filters items by a query DSL,
    /// prints matched results as compact JSON.
    ///
    /// Query syntax: comma-separated key=value pairs. Supported keys:
    /// `kind`, `name`, `module`, `module-prefix`, `capability`, `effect`,
    /// `has-contracts`, `verified`, `stability`, `deprecated`.
    ///
    /// Examples:
    ///   nova doc-query out.json "kind=fn,capability=pure"
    ///   nova doc-query out.json "name=add,has-contracts=true"
    ///   nova doc-query out.json "module-prefix=std,effect=Fs"
    ///
    /// Foundation for a future MCP server (Ph.32.2).
    DocQuery {
        /// Path to JSON file produced by `nova doc --format json`.
        json_file: PathBuf,
        /// Query DSL string (see command help for the syntax).
        #[arg(default_value = "")]
        query: String,
    },
    /// Plan 45 Ph.32.3 -- MCP server (JSON-RPC over stdio).
    ///
    /// Reads line-delimited JSON-RPC requests from stdin, writes responses
    /// to stdout. Compatible with MCP clients (Claude Code, MCP Inspector).
    ///
    /// Tools exposed:
    ///   - query_items(query) — search via DSL
    ///   - list_modules() — list module paths
    ///   - get_item(item_id) — fetch full item JSON
    ///
    /// Usage:
    ///   nova doc-mcp <file.nv|file.json>
    ///
    /// MCP client connects, sends `initialize`, then `tools/list`/`tools/call`.
    DocMcp {
        /// Path to .nv source or .json (pre-generated `nova doc --format json`).
        file: PathBuf,
        /// Plan 45 Ph.34.1: run as HTTP server on 127.0.0.1:PORT (POST /mcp).
        /// By default -- a stdio JSON-RPC loop.
        #[arg(long = "port", value_name = "PORT")]
        port: Option<u16>,
    },
    /// Compile a single Nova source file to a native binary.
    ///
    /// **Single file only** — `nova build` produces one binary per invocation
    /// (`-o output` is one path). For multi-file projects, use imports within
    /// the entry-point file. To typecheck multiple files use `nova check <dir>`.
    Build {
        /// Single .nv file (entry-point with `fn main`).
        file: PathBuf,
        /// Output binary path (default: <name>[.exe] next to source).
        #[arg(short = 'o')]
        output: Option<PathBuf>,
        /// Build mode: 'dev' (unoptimized) or 'release' (optimized).
        #[arg(long, default_value = "dev", value_parser = ["dev", "release"])]
        mode: String,
        /// C compiler to use.
        #[arg(long, default_value = "auto", value_parser = ["auto", "clang", "msvc", "gcc"])]
        toolchain: String,
        /// Path to vcvars64.bat (Windows, auto-detected via vswhere).
        #[arg(long)]
        vcvars: Option<PathBuf>,
        /// Path to clang.exe (override auto-detect).
        #[arg(long)]
        clang: Option<PathBuf>,
        /// Compiler timeout in seconds (default: 120).
        #[arg(long, default_value_t = 120)]
        timeout: u64,
        /// Keep .c / .exe / .obj build artifacts after the build.
        #[arg(long = "keep-artifacts")]
        keep_artifacts: bool,
        /// Plan 48 Ph.7.6: max monomorphization-instantiation depth (guards
        /// against polymorphic recursion). Default 500 unless overridden
        /// via env var NOVA_MONO_DEPTH.
        #[arg(long = "mono-depth", value_name = "N")]
        mono_depth: Option<usize>,
        /// Plan 194 A2.1 (replacing Plan 140 Ph.2 / D24 amend `enforce|off`):
        /// contract build-policy. `checked` -- nothing is elided except what is
        /// already proven (default for `--mode dev`). `optimized` (default for
        /// `--mode release`) is currently behaviourally identical to `checked`;
        /// the Z3-driven differences are atoms A2.2+. Legacy `off` and `verified`
        /// are removed -- unproven contracts are ALWAYS checked at runtime under
        /// both modes (static verification is per-fn `#verify`, not a build mode).
        #[arg(long = "contracts", value_parser = ["checked", "optimized"])]
        contracts: Option<String>,
    },
    /// Run Nova tests from directories or files.
    ///
    /// Each positional path is a file or directory (recursive walk).
    /// At least one path is required.
    /// Examples:
    ///   nova test nova_tests             # nova_tests/ only
    ///   nova test std                    # std/ only
    ///   nova test std nova_tests         # both
    ///   nova test std/collections/hashmap.nv  # single file
    Test {
        /// Paths to test (files or directories). Required.
        #[arg(num_args = 0..)]
        paths: Vec<PathBuf>,
        /// Filter by display-name substring.
        #[arg(long)]
        filter: Option<String>,
        /// Number of parallel workers (0 = num_cpus, default 0).
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Output format: 'text', 'json', 'tap', or 'junit'.
        #[arg(long, default_value = "text", value_parser = ["text", "json", "tap", "junit"])]
        format: String,
        /// Build mode: 'dev' (unoptimized) or 'release' (optimized).
        #[arg(long, default_value = "dev", value_parser = ["dev", "release"])]
        mode: String,
        /// C compiler to use.
        #[arg(long, default_value = "auto", value_parser = ["auto", "clang", "msvc", "gcc"])]
        toolchain: String,
        /// Path to vcvars64.bat (Windows, auto-detected via vswhere).
        #[arg(long)]
        vcvars: Option<PathBuf>,
        /// Path to clang.exe (override auto-detect).
        #[arg(long)]
        clang: Option<PathBuf>,
        /// Timeout for each compiler or linker invocation and default test runtime, in seconds.
        #[arg(long, default_value_t = 60)]
        timeout: u64,
        /// Show output of passing tests too.
        #[arg(long, short = 'v')]
        verbose: bool,
        /// Show only failures and summary.
        #[arg(long, short = 'q')]
        quiet: bool,
        /// Path to write last-test-results.json.
        /// Default: <repo>/target/last-test-results.json
        #[arg(long = "results-file")]
        results_file: Option<PathBuf>,
        /// Re-run only tests that failed/timed-out in the last run.
        #[arg(long = "rerun-failed")]
        rerun_failed: bool,
        /// Retry count for transient failures (AV races, etc). Default 0.
        #[arg(long, default_value_t = 0)]
        retries: u32,
        /// Keep .c / .exe / .obj build artifacts after the run.
        #[arg(long = "keep-artifacts")]
        keep_artifacts: bool,
        /// GC backend: 'boehm' (default after Plan 27) or 'malloc' (no GC, internal only).
        /// Reserved for Plan 27 — currently accepted but has no effect.
        #[arg(long, value_parser = ["boehm", "malloc"])]
        gc: Option<String>,
        /// List collected tests without running them.
        #[arg(long)]
        list: bool,
        /// Path to a file containing test names (one per line) to run (exact display-name match).
        #[arg(long = "filter-from")]
        filter_from: Option<PathBuf>,
        /// Shuffle test execution order. Optional seed value; omit for random seed.
        /// Example: --shuffle 42  or  --shuffle (random seed).
        #[arg(long, num_args = 0..=1, value_name = "SEED")]
        shuffle: Option<Option<u64>>,
        /// Skip tests whose display name OR file path contains this substring.
        /// Repeatable: `--skip A --skip B` excludes both.
        /// Example: `nova test std/ --skip std/runtime/`.
        #[arg(long = "skip", value_name = "PATTERN")]
        skip: Vec<String>,
        /// Plan 48 Ph.7.6: max monomorphization-instantiation depth (guards
        /// against polymorphic recursion). Default 500 unless overridden
        /// via env var NOVA_MONO_DEPTH.
        #[arg(long = "mono-depth", value_name = "N")]
        mono_depth: Option<usize>,
        /// Include slow tests (*_slow.nv) in the selected categories.
        #[arg(long)]
        slow: bool,
        /// Select positive (no EXPECT_*) tests [default when no type flag given].
        #[arg(long)]
        positive: bool,
        /// Select EXPECT_COMPILE_ERROR tests.
        #[arg(long = "compile-error")]
        compile_error: bool,
        /// Select EXPECT_RUNTIME_PANIC tests.
        #[arg(long = "panic")]
        panic: bool,
        /// Select EXPECT_TIMEOUT tests.
        #[arg(long = "timeout-type")]
        timeout_type: bool,
        /// Select EXPECT_EXIT tests.
        #[arg(long = "exit")]
        exit: bool,
        /// Select all test types including slow (--positive --compile-error --panic --timeout --exit --slow).
        #[arg(long)]
        full: bool,
        /// With --full: keep every test TYPE but drop `*_slow.nv`. For a lane
        /// that must cover all `EXPECT_*` kinds (so an enumeration cannot go
        /// stale) without letting a stress shape judge it -- the merge gate's
        /// conformance-full step on the `push` tier. The nightly `full` tier
        /// runs without it, so the slow lane still has a caller.
        #[arg(long = "exclude-slow")]
        exclude_slow: bool,
        /// [M-169-timing-report-regression-gate]: if any test exceeds N ms
        /// (total elapsed_ms), after the run print the violators and exit
        /// with code 3. Default: 0 (disabled).
        #[arg(long = "max-test-ms", default_value_t = 0)]
        max_test_ms: u128,
        /// Plan 172.1 U.7.1: after the run, emit the CC-FAIL audit report —
        /// un-expected type-class CC-FAIL leaks on the corpus (the §0-progress
        /// metric) plus a classification of every EXPECT_CC_ERROR fixture.
        /// Tooling-only; changes no compilation.
        #[arg(long = "report-cc-leaks")]
        report_cc_leaks: bool,
    },
    /// Build and run a single Nova test file (used by IDE / CI for one-shot debug).
    #[command(name = "test-build")]
    TestBuild {
        file: PathBuf,
        /// Build mode: 'dev' (unoptimized) or 'release' (optimized).
        #[arg(long, default_value = "dev", value_parser = ["dev", "release"])]
        mode: String,
        /// C compiler to use.
        #[arg(long, default_value = "auto", value_parser = ["auto", "clang", "msvc", "gcc"])]
        toolchain: String,
        /// Path to vcvars64.bat (Windows, auto-detected via vswhere).
        #[arg(long)]
        vcvars: Option<PathBuf>,
        /// Path to clang.exe (override auto-detect).
        #[arg(long)]
        clang: Option<PathBuf>,
        /// Timeout for each compiler or linker invocation and default test runtime, in seconds.
        #[arg(long, default_value_t = 60)]
        timeout: u64,
        /// Keep .c / .exe / .obj build artifacts after the run.
        #[arg(long = "keep-artifacts")]
        keep_artifacts: bool,
        /// GC backend: 'boehm' (default after Plan 27) or 'malloc' (no GC, internal only).
        /// Reserved for Plan 27 — currently accepted but has no effect.
        #[arg(long, value_parser = ["boehm", "malloc"])]
        gc: Option<String>,
        /// Plan 48 Ph.7.6: max monomorphization-instantiation depth (guards
        /// against polymorphic recursion). Default 500 unless overridden
        /// via env var NOVA_MONO_DEPTH.
        #[arg(long = "mono-depth", value_name = "N")]
        mono_depth: Option<usize>,
    },
    /// Regenerate std/runtime/*.nv stubs from the runtime registry.
    #[command(name = "regen-runtime")]
    RegenRuntime {
        /// Only compare — fail if stubs diverge from registry (CI guard).
        #[arg(long)]
        check: bool,
    },
    /// Plan 33.3 Ph.13: Contract inspection commands.
    ///
    /// Subcommands: list, verify, suggest, counterexample.
    /// All output JSON (AI-friendly schema). See docs/contracts-diag-schema.json.
    #[command(subcommand)]
    Contracts(ContractsCmd),
    /// Plan 57: Benchmark commands.
    ///
    /// Subcommands: run, diff, gate.
    /// Runs `bench "..." { measure { ... } }` declarations with Criterion-style
    /// adaptive sampling, statistical analysis (median/MAD/Welch's t-test),
    /// JSON v1 schema output, reproducibility metadata.
    #[command(subcommand)]
    Bench(BenchCmd),
    /// Plan 100.8 / D7: consume-type coverage analyzer.
    ///
    /// Scans a Nova source file or directory, collects all consume-typed
    /// bindings, and reports how many are covered via consume-methods,
    /// errdefer, or okdefer. Useful as a CI hygiene check.
    ///
    /// Exit code: 0 = all covered, 1 = uncovered bindings found, 2 = usage error.
    #[command(name = "consume-analyze")]
    ConsumeAnalyze {
        /// Path to a `.nv` file or directory to analyze.
        path: PathBuf,
        /// Output format: `human` (default) or `json`.
        #[arg(long, default_value = "human", value_parser = ["human", "json"])]
        format: String,
        /// Exit non-zero if any uncovered consume binding is found (CI gate).
        #[arg(long = "fail-on-uncovered")]
        fail_on_uncovered: bool,
    },
    /// Plan 144.0 / H4: may-GC effect-analysis introspection.
    ///
    /// Scans a Nova source file or directory, collects every non-external
    /// function across the module set, runs the whole-program may-GC pre-pass
    /// (`compute_may_gc_set`), and reports per function whether it is provably
    /// `NoGC` (cannot trigger a GC safe-point) or — conservatively — `MayGC`,
    /// plus a summary. The lattice default is MayGC (top); NoGC must be PROVEN.
    ///
    /// COMPILE-TIME introspection only — emits NOTHING into the generated C.
    ///
    /// Exit code: 0 = ok, 2 = usage error.
    #[command(name = "gc-effect-analyze")]
    GcEffectAnalyze {
        /// Path to a `.nv` file or directory to analyze.
        path: PathBuf,
        /// Output format: `text` (default) or `json`.
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },

    /// Plan 144.1 / Ph.1: compute the per-type GC pointer-offset bitmap for every
    /// named type (record / sum / named-tuple / newtype) plus the built-in
    /// `str` value type, and report it. For each type the report lists the
    /// byte-offsets of GC-managed pointer slots in the emitted C layout; sum
    /// types get one bitmap PER variant keyed by tag (the tag at offset 0 is
    /// scalar). Offsets are byte-accurate vs the emitted C struct (reusing the
    /// canonical size/align layout computer).
    ///
    /// COMPILE-TIME introspection only — emits NOTHING into the generated C and
    /// writes NO layout-id into object headers (runtime consumption is Plan
    /// 144.5, out of scope).
    ///
    /// Exit code: 0 = ok, 2 = usage error.
    #[command(name = "gc-layout-analyze")]
    GcLayoutAnalyze {
        /// Path to a `.nv` file or directory to analyze.
        path: PathBuf,
        /// Output format: `text` (default) or `json`.
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Plan 219: resident build-daemon — amortizes dep-lock resolution +
    /// toolchain/libuv detection across `nova build` invocations for this
    /// workspace. Purely a latency optimization: `nova build` behaves
    /// byte-identically with or without a running daemon (falls back to a
    /// normal cold build whenever the daemon is absent/unreachable).
    ///
    /// Subcommands: start, stop, status.
    #[command(subcommand)]
    Daemon(DaemonCmd),
}

/// Plan 219: `nova daemon <subcommand>`.
#[derive(Subcommand)]
enum DaemonCmd {
    /// Start the build-daemon for this workspace (idempotent — reports
    /// "already running" if one is already reachable). Runs detached in
    /// the background; independent of `NOVA_DAEMON` env (explicit command).
    Start,
    /// Stop the running build-daemon for this workspace, if any.
    Stop,
    /// Report whether a build-daemon is running for this workspace, plus
    /// its resident-cache summary (toolchain/libuv/dep-lock ledger).
    Status,
    /// INTERNAL: run the daemon server in THIS process (blocks forever).
    /// Used by `daemon start`'s detached re-exec and by auto-spawn on the
    /// first `nova build` (under `NOVA_DAEMON=1`) — not intended for
    /// direct interactive use (foreground use is fine for debugging: it
    /// just means Ctrl+C is how you stop it instead of `daemon stop`).
    #[command(hide = true)]
    Serve,
}

/// Plan 57: `nova bench <subcommand>`.
#[derive(Subcommand)]
enum BenchCmd {
    /// Run benchmarks in a .nv file. Compiles in release-mode, runs,
    /// collects samples, prints a table + optionally JSON/CSV/markdown.
    Run {
        /// Path to a .nv file containing `bench "..." { ... }` declarations.
        file: PathBuf,
        /// Substring filter — comma-separated bench-name fragments.
        #[arg(long, value_name = "PATTERN")]
        filter: Option<String>,
        /// Override sample count (default 100).
        #[arg(long)]
        samples: Option<u64>,
        /// Override warmup duration in ms (default 500).
        #[arg(long = "warmup-ms")]
        warmup_ms: Option<u64>,
        /// Override per-bench time budget in seconds (default 10).
        #[arg(long = "time-budget")]
        time_budget_s: Option<u64>,
        /// Worker count of the runtime (NOVA_MAXPROCS) for the bench process.
        /// Default 1 (single-worker timings, Plan 83.1 F.5); `--maxprocs 4`
        /// runs on four workers so contention costs are measured.
        #[arg(long)]
        maxprocs: Option<u32>,
        /// GC backend (malloc|boehm). Default boehm (Plan 27).
        #[arg(long, default_value = "boehm")]
        gc: String,
        /// Build mode (release|dev). Release is preferred for bench
        /// (5-20× faster + stable timings); dev is fallback when
        /// release-mode requires lld (linux LTO). Default: release.
        #[arg(long, default_value = "release")]
        mode: String,
        /// Toolchain (auto|clang|msvc|gcc).
        #[arg(long, default_value = "auto")]
        toolchain: String,
        /// Path to vcvars64.bat (Windows MSVC).
        #[arg(long)]
        vcvars: Option<PathBuf>,
        /// Explicit clang path.
        #[arg(long)]
        clang: Option<PathBuf>,
        /// Compile timeout in seconds.
        #[arg(long, default_value_t = 120)]
        compile_timeout: u64,
        /// Bench process run timeout in seconds.
        #[arg(long, default_value_t = 600)]
        run_timeout: u64,
        /// Keep intermediate .c / .exe artifacts in tmp dir (debug).
        #[arg(long)]
        keep_artifacts: bool,
        /// Override mono instantiation depth limit.
        #[arg(long, value_name = "N")]
        mono_depth: Option<usize>,
        /// Write JSON v1 result to file.
        #[arg(long = "out")]
        out_json: Option<PathBuf>,
        /// Write CSV result to file.
        #[arg(long = "out-csv")]
        out_csv: Option<PathBuf>,
        /// Write markdown result to file (for PR comment).
        #[arg(long = "out-md")]
        out_md: Option<PathBuf>,
        /// Plan 57.B.2: Criterion-compatible JSON output directory.
        /// Layout: `<dir>/<safe-name>/new/{estimates,sample,benchmark}.json`.
        /// Compatible with cargo-criterion --message-format=criterion.
        #[arg(long = "out-criterion")]
        out_criterion: Option<PathBuf>,
        /// Plan 57.A.5: profile mode (cpu|heap|gc) + output path.
        /// CPU = wraps samply (must be installed via `cargo install samply`).
        #[arg(long = "profile", value_names = ["MODE", "OUT"], num_args = 2)]
        profile: Option<Vec<String>>,
        /// Plan 57.G.4: ASCII histogram per bench after the table
        /// (Unicode block chars, 40 buckets, M=median + [ ] Tukey fences).
        #[arg(long)]
        histogram: bool,
    },
    /// Compare two bench JSON results. Outputs Welch's t-test p-values
    /// + geomean delta + reproducibility check.
    Diff {
        /// Baseline JSON (older / reference).
        baseline: PathBuf,
        /// New JSON (recent / candidate).
        new: PathBuf,
        /// Output format (terminal|markdown|json).
        #[arg(long, default_value = "terminal")]
        format: String,
        /// Plan 57.F.2: AI regression interpretation. Opt-in — sends
        /// diff + git context to LLM (NOVA_AI_API_KEY required).
        #[arg(long)]
        explain: bool,
        /// Override AI config path (default: ~/.nova-ai.toml).
        #[arg(long = "ai-config")]
        ai_config: Option<PathBuf>,
        /// Override max tokens (default: 4000).
        #[arg(long = "ai-max-tokens")]
        ai_max_tokens: Option<u32>,
        /// AI dry-run: print would-be request body without API call.
        #[arg(long = "ai-dry-run")]
        ai_dry_run: bool,
        /// Baseline git SHA (for diff context). Auto-detected from
        /// JSON metadata if possible.
        #[arg(long = "baseline-sha")]
        baseline_sha: Option<String>,
        /// New git SHA (for diff context). Auto-detected from JSON.
        #[arg(long = "new-sha")]
        new_sha: Option<String>,
    },
    /// CI gate — apply thresholds from bench.toml. Exit 0 = pass, 1 = regress.
    Gate {
        /// Baseline JSON.
        baseline: PathBuf,
        /// New JSON.
        new: PathBuf,
        /// Path to bench.toml (default: ./bench.toml).
        #[arg(long)]
        config: Option<PathBuf>,
        /// Path to .nova-bench-noise.json (Plan 57.A.3 auto noise-floor).
        /// Default: ./.nova-bench-noise.json if present.
        #[arg(long = "noise")]
        noise: Option<PathBuf>,
    },
    /// Plan 57.A.3: Auto-calibrate noise floor from N repeated runs of
    /// same baseline. Saves to .nova-bench-noise.json (machine-specific).
    Calibrate {
        /// JSON result files (>= 2) from repeated runs of the same source.
        #[arg(required = true, num_args = 2..)]
        runs: Vec<PathBuf>,
        /// Output noise floor JSON path.
        #[arg(long, default_value = ".nova-bench-noise.json")]
        out: PathBuf,
    },
    /// Plan 57.B.4: Diagnose CPU instructions counter availability.
    /// Linux: tries perf_event_open + measures known loop. Other OS: stub.
    #[command(name = "cpu-instr-check")]
    CpuInstrCheck,
    /// Plan 57.F.3: Diagnose memory bandwidth measurement availability.
    /// Linux: probes /sys/devices/uncore_imc_* + tries LLC-miss perf
    /// counter. Other OS: prints stub message.
    #[command(name = "membw-check")]
    MembwCheck,
    /// Plan 57.H.2: Hyperfine-style cross-binary timing — wall-clock
    /// measurement of arbitrary external commands. Output schema-compatible
    /// with `nova bench diff` (per-binary entry in JSON v1).
    ///
    /// Example:
    ///   nova bench hyperfine \
    ///     "old=./nova-old build large.nv" \
    ///     "new=./nova-new build large.nv" \
    ///     --samples 10 --warmup 2 --out result.json
    /// Plan 57.H.3: Run binary under Valgrind Callgrind, deterministic
    /// CPU instructions count (cross-platform fallback to perf_event_open
    /// Linux-only). Works on macOS + Linux with valgrind installed.
    ///
    /// Example:
    ///   nova bench callgrind ./my-bench --gc malloc --cache-sim
    Callgrind {
        /// Executable path.
        binary: PathBuf,
        /// Args for executable.
        #[arg(num_args = 0..)]
        args: Vec<String>,
        /// Enable cache simulation (I1/D1/LL miss counts). Slower.
        #[arg(long = "cache-sim")]
        cache_sim: bool,
        /// Optional cwd for command.
        #[arg(long = "workdir")]
        workdir: Option<PathBuf>,
        /// JSON output path for CallgrindResult.
        #[arg(long = "out")]
        out: Option<PathBuf>,
    },
    /// Plan 57.H.3: Check valgrind availability + version.
    #[command(name = "callgrind-check")]
    CallgrindCheck,
    Hyperfine {
        /// Specs: each "name=binary args..." or just "binary args...".
        #[arg(required = true, num_args = 1..)]
        specs: Vec<String>,
        /// Warmup runs (discarded). Default 3.
        #[arg(long, default_value_t = 3)]
        warmup: u32,
        /// Sample runs (kept). Default 10.
        #[arg(long, default_value_t = 10)]
        samples: u32,
        /// Per-command timeout seconds. Default 300 (5 min).
        #[arg(long = "timeout", default_value_t = 300)]
        timeout_secs: u64,
        /// Optional cwd for commands.
        #[arg(long = "workdir")]
        workdir: Option<PathBuf>,
        /// JSON output path (default: print to stdout).
        #[arg(long = "out")]
        out: Option<PathBuf>,
    },
    /// Plan 57.D.4: Print recommended history branch name based on
    /// NOVA_BENCH_RUNNER_ID env (multi-runner CI matrix support).
    /// Returns `bench-history` if env is not set, otherwise `bench-history-<id>`.
    #[command(name = "runner-branch")]
    RunnerBranch,
    /// Plan 57.E.5: detect changepoints (anomalies) in historical median
    /// time-series per bench via PELT algorithm. Identifies regimes
    /// where perf significantly shifted (≥5% delta).
    #[command(name = "history-anomalies")]
    HistoryAnomalies {
        /// Branch (default: auto = NOVA_BENCH_RUNNER_ID-aware).
        #[arg(long, default_value = "auto")]
        branch: String,
        /// Output format (text|json).
        #[arg(long, default_value = "text")]
        format: String,
    },
    /// Plan 57.F.1: SSH distributed bench coordination.
    /// Subcommands: list (configured remotes), ping (health), run.
    #[command(subcommand)]
    Remote(BenchRemoteCmd),
    /// Plan 57.C.8: Measure per-pass compile time for corpus file(s).
    /// Wraps nova build with NOVA_PERF_TIMER=1; parses __PERF__ markers.
    Corpus {
        /// .nv file or directory with .nv files.
        path: PathBuf,
        /// JSON output (default: terminal table).
        #[arg(long)]
        json: bool,
        /// Plan 57.D.5: HTML compiler-perf dashboard output path.
        /// Generates echarts stacked bar chart per-file + detail table.
        #[arg(long)]
        html: Option<PathBuf>,
        /// Custom echarts URL (for offline mode).
        #[arg(long = "echarts-url",
              default_value = "https://cdn.jsdelivr.net/npm/echarts@5.4.3/dist/echarts.min.js")]
        echarts_url: String,
        /// Build mode (release|dev).
        #[arg(long, default_value = "release")]
        mode: String,
        /// Toolchain (auto|clang|msvc).
        #[arg(long, default_value = "auto")]
        toolchain: String,
        /// GC backend (malloc|boehm).
        #[arg(long, default_value = "boehm")]
        gc: String,
    },
    /// Plan 123.6.2.1 (V6.2.1): Real wall-clock measurement of field-cache
    /// runtime impact. Builds each file twice (NOVA_FIELD_CACHE=1 vs =0),
    /// runs N samples per variant, reports median, speedup, and the V6.2
    /// static cycle estimate side-by-side for cross-validation.
    ///
    /// Example:
    ///   nova bench field-cache nova_tests/plan123_6_2_1/ \
    ///     --samples 11 --warmup 2 --out fc-wallclock.json
    ///   nova bench field-cache prog.nv \
    ///     --baseline base.json --gate-regression-pp 2.5
    #[command(name = "field-cache")]
    FieldCache {
        /// Single .nv file or directory of .nv files (recursive).
        path: PathBuf,
        /// Samples per variant after warmup. Default 11.
        #[arg(long, default_value_t = 11)]
        samples: u32,
        /// Warmup runs per variant (discarded). Default 2.
        #[arg(long, default_value_t = 2)]
        warmup: u32,
        /// Build mode (release|dev). Default release.
        #[arg(long, default_value = "release")]
        mode: String,
        /// Toolchain (auto|clang|msvc|gcc).
        #[arg(long, default_value = "auto")]
        toolchain: String,
        /// GC backend (malloc|boehm). Reserved for future `nova build --gc`.
        #[arg(long, default_value = "boehm")]
        gc: String,
        /// Build timeout in seconds (per variant).
        #[arg(long = "build-timeout", default_value_t = 120)]
        build_timeout: u64,
        /// Per-run timeout in seconds.
        #[arg(long = "run-timeout", default_value_t = 60)]
        run_timeout: u64,
        /// JSON output path.
        #[arg(long = "out")]
        out_json: Option<PathBuf>,
        /// Baseline JSON for regression gate (compares geomean_speedup_pct).
        #[arg(long)]
        baseline: Option<PathBuf>,
        /// Regression threshold in percentage points. If
        /// `baseline_geomean − new_geomean > threshold`, exit 1.
        /// Default 2.0 pp.
        #[arg(long = "gate-regression-pp")]
        gate_regression_pp: Option<f64>,
        /// Skip files that fail to build / lack fn main (warn only).
        #[arg(long = "skip-failed")]
        skip_failed: bool,
    },
    /// Plan 57.A.1: Append result JSON to an orphan history branch.
    #[command(name = "history-add")]
    HistoryAdd {
        /// Result JSON to append (output of `nova bench run --out`).
        result: PathBuf,
        /// Orphan branch name (default: bench-history).
        #[arg(long, default_value = "auto")]
        branch: String,
        /// Push to remote after commit.
        #[arg(long)]
        push: bool,
        /// Remote name when --push (default: origin).
        #[arg(long, default_value = "origin")]
        remote: String,
        /// Dry-run: print what would be done, do not commit.
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Plan 57.A.1: List bench history entries (newest first).
    #[command(name = "history-list")]
    HistoryList {
        /// Branch (default: bench-history).
        #[arg(long, default_value = "auto")]
        branch: String,
    },
    /// Plan 57.C.6: squash older history entries per retention policy.
    /// Yearly squash recommended (see docs/dev/perf-conventions.md).
    #[command(name = "history-squash")]
    HistorySquash {
        /// Squash entries older than this date (YYYY-MM-DD UTC).
        #[arg(long = "before-date")]
        before_date: String,
        /// Branch (default: bench-history).
        #[arg(long, default_value = "auto")]
        branch: String,
        /// Push to remote after squash.
        #[arg(long)]
        push: bool,
        /// Remote name when --push.
        #[arg(long, default_value = "origin")]
        remote: String,
        /// Dry-run: print what would be removed, do not commit.
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// Plan 57.A.2: Generate static HTML dashboard from history.
    /// Reads from history orphan branch, writes <out>/index.html +
    /// <out>/bench-<safe>.html per bench, plus <out>/data.json.
    Dashboard {
        /// History branch (default: bench-history).
        #[arg(long = "history-branch", default_value = "auto")]
        history_branch: String,
        /// Output directory (default: dashboard/).
        #[arg(long, default_value = "dashboard")]
        out: PathBuf,
        /// Max history entries to include (newest first).
        #[arg(long = "max-entries", default_value_t = 200)]
        max_entries: usize,
        /// Custom echarts URL (offline = local path).
        #[arg(long = "echarts-url",
              default_value = "https://cdn.jsdelivr.net/npm/echarts@5.4.3/dist/echarts.min.js")]
        echarts_url: String,
    },
}

/// Plan 57.F.1: `nova bench remote <subcommand>`.
#[derive(Subcommand)]
enum BenchRemoteCmd {
    /// List configured remotes from ~/.nova-bench-remotes.toml.
    List {
        /// Override config path (default: ~/.nova-bench-remotes.toml or
        /// $NOVA_BENCH_REMOTES env).
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// SSH health check for one remote.
    Ping {
        /// Remote name.
        name: String,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Parallel bench run on N remotes; gather results into gather-into dir.
    Run {
        /// Bench .nv file path (relative to repo root on remote).
        bench: PathBuf,
        /// Comma-separated remote names (or "all").
        #[arg(long, default_value = "all")]
        remotes: String,
        /// Output directory for per-remote JSON results.
        #[arg(long = "gather-into", default_value = "remote-results")]
        gather_into: PathBuf,
        /// Optional git SHA to checkout before the bench.
        #[arg(long)]
        sha: Option<String>,
        #[arg(long)]
        config: Option<PathBuf>,
    },
}

/// Plan 33.3 Ph.13: `nova contracts <subcommand>`.
#[derive(Subcommand)]
enum ContractsCmd {
    /// List all contracts in a Nova source file.
    List {
        /// Path to .nv file.
        file: PathBuf,
    },
    /// Verify contracts in a Nova source file and output JSON diagnostics.
    Verify {
        /// Path to .nv file.
        file: PathBuf,
        /// SMT backend to use (overrides NOVA_SMT_BACKEND).
        #[arg(long)]
        backend: Option<String>,
    },
    /// Suggest contracts for a function (AI-assisted stubs).
    Suggest {
        /// Path to .nv file.
        file: PathBuf,
        /// Function name.
        fn_name: String,
    },
    /// Show counterexample for a failing contract.
    Counterexample {
        /// Path to .nv file.
        file: PathBuf,
        /// Function name.
        fn_name: String,
        /// Contract index (0-based).
        #[arg(long, default_value_t = 0)]
        contract_id: usize,
    },
}

// ---------- repo root discovery ----------

/// Walk up from CWD until a directory containing `nova.toml` is found.
/// Plan 35 sub-plan 35.B (sync): workspace-aware lookup из CWD. Использует
/// `nova_codegen::test_runner::find_repo_root_from` — тот же helper что
/// test_runner pipeline (D78 AD6: prefer `[workspace]`-marked nova.toml,
/// иначе topmost nova.toml). Без sync nova-cli мог найти первый встреченный
/// nova.toml (nova_tests/nova.toml в nested-repos), что ломало std-import
/// resolve.
fn find_repo_root() -> Result<PathBuf> {
    let cwd = std::env::current_dir()
        .map_err(|e| anyhow!("cannot determine current directory: {:#}", e))?;
    // find_repo_root_from принимает path к файлу — даём ему синтетический
    // path в cwd (parent будет cwd), что симулирует «ищем root от cwd».
    let probe = cwd.join("__novacli_probe__.nv");
    nova_codegen::test_runner::find_repo_root_from(&probe)
        .or_else(|| {
            // Fallback: если canonicalize не сработал (probe не существует),
            // walk вверх от cwd напрямую.
            let mut dir = cwd.clone();
            let mut last_toml_dir: Option<PathBuf> = None;
            loop {
                let toml = dir.join("nova.toml");
                if toml.exists() {
                    if let Ok(content) = std::fs::read_to_string(&toml) {
                        if content.contains("[workspace]") {
                            return Some(dir);
                        }
                    }
                    last_toml_dir = Some(dir.clone());
                }
                match dir.parent() {
                    Some(p) if p != dir => dir = p.to_path_buf(),
                    _ => return last_toml_dir,
                }
            }
        })
        .ok_or_else(|| anyhow!(
            "nova.toml not found — are you inside a Nova project?\n\
             (Searched from {} up to filesystem root.)",
            std::env::current_dir().unwrap_or_default().display()
        ))
}

struct RepoPaths {
    tests_dir: PathBuf,
    stdlib_dir: PathBuf,
    cg_include: PathBuf,
    rt_dir: PathBuf,
    default_results_file: PathBuf,
}

/// env-override для `cg_include`/`rt_dir` — симметрично `NOVA_STD_PATH`
/// (`resolve_std_path`) и `NOVA_GC_LIB_DIR` (`detect_boehm`). Standalone
/// leaf-пакеты (напр. `nova-tls`, Plan 193 Ф.1) не обязаны копировать внутрь
/// себя весь C-рантайм тулчейна (`compiler-codegen/nova_rt/` + libuv
/// submodule) только чтобы слинковать тестовый бинарь — можно указать на
/// монорепу через `NOVA_CG_INCLUDE`/`NOVA_RT_DIR`. Precedence: env → дефолт
/// `repo`-relative (байт-идентично прежнему хардкоду, 0 регрессий).
fn env_path_override(var: &str) -> Option<PathBuf> {
    std::env::var(var)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn resolve_paths(repo: &Path) -> RepoPaths {
    let cg_include = env_path_override("NOVA_CG_INCLUDE")
        .unwrap_or_else(|| repo.join("compiler-codegen"));
    let rt_dir = env_path_override("NOVA_RT_DIR")
        .unwrap_or_else(|| repo.join("compiler-codegen").join("nova_rt"));
    RepoPaths {
        tests_dir: repo.join("nova_tests"),
        stdlib_dir: nova_codegen::manifest::resolve_std_path(repo.as_ref()),
        cg_include,
        rt_dir,
        default_results_file: repo.join("target").join("last-test-results.json"),
    }
}

// ---------- ANSI colors ----------
// Plan 36 R10: `--color auto|always|never` + env detection.
//
// Auto-detection precedence (highest first):
//   1. `--color always|never` CLI flag
//   2. `CLICOLOR_FORCE=1` env → always
//   3. `NO_COLOR=*` env → never (https://no-color.org)
//   4. `CLICOLOR=0` env → never
//   5. `CI=true` env → never (CI logs usually no-ANSI)
//   6. `TERM=dumb` env → never
//   7. default → auto = on (если nothing above triggers)
//
// На Windows ANSI поддерживается в Windows Terminal / modern conhost.
// is-terminal crate отложен (post-MVP); пока default = always on.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorMode {
    Auto,
    Always,
    Never,
}

impl ColorMode {
    fn parse(s: &str) -> Result<Self> {
        match s {
            "auto" => Ok(ColorMode::Auto),
            "always" => Ok(ColorMode::Always),
            "never" => Ok(ColorMode::Never),
            _ => Err(usage_err(format!(
                "invalid --color value `{}` (expected: auto, always, never)", s))),
        }
    }
}

static COLOR_MODE: std::sync::OnceLock<ColorMode> = std::sync::OnceLock::new();

fn set_color_mode(mode: ColorMode) {
    let _ = COLOR_MODE.set(mode);
}

fn colors_enabled() -> bool {
    let mode = COLOR_MODE.get().copied().unwrap_or(ColorMode::Auto);
    match mode {
        ColorMode::Always => true,
        ColorMode::Never => false,
        ColorMode::Auto => {
            // CLICOLOR_FORCE wins over all "off" signals.
            if std::env::var_os("CLICOLOR_FORCE")
                .map(|v| v != "0")
                .unwrap_or(false)
            {
                return true;
            }
            if std::env::var_os("NO_COLOR").is_some() {
                return false;
            }
            if std::env::var("CLICOLOR").as_deref() == Ok("0") {
                return false;
            }
            if std::env::var("CI").as_deref() == Ok("true") {
                return false;
            }
            if std::env::var("TERM").as_deref() == Ok("dumb") {
                return false;
            }
            true
        }
    }
}

fn red(s: &str) -> String {
    if colors_enabled() { format!("\x1b[31m{}\x1b[0m", s) } else { s.to_string() }
}
fn yellow(s: &str) -> String {
    if colors_enabled() { format!("\x1b[33m{}\x1b[0m", s) } else { s.to_string() }
}
fn green(s: &str) -> String {
    if colors_enabled() { format!("\x1b[32m{}\x1b[0m", s) } else { s.to_string() }
}
fn bold(s: &str) -> String {
    if colors_enabled() { format!("\x1b[1m{}\x1b[0m", s) } else { s.to_string() }
}

// ---------- helpers ----------

fn read_file(path: &Path) -> Result<String> {
    std::fs::read_to_string(path)
        .map_err(|e| anyhow!("failed to read {}: {:#}", path.display(), e))
}

/// Plan 45 Ф.24.13: parse + typecheck + infer_effects one .nv file.
/// Returns Ok((source, module)) or Err(warning_string) for graceful-fail.
///
/// Plan 71 / D127: после parse инициализирует `module.peer_files[0]` с
/// абсолютным path-ом файла, чтобы `doc::collect` мог populate
/// `DocModule.source_paths` для fixture-detection в lints. Parser
/// оставляет peer_files пустым — `resolve_imports_inline` заполняет в
/// build/test path'ах, но `nova doc` MVP single-file mode не резолвит
/// импорты, поэтому seed'им здесь.
fn parse_one_file(f: &Path) -> Result<(String, nova_codegen::ast::Module), String> {
    let src = match std::fs::read_to_string(f) {
        Ok(s) => s,
        Err(e) => return Err(format!("warning: {}: {:#}", f.display(), e)),
    };
    let path_str = f.to_string_lossy();
    match nova_codegen::parser::parse(&src) {
        Ok(mut m) => {
            let _ = nova_codegen::types::check_module(&m);
            nova_codegen::types::infer_effects(&mut m);
            ensure_entry_peer_path(&mut m, f);
            Ok((src, m))
        }
        Err(d) => Err(format!(
            "warning: {}: {}",
            path_str,
            d.render(&src, &path_str)
        )),
    }
}

/// Plan 71 / D127: seed `module.peer_files[0]` if empty. Used by
/// `nova doc` single-file mode (which does not invoke
/// `resolve_imports_inline`), so the doc collector can read the source
/// path для fixture-detection lints.
///
/// No-op if `peer_files` already populated (resolver уже сделал работу).
fn ensure_entry_peer_path(module: &mut nova_codegen::ast::Module, file_path: &Path) {
    if !module.peer_files.is_empty() {
        return;
    }
    module.peer_files.push(nova_codegen::ast::PeerFile {
        path: file_path.to_path_buf(),
        file_id: nova_codegen::diag::MAIN_FILE_ID,
        imports: module.imports.clone(),
        inactive_functions: module.inactive_functions.clone(),
        items_here: module.items.to_vec(),
        imported_item_names: std::collections::HashSet::new(),
        is_entry_module: true,
        module_name: module.name.clone(),
    });
}

/// Plan 81 Ф.8.1: построить `SourceMap` из `module.peer_files` для
/// cross-file диагностики. Каждый peer-файл получил уникальный `file_id`
/// в резолвере (`parse_with_file_id`); рендер через `render_with_map`
/// показывает ошибку из импортированного модуля в **правильном** файле
/// со сниппетом (а не byte-offset, применённый к entry-исходнику).
///
/// Источники peer'ов перечитываются с диска — дёшево, вызывается только
/// при наличии ошибок. [M-crossmerge-diagnostic-sourcemap-file-id-misattribution]
/// (№132, 2026-07-26): реализация вынесена в
/// `nova_codegen::diag::SourceMap::from_peer_files` (было продублировано
/// здесь и в `compiler-codegen::test_runner`, причём копия в
/// `test_runner.rs` несла позиционный баг — эта, cli-шная, версия уже
/// адресовала peer по РЕАЛЬНОМУ `file_id`, а не по порядку вставки).
fn build_source_map(
    module: &nova_codegen::ast::Module,
    entry_src: &str,
    entry_path: &Path,
) -> nova_codegen::diag::SourceMap {
    nova_codegen::diag::SourceMap::from_peer_files(&module.peer_files, entry_path, entry_src)
}

/// [M-test-runner-shared-temp-collision]: root temp directory for a `nova
/// test`/`nova test-build`/`nova build` process. One directory per process,
/// created by `create_private_root` and fixed for the process lifetime (the
/// `NOVA_C23_EMBED` sidecar and the build both compute paths under it, so two
/// calls must agree). Determinism WITHIN one run is preserved: `test_subdir`'s
/// per-display hash still resolves to the same path for a single invocation.
///
/// History, two classes:
/// * processes sharing one root raced on identical `test_subdir` hash paths
///   (Plan 26 Ф.2 hashes only the display name): one process's cleanup
///   (`TempSubdir`/`TmpDirGuard` Drop) deleted artifacts another was still
///   reading. Fixed by a per-process name (`nova_tests-<pid>`, then the random
///   name below).
/// * a PREDICTABLE name is a target: the root was `/tmp/nova_tests-<pid>`, and
///   anything sweeping `/tmp/nova_tests-*` took live runs with it (registry
///   №2090; the Vela waves lost ~25 % of full runs to `CODEGEN-FAIL ... No such
///   file`, the sweepers were probe scripts doing `rm -rf /tmp/nova_tests-*`
///   after copying a binary out). The name now STARTS with a random token and
///   carries no fixed prefix; the directory is 0700, so a neighbouring user
///   cannot read or remove the artifacts either.
fn default_tmp_dir() -> PathBuf {
    // Created on the first call, then frozen: `OnceLock` also serializes two
    // threads racing on the first call.
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(p) = ROOT.get() {
        return p.clone();
    }
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("TEMP")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
    } else {
        std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"))
    };
    // Fall back to the legacy deterministic name only when the private root
    // cannot be made at all (read-only base): a run in a shared name beats no
    // run. `create_dir_all` because the base itself may be missing.
    let made = create_private_root(&base)
        .ok()
        .unwrap_or_else(|| base.join(format!("nova_tests-{}", std::process::id())));
    // `set` loses to a concurrent first caller; its directory is the root.
    let _ = ROOT.set(made);
    ROOT.get().cloned().unwrap_or_else(|| unreachable!("root is set above"))
}

/// Make the per-process temp root under `base`: `<base>/<16 random hex>-nova_tests`,
/// mode 0700, created with `create_dir` (fails if it exists — never adopts a
/// directory someone else made). The random part comes FIRST on purpose: a
/// cleaner that learned the old prefix (`nova_tests-*`) does not match it. The
/// suffix stays so a human can still tell whose directory it is.
fn create_private_root(base: &Path) -> std::io::Result<PathBuf> {
    let pid = std::process::id();
    let stack = 0u8;
    for attempt in 0u64..64 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let mut h = DefaultHasher::new();
        (pid, nanos, attempt, &stack as *const u8).hash(&mut h);
        let dir = base.join(format!("{:016x}-nova_tests", h.finish()));
        match std::fs::create_dir(&dir) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
                }
                return Ok(dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                if !base.exists() {
                    std::fs::create_dir_all(base)?;
                    continue;
                }
                return Err(e);
            }
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "private tmp root: 64 names taken",
    ))
}

/// Hash `path` to a short hex string — used to make unique tmp subdirs
/// without adding a sha256 crate dependency.
fn path_hash(path: &Path) -> String {
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// RAII guard: removes a tmp directory on drop (best-effort, errors ignored).
/// Set `keep = true` to skip cleanup (--keep-artifacts).
struct TmpDirGuard<'a> {
    path: &'a Path,
    keep: bool,
}

impl Drop for TmpDirGuard<'_> {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(self.path);
            // `nova build` only borrows the per-process root as the parent of
            // its own `build-<hash>`: take the root back too, but only when
            // nothing else was put there (`remove_dir` fails on a non-empty
            // directory, and that failure is the answer).
            if let Some(root) = self.path.parent() {
                let _ = std::fs::remove_dir(root);
            }
        }
    }
}

/// RAII owner of the per-process temp root of `nova test` / `nova test-build`
/// (`default_tmp_dir`). The root goes away on EVERY way out of the command —
/// a normal return, an `Err`, a panic unwinding through the frame, a test
/// timeout (which is reported by `run_one`, the command itself returns) —
/// unless `keep` is set. Not covered: a hard exit (`std::process::exit`,
/// `SIGKILL`), where no destructor runs; what stays behind then is the root
/// directory and whatever a killed worker had written into it.
///
/// Why the root and not just the per-test subdirs (`TempSubdir`): 2026-12-09,
/// 938 `/tmp/nova_tests-<pid>` directories holding 95 GB filled the disk.
/// `--keep-artifacts` is meant to keep the artifacts of ONE run for a look,
/// and the empty root of every ordinary run also accumulated; before
/// `default_tmp_dir` created the root, `nova build` left the root behind on
/// every invocation because nothing removed the parent.
struct TmpRootGuard<'a> {
    path: &'a Path,
    keep: bool,
}

impl Drop for TmpRootGuard<'_> {
    fn drop(&mut self) {
        if self.keep {
            // Printed here and not at the end of the command so that a failed
            // or interrupted run says where its artifacts are just the same.
            eprintln!("nova: artifacts kept in {}", self.path.display());
            return;
        }
        let _ = std::fs::remove_dir_all(self.path);
    }
}

// ---------- subcommand implementations ----------

/// `repo` — the CWD-resolved project root the caller already has at hand
/// (`find_repo_root()`), if any. `[M-oot-dash-module-name-e78]` (2026-07-21):
/// when `repo` is `Some` and `path` resolves OUTSIDE it, D78 enforcement is
/// skipped — `nova_codegen::manifest::find_manifest` walks to the nearest
/// ancestor `nova.toml` regardless of which project invoked `nova`, so an
/// out-of-tree file (e.g. under a shared `%TEMP%` scratch tree) can land
/// under a wholly UNRELATED leftover manifest several directories up and
/// get its `parent.target` rule wrongly enforced. See
/// `nova_codegen::manifest::is_outside_repo` doc for the full rationale.
/// `repo = None` (caller couldn't resolve one) preserves exact pre-fix
/// behavior (always enforce via `find_manifest`).
fn check_module_path(path: &Path, module: &nova_codegen::ast::Module, repo: Option<&Path>) -> Result<()> {
    use nova_codegen::manifest::ModulePathCheck;
    if let Some(repo) = repo {
        if nova_codegen::manifest::is_outside_repo(path, repo) {
            return Ok(());
        }
    }
    // Bug fix 2026-06-01: emit W_D78_REV1_DEPRECATED warning для rev-1
    // legacy declarations вместо silent acceptance.
    match nova_codegen::manifest::check_module_path(path, &module.name) {
        Ok(ModulePathCheck::Rev3) => Ok(()),
        Ok(ModulePathCheck::Rev1Deprecated(msg)) => {
            eprintln!("warning: {}", msg);
            Ok(())
        }
        Err(msg) => Err(anyhow!("{}", msg)),
    }
}

// Plan 35 R31: resolve_imports_inline extracted в nova_codegen::imports
// для использования из всех 3 pipelines (cmd_check, cmd_build, test_runner).
// Local thin wrapper для backward-compat usage в cmd_build (UsageError tagging).

/// Plan 36 Ф.1 + 36.D: polymorphic path argument + verbosity + filters.
/// Принимает список путей (file-or-dir, рекурсивный walk для dir).
/// Empty → walks parents до nova.toml, использует workspace root.
///
/// Hard-coded skip (override через --include-runtime / --skip):
///   - `target/`, `node_modules/`, `vendor/`, `.git/`, `.hg/`, `.svn/`
///   - directories starting with `_` or `.`
///   - `std/runtime/` (auto-gen, Plan 13)
///
/// Flags:
///   - `--jobs N` parallel workers (0=num_cpus).
///   - `-q`/`--quiet` only failures + summary.
///   - `-v`/`--verbose` extra info per file (timing).
///   - `--list` list files без check.
///   - `--format human|short` (JSON/SARIF/JUnit — sub-plan 36.A).
///   - `--include-runtime` skip std/runtime/ override.
///   - `--skip PATTERN` repeatable substring skip filter.
/// Plan 123.5 (D217 §6 amend V5): --explain-cache mode.
///
/// For each .nv file, run AST analysis (parser + type-check + pipeline
/// passes до cache_module), then call analyze_module to get per-fn
/// cache decisions; emit human-readable report on stdout.
fn cmd_check_explain_cache(
    paths: &[PathBuf],
    include_runtime: bool,
    skip: &[String],
) -> Result<()> {
    let owned_root;
    let resolved_paths: Vec<PathBuf> = if paths.is_empty() {
        owned_root = find_repo_root()?;
        vec![owned_root.clone()]
    } else {
        paths.iter().cloned().collect()
    };

    let std_runtime_dir = std_runtime_dir_hint();
    let mut files: Vec<PathBuf> = Vec::new();
    for p in &resolved_paths {
        if !p.exists() {
            return Err(usage_err(format!("path not found: {}", p.display())));
        }
        if p.is_file() {
            require_nova_source(p)?;
            files.push(p.clone());
        } else if p.is_dir() {
            let mut found = Vec::new();
            nova_codegen::test_runner::walk_nv(p, &mut found)
                .map_err(|e| anyhow!("walk {}: {:#}", p.display(), e))?;
            for f in found {
                if !should_skip_path_full(&f, Some(p), include_runtime, skip, std_runtime_dir.as_deref()) {
                    files.push(f);
                }
            }
        }
    }

    let cfg = nova_codegen::field_cache::FieldCacheConfig::from_env_or_default();
    let mut grand_total_methods = 0usize;
    let mut grand_total_caches = 0usize;
    for file in &files {
        let src = match std::fs::read_to_string(file) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("warn: skip {} (read error: {:#})", file.display(), e);
                continue;
            }
        };
        let mut module = match nova_codegen::parser::parse(&src) {
            Ok(m) => m,
            Err(d) => {
                eprintln!("warn: skip {} (parse error: {})", file.display(),
                    d.render(&src, &file.to_string_lossy()));
                continue;
            }
        };
        // Resolve imports (mirror test_runner pipeline).
        if let Some(repo) = nova_codegen::test_runner::find_repo_root_from(file) {
            let stdlib_dir = nova_codegen::manifest::resolve_std_path(repo.as_ref());
            if let Err(e) = nova_codegen::imports::resolve_imports_inline_ex(file, &mut module, &repo, &stdlib_dir, true) {
                eprintln!("warn: skip {} (import resolve failed: {:#})", file.display(), e);
                continue;
            }
        }
        // Plan 184 (Р7): stamp ExprIds pre-check so the checker's resolved_types
        // are usably keyed — chain-norm's value-root guard reads them below,
        // keeping this report aligned with the real build pipeline.
        let _ = nova_codegen::number_exprs::number_exprs(&mut module);
        // Type-check (skip on error — analyze best-effort).
        let check_env = match nova_codegen::types::check_module(&module) {
            Ok(env) => env,
            Err(_errs) => {
                eprintln!("warn: skip {} (type-check failed)", file.display());
                continue;
            }
        };
        // Run pipeline до cache_module.
        let value_sum_plan = nova_codegen::codegen::CEmitter::plan_value_sums(&module, &check_env.resolved_types);
        let _ = nova_codegen::const_fn_eval::rewrite_const_fn_calls_with_layout(&mut module, &value_sum_plan);
        nova_codegen::types::annotate_map_literals(&mut module, &check_env);
        nova_codegen::desugar::desugar_module(&mut module);
        nova_codegen::types::infer_effects(&mut module);
        nova_codegen::callnorm::normalize_module(&mut module, &check_env.resolved_callees);
        nova_codegen::chain_norm::normalize_checked_chains_module(&mut module, &check_env);
        let report = nova_codegen::field_cache::analyze_module(&module, &cfg);
        if !report.per_fn.is_empty() {
            println!("=== {} ===", file.display());
            emit_explain_report_for_file(&report);
            println!();
            grand_total_methods += report.per_fn.len();
            grand_total_caches += report.per_fn.iter().map(|f| f.total()).sum::<usize>();
        }
    }
    println!("field-cache total: {} method(s) affected, {} cache(s) inserted across {} file(s)",
        grand_total_methods, grand_total_caches, files.len());
    Ok(())
}

/// Plan 123.6 (V6): aggregated telemetry — walk files, run analysis
/// per file, aggregate statistics across whole corpus.
fn cmd_check_telemetry_cache(
    paths: &[PathBuf],
    include_runtime: bool,
    skip: &[String],
    json: bool,
    baseline_path: Option<&Path>,
    // Plan 123.6.3 (V6.3): overrides for V6.1 hardcoded gate thresholds.
    // None = use V6.1 defaults (5.0 pp / 10.0 %).
    gate_affected_drop_override: Option<f64>,
    gate_caches_drop_override: Option<f64>,
) -> Result<()> {
    let owned_root;
    let resolved_paths: Vec<PathBuf> = if paths.is_empty() {
        owned_root = find_repo_root()?;
        vec![owned_root.clone()]
    } else {
        paths.iter().cloned().collect()
    };

    let std_runtime_dir = std_runtime_dir_hint();
    let mut files: Vec<PathBuf> = Vec::new();
    for p in &resolved_paths {
        if !p.exists() {
            return Err(usage_err(format!("path not found: {}", p.display())));
        }
        if p.is_file() {
            require_nova_source(p)?;
            files.push(p.clone());
        } else if p.is_dir() {
            let mut found = Vec::new();
            nova_codegen::test_runner::walk_nv(p, &mut found)
                .map_err(|e| anyhow!("walk {}: {:#}", p.display(), e))?;
            for f in found {
                if !should_skip_path_full(&f, Some(p), include_runtime, skip, std_runtime_dir.as_deref()) {
                    files.push(f);
                }
            }
        }
    }

    let cfg = nova_codegen::field_cache::FieldCacheConfig::from_env_or_default();

    // Aggregator state.
    let mut total_files = 0usize;
    let mut skipped_files = 0usize;
    let mut total_methods = 0usize;   // Total instance methods scanned (with receiver).
    let mut affected_methods = 0usize;
    let mut total_caches = 0usize;
    let mut layer_ro: usize = 0;
    let mut layer_mut: usize = 0;
    let mut layer_licm: usize = 0;
    let mut layer_pure: usize = 0;
    let mut layer_chain: usize = 0;
    let mut per_method_counts: Vec<usize> = Vec::new();
    // Plan 123.6.2 (V6.2, 2026-06-02): aggregate CPU savings estimate
    // across all scanned files for nova bench gate integration.
    let mut total_cycles_saved: u64 = 0;
    let mut savings_layer_ro_cycles: u64 = 0;
    let mut savings_layer_mut_cycles: u64 = 0;
    let mut savings_layer_licm_cycles: u64 = 0;
    let mut savings_layer_pure_cycles: u64 = 0;
    let mut savings_layer_chain_cycles: u64 = 0;
    let mut methods_with_savings: usize = 0;

    for file in &files {
        total_files += 1;
        let src = match std::fs::read_to_string(file) {
            Ok(s) => s,
            Err(_) => { skipped_files += 1; continue; }
        };
        let mut module = match nova_codegen::parser::parse(&src) {
            Ok(m) => m,
            Err(_) => { skipped_files += 1; continue; }
        };
        if let Some(repo) = nova_codegen::test_runner::find_repo_root_from(file) {
            let stdlib_dir = nova_codegen::manifest::resolve_std_path(repo.as_ref());
            if nova_codegen::imports::resolve_imports_inline_ex(file, &mut module, &repo, &stdlib_dir, true).is_err() {
                skipped_files += 1;
                continue;
            }
        }
        // Plan 184 (Р7): ids + checker resolved_types for chain-norm's
        // value-root guard (report parity with the real build pipeline).
        let _ = nova_codegen::number_exprs::number_exprs(&mut module);
        let check_env = match nova_codegen::types::check_module(&module) {
            Ok(env) => env,
            Err(_) => { skipped_files += 1; continue; }
        };
        let value_sum_plan = nova_codegen::codegen::CEmitter::plan_value_sums(&module, &check_env.resolved_types);
        let _ = nova_codegen::const_fn_eval::rewrite_const_fn_calls_with_layout(&mut module, &value_sum_plan);
        nova_codegen::types::annotate_map_literals(&mut module, &check_env);
        nova_codegen::desugar::desugar_module(&mut module);
        nova_codegen::types::infer_effects(&mut module);
        nova_codegen::callnorm::normalize_module(&mut module, &check_env.resolved_callees);
        nova_codegen::chain_norm::normalize_checked_chains_module(&mut module, &check_env);
        let report = nova_codegen::field_cache::analyze_module(&module, &cfg);
        // Count total instance methods in module for ratio.
        let module_methods_count: usize = count_instance_methods(&module);
        total_methods += module_methods_count;
        affected_methods += report.per_fn.len();
        for info in &report.per_fn {
            total_caches += info.total();
            per_method_counts.push(info.total());
            layer_ro += info.ro_caches.len();
            layer_mut += info.mut_caches.len();
            layer_licm += info.licm_hoists.len();
            layer_pure += info.pure_caches.len();
            layer_chain += info.chain_caches.len();
        }
        // Plan 123.6.2 (V6.2): per-file CPU savings estimate.
        let savings = nova_codegen::field_cache::cpu_savings_estimate(&report);
        total_cycles_saved = total_cycles_saved.saturating_add(savings.estimated_cycles_saved);
        savings_layer_ro_cycles = savings_layer_ro_cycles.saturating_add(savings.layer_ro);
        savings_layer_mut_cycles = savings_layer_mut_cycles.saturating_add(savings.layer_mut);
        savings_layer_licm_cycles = savings_layer_licm_cycles.saturating_add(savings.layer_licm);
        savings_layer_pure_cycles = savings_layer_pure_cycles.saturating_add(savings.layer_pure);
        savings_layer_chain_cycles = savings_layer_chain_cycles.saturating_add(savings.layer_chain);
        methods_with_savings += savings.methods_with_savings;
    }

    per_method_counts.sort_unstable();
    let median = if per_method_counts.is_empty() {
        0.0
    } else {
        per_method_counts[per_method_counts.len() / 2] as f64
    };
    let p99 = if per_method_counts.is_empty() {
        0
    } else {
        let idx = ((per_method_counts.len() as f64) * 0.99) as usize;
        per_method_counts[idx.min(per_method_counts.len() - 1)]
    };
    let pct_affected = if total_methods > 0 {
        (affected_methods as f64) / (total_methods as f64) * 100.0
    } else { 0.0 };

    if json {
        // Manual JSON formatting (no serde_json dep added here).
        println!("{{");
        println!("  \"files_total\": {},", total_files);
        println!("  \"files_skipped\": {},", skipped_files);
        println!("  \"methods_total\": {},", total_methods);
        println!("  \"methods_affected\": {},", affected_methods);
        println!("  \"methods_affected_pct\": {:.2},", pct_affected);
        println!("  \"caches_total\": {},", total_caches);
        println!("  \"caches_per_method_median\": {:.1},", median);
        println!("  \"caches_per_method_p99\": {},", p99);
        println!("  \"layer_d217_field\": {},", layer_ro + layer_mut);
        println!("  \"layer_d218_licm\": {},", layer_licm);
        println!("  \"layer_d219_pure\": {},", layer_pure);
        println!("  \"layer_d217_chain\": {},", layer_chain);
        // Plan 123.6.2 (V6.2, 2026-06-02): CPU savings estimate.
        println!("  \"cycles_saved_estimate\": {},", total_cycles_saved);
        println!("  \"cycles_methods_with_savings\": {},", methods_with_savings);
        println!("  \"cycles_layer_ro\": {},", savings_layer_ro_cycles);
        println!("  \"cycles_layer_mut\": {},", savings_layer_mut_cycles);
        println!("  \"cycles_layer_licm\": {},", savings_layer_licm_cycles);
        println!("  \"cycles_layer_pure\": {},", savings_layer_pure_cycles);
        println!("  \"cycles_layer_chain\": {}", savings_layer_chain_cycles);
        println!("}}");
    } else {
        println!("=== Plan 123 field-cache telemetry ===");
        println!("Files scanned:           {}", total_files);
        println!("Files skipped (errors):  {}", skipped_files);
        println!("Methods scanned:         {}", total_methods);
        println!("Methods affected:        {} ({:.2}%)", affected_methods, pct_affected);
        println!("Total caches inserted:   {}", total_caches);
        println!("Caches/method median:    {:.1}", median);
        println!("Caches/method p99:       {}", p99);
        println!();
        println!("Per-layer breakdown:");
        println!("  D217 V1 field cache:   {}", layer_ro + layer_mut);
        println!("  D218 LICM hoist:       {}", layer_licm);
        println!("  D219 pure-call cache:  {}", layer_pure);
        println!("  D217 V4 chain cache:   {}", layer_chain);
        println!();
        // Plan 123.6.2 (V6.2, 2026-06-02): CPU savings estimate.
        println!("Plan 57 CPU bench integration (V6.2):");
        println!("  Estimated cycles saved:   {}", total_cycles_saved);
        println!("  Methods with savings:     {}", methods_with_savings);
        println!("    ro layer cycles:        {}", savings_layer_ro_cycles);
        println!("    mut layer cycles:       {}", savings_layer_mut_cycles);
        println!("    LICM layer cycles:      {}", savings_layer_licm_cycles);
        println!("    pure layer cycles:      {}", savings_layer_pure_cycles);
        println!("    chain layer cycles:     {}", savings_layer_chain_cycles);
    }

    // Plan 123.6.2 (V6.2, 2026-06-02): cycles-saved regression gate.
    // When --telemetry-baseline provides a previous JSON with
    // `cycles_saved_estimate`, compare current value. Drop > 10% relative
    // → fail (defaults; future could expose as CLI flag).
    if let Some(baseline) = baseline_path {
        let baseline_text = std::fs::read_to_string(baseline)
            .map_err(|e| anyhow!("read baseline {}: {:#}", baseline.display(), e))?;
        if let Some(bl_cycles) = parse_json_number(&baseline_text, "cycles_saved_estimate") {
            let bl_cycles = bl_cycles as u64;
            if bl_cycles > 0 {
                let rel = (total_cycles_saved as f64 - bl_cycles as f64) / bl_cycles as f64;
                if rel < -0.10 {
                    eprintln!();
                    eprintln!(
                        "error: PERF REGRESSION: cycles_saved_estimate dropped from {} (baseline) to {} (Δ {:.1}%)",
                        bl_cycles, total_cycles_saved, rel * 100.0
                    );
                    return Err(usage_err("V6.2 cycles-saved regression gate failed"));
                }
            }
        }
    }

    // Plan 123.6.1 (V6.1) + V6.3 (2026-06-02): CI perf regression gate.
    // Default thresholds:
    //  - methods_affected_pct drops > 5 percentage points → fail
    //  - caches_total drops > 10% relative → fail
    // V6.3 allows CLI override via --telemetry-gate-affected-drop / -caches-drop.
    if let Some(baseline) = baseline_path {
        let affected_drop_threshold = gate_affected_drop_override.unwrap_or(5.0);
        let caches_drop_threshold_pct = gate_caches_drop_override.unwrap_or(10.0);
        // Validate ranges (non-negative; > 100 for relative is nonsensical).
        if affected_drop_threshold < 0.0 {
            return Err(usage_err(
                "--telemetry-gate-affected-drop must be ≥ 0 (percentage-points drop magnitude)"));
        }
        if caches_drop_threshold_pct < 0.0 {
            return Err(usage_err(
                "--telemetry-gate-caches-drop must be ≥ 0 (percent drop magnitude)"));
        }
        let baseline_text = std::fs::read_to_string(baseline)
            .map_err(|e| anyhow!("read baseline {}: {:#}", baseline.display(), e))?;
        let bl_pct = parse_json_number(&baseline_text, "methods_affected_pct").unwrap_or(0.0);
        let bl_caches = parse_json_number(&baseline_text, "caches_total").unwrap_or(0.0) as usize;

        let mut messages: Vec<String> = Vec::new();
        let pct_delta = pct_affected - bl_pct;
        // Drop magnitude — pct_delta is negative on regression; compare |.|.
        if pct_delta < -affected_drop_threshold {
            messages.push(format!(
                "PERF REGRESSION: methods_affected_pct dropped from {:.2}% (baseline) to {:.2}% (Δ {:+.2}pp; gate -{:.2}pp)",
                bl_pct, pct_affected, pct_delta, affected_drop_threshold
            ));
        }
        if bl_caches > 0 {
            let rel = (total_caches as f64 - bl_caches as f64) / bl_caches as f64;
            // caches_drop_threshold_pct expressed as percent (10.0 → 0.10).
            if rel < -(caches_drop_threshold_pct / 100.0) {
                messages.push(format!(
                    "PERF REGRESSION: caches_total dropped from {} (baseline) to {} (Δ {:.1}%; gate -{:.1}%)",
                    bl_caches, total_caches, rel * 100.0, caches_drop_threshold_pct
                ));
            }
        }
        if !messages.is_empty() {
            eprintln!();
            for m in &messages {
                eprintln!("error: {}", m);
            }
            return Err(usage_err("V6.1 CI perf regression gate failed"));
        } else {
            eprintln!();
            eprintln!(
                "V6.1 perf gate: OK (vs baseline {}; gates -{:.2}pp affected / -{:.1}% caches)",
                baseline.display(), affected_drop_threshold, caches_drop_threshold_pct
            );
        }
    }

    Ok(())
}

/// Plan 123.6.1: minimal JSON number extractor (no serde_json dep
/// needed for this small operation). Looks for `"<key>": <number>`
/// pattern.
fn parse_json_number(json: &str, key: &str) -> Option<f64> {
    let pattern = format!("\"{}\"", key);
    let pos = json.find(&pattern)?;
    let after = &json[pos + pattern.len()..];
    let after = after.trim_start();
    let after = after.strip_prefix(':')?;
    let after = after.trim_start();
    // Extract number until `,` or `}` or whitespace.
    let end = after.find(|c: char| c == ',' || c == '}' || c == '\n').unwrap_or(after.len());
    let num_str = after[..end].trim();
    num_str.parse::<f64>().ok()
}

fn count_instance_methods(module: &nova_codegen::ast::Module) -> usize {
    let mut n = 0;
    for item in &module.items {
        if let nova_codegen::ast::Item::Fn(f) = item {
            if let Some(r) = &f.receiver {
                if r.kind == nova_codegen::ast::ReceiverKind::Instance {
                    n += 1;
                }
            }
        }
    }
    for pf in &module.peer_files {
        for item in &pf.items_here {
            if let nova_codegen::ast::Item::Fn(f) = item {
                if let Some(r) = &f.receiver {
                    if r.kind == nova_codegen::ast::ReceiverKind::Instance {
                        n += 1;
                    }
                }
            }
        }
    }
    n
}

fn emit_explain_report_for_file(report: &nova_codegen::field_cache::ExplainReport) {
    for info in &report.per_fn {
        println!("  fn {} @{} — {} cache(s):",
            info.type_name, info.fn_name, info.total());
        if !info.ro_caches.is_empty() {
            println!("    D217 field cache: {}", info.ro_caches.join(", "));
        }
        if !info.mut_caches.is_empty() {
            println!("    D217 mut first-region: {}", info.mut_caches.join(", "));
        }
        if !info.licm_hoists.is_empty() {
            println!("    D218 LICM loop hoist: {}", info.licm_hoists.join(", "));
        }
        if !info.pure_caches.is_empty() {
            println!("    D219 pure-call cache: {}", info.pure_caches.join(", "));
        }
        if !info.chain_caches.is_empty() {
            let paths: Vec<String> = info.chain_caches.iter()
                .map(|p| format!("@{}", p.join(".")))
                .collect();
            println!("    D217 V4 chain cache: {}", paths.join(", "));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn cmd_check(
    paths: &[PathBuf],
    jobs: usize,
    quiet: bool,
    verbose: bool,
    list_only: bool,
    format: &str,
    include_runtime: bool,
    skip: &[String],
    explain_cache: bool,
    telemetry_cache: bool,
    telemetry_json: bool,
    telemetry_baseline: Option<&Path>,
    telemetry_gate_affected_drop: Option<f64>,
    telemetry_gate_caches_drop: Option<f64>,
    lint: bool,
) -> Result<()> {
    // Plan 123.5 (D217 §6 amend V5): --explain-cache mode — per-file
    // analyze module без mutation, emit report to stdout. Skips
    // standard error rendering — just emit cache decisions.
    if explain_cache {
        return cmd_check_explain_cache(paths, include_runtime, skip);
    }
    // Plan 123.6 (D217 §7 amend V6) + V6.1 baseline comparison.
    if telemetry_cache {
        return cmd_check_telemetry_cache(
            paths, include_runtime, skip, telemetry_json,
            telemetry_baseline,
            telemetry_gate_affected_drop,
            telemetry_gate_caches_drop,
        );
    }
    // Если пути не указаны — используем workspace root.
    let owned_root;
    let resolved_paths: Vec<PathBuf> = if paths.is_empty() {
        owned_root = find_repo_root()?;
        vec![owned_root.clone()]
    } else {
        paths.iter().cloned().collect()
    };

    // Реестр 221.1 №135 (вопрос владельца 2026-07-27 «path в nova.toml разве
    // не должен быть запрещён?»): диагностики манифеста ЖИЛИ ТОЛЬКО в
    // `cmd_build` — `nova check` их не звал вовсе, поэтому непереносимый
    // `path = "../внешняя-репа"` в закоммиченном манифесте не показывался
    // никак (измерено на nova-polaris: `nova check src` молчал, хотя манифест
    // несёт `http = { path = "../nova-http" }`, из-за чего пакет не собрался
    // бы у внешнего потребителя — см. блокер тегов A-V7, план 221 Ф.2).
    // Правило НЕ трогаем — оно верное и живёт в `manifest_warnings`; чиним
    // ровно неподключённость: `check` — та команда, которой пользуются, чтобы
    // спросить «всё ли в порядке с пакетом».
    // NB: `manifest::find_manifest` ждёт путь к ФАЙЛУ (берёт `.parent()`) и
    // возвращает уже разобранный `Manifest` — для «директория или файл» и для
    // дедупликации по пакету идём вверх сами; один и тот же манифест не
    // предупреждает дважды, даже если в аргументах несколько путей пакета.
    let mut warned_pkgs: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for p in &resolved_paths {
        let mut dir = if p.is_dir() { p.clone() } else {
            p.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| p.clone())
        };
        loop {
            let toml_path = dir.join("nova.toml");
            if toml_path.is_file() {
                if warned_pkgs.insert(dir.clone()) {
                    if let Some(m) = nova_codegen::manifest::parse_manifest(&toml_path, &dir) {
                        for w in nova_codegen::manifest::manifest_warnings(&m, &toml_path) {
                            eprintln!("  {} {} [{}]", bold(&yellow("warning:")), w.message, w.code);
                        }
                    }
                }
                break;
            }
            if !dir.pop() { break; }
        }
    }

    // Собираем список .nv файлов: для file — сам файл, для dir — рекурсивный walk.
    let std_runtime_dir = std_runtime_dir_hint();
    let mut files: Vec<PathBuf> = Vec::new();
    // [M-check-folder-enumerator-skips-no-prelude]: tally skip reasons across
    // the whole `paths` set so an all-skipped folder gets an honest "skipped N
    // file(s) (reason)" message below instead of the ambiguous "no .nv files
    // to check" (which used to fire identically for a genuinely-empty dir).
    let mut skipped_user = 0usize;
    let mut skipped_autogen = 0usize;
    let mut skipped_housekeeping = 0usize;
    for p in &resolved_paths {
        if !p.exists() {
            return Err(usage_err(format!("path not found: {}", p.display())));
        }
        if p.is_file() {
            // Проверка расширения.
            require_nova_source(p)?;
            files.push(p.clone());
        } else if p.is_dir() {
            let mut found = Vec::new();
            // walk_nv_for_check (not walk_nv): `nova check <dir>` must verify
            // every REAL module compiles, including folder-modules with no
            // local `_test.nv` peer — walk_nv's test-discovery walker silently
            // drops those (correct for `nova test`, wrong here; see the fn doc).
            nova_codegen::test_runner::walk_nv_for_check(p, &mut found)
                .map_err(|e| anyhow!("walk {}: {:#}", p.display(), e))?;
            for f in found {
                match classify_skip_path(&f, Some(p), include_runtime, skip, std_runtime_dir.as_deref()) {
                    None => files.push(f),
                    Some(SkipReason::UserPattern) => skipped_user += 1,
                    Some(SkipReason::AutogenStub) => skipped_autogen += 1,
                    Some(SkipReason::Housekeeping) => skipped_housekeeping += 1,
                }
            }
        } else {
            return Err(usage_err(format!("path is neither file nor directory: {}", p.display())));
        }
    }

    // Дедуп через canonicalize.
    let mut seen = std::collections::HashSet::new();
    files.retain(|p| {
        match p.canonicalize() {
            Ok(c) => seen.insert(c),
            Err(_) => true,
        }
    });

    // Sort для детерминизма.
    files.sort();

    // --list: show files, no check.
    if list_only {
        for f in &files {
            println!("{}", f.display());
        }
        if !quiet {
            eprintln!("\n{} file(s) would be checked", files.len());
        }
        return Ok(());
    }

    if files.is_empty() {
        if !quiet {
            // [M-check-folder-enumerator-skips-no-prelude]: distinguish a
            // genuinely empty target from one where every candidate file was
            // filtered out — the latter used to print the same ambiguous
            // message, masking bugs like the stale blanket runtime-skip.
            let skipped_total = skipped_user + skipped_autogen + skipped_housekeeping;
            if skipped_total > 0 {
                let mut parts = Vec::new();
                if skipped_autogen > 0 {
                    parts.push(format!("{} auto-gen stub", skipped_autogen));
                }
                if skipped_housekeeping > 0 {
                    parts.push(format!("{} housekeeping (dotfile/target/vendor)", skipped_housekeeping));
                }
                if skipped_user > 0 {
                    parts.push(format!("{} --skip pattern", skipped_user));
                }
                println!(
                    "no .nv files to check — skipped {} file(s) ({})",
                    skipped_total,
                    parts.join(", "),
                );
            } else {
                println!("no .nv files to check");
            }
        }
        return Ok(());
    }

    let n_workers = if jobs == 0 { num_cpus() } else { jobs };
    let total = files.len();
    let start = std::time::Instant::now();

    // Parallel via thread::scope + mpsc.
    let (tx, rx) = std::sync::mpsc::channel::<CheckResult>();
    let files_arc = std::sync::Arc::new(files);

    std::thread::scope(|s| {
        let n_threads = n_workers.min(total).max(1);
        let chunk = (total + n_threads - 1) / n_threads;
        for i in 0..n_threads {
            let start = i * chunk;
            let end = ((i + 1) * chunk).min(total);
            if start >= end {
                continue;
            }
            let files = files_arc.clone();
            let tx = tx.clone();
            // Plan 177 Ф.3 [M-checker-unknown-method-stackoverflow]: give each check
            // worker a 64 MiB stack — the SAME size the compile driver uses
            // (`compiler-codegen/src/main.rs` / `test_runner.rs`). The default worker
            // stack (2 MiB) overflows `types::check_module` on a prelude-merged module
            // for ANY input (even a trivial `fn f() -> int { 5 }` — verified), so the
            // earlier "stack overflow on unknown method" was a MISDIAGNOSIS (worker
            // stack size, not a method-resolution recursion): `nova check` overflowed on
            // every file, unknown-method or not. Sizing the worker to match the rest of
            // the compiler makes `nova check` terminate; unknown methods now surface as
            // the clean `[E_UNKNOWN_METHOD]` diagnostic added in this change.
            let builder = std::thread::Builder::new()
                .name(format!("nova-check-{}", i))
                .stack_size(64 * 1024 * 1024);
            builder
                .spawn_scoped(s, move || {
                    for f in &files[start..end] {
                        let res = check_one_file(f, verbose, lint);
                        let _ = tx.send(res);
                    }
                })
                .expect("spawn check worker");
        }
        drop(tx);
    });

    // Aggregate в стабильном file-name order.
    let mut results: Vec<CheckResult> = rx.iter().collect();
    results.sort_by(|a, b| a.file.cmp(&b.file));

    let mut pass = 0;
    let mut fail = 0;
    let mut warn_count = 0;
    for r in &results {
        match &r.error {
            None => {
                pass += 1;
                let timing = if verbose && r.elapsed_ms > 0 {
                    format!(" ({}ms)", r.elapsed_ms)
                } else {
                    String::new()
                };
                let warn_suffix = if r.warnings.is_empty() {
                    String::new()
                } else {
                    format!(" ({} warning(s))", r.warnings.len())
                };
                // -q: skip per-file ok: lines.
                if !quiet {
                    match format {
                        "short" => {
                            // short формат — без декорации, по строке на файл.
                            println!("{}: ok{}{}", r.file.display(), timing, warn_suffix);
                        }
                        _ => {
                            println!("{} {}{}{}",
                                green("ok:"), r.file.display(), timing, warn_suffix);
                        }
                    }
                }
                for w in &r.warnings {
                    if format == "short" {
                        eprintln!("{}", w);
                    } else {
                        eprintln!("  {} {}", bold(&yellow("warning:")), w);
                    }
                    warn_count += 1;
                }
            }
            Some(msg) => {
                fail += 1;
                let timing = if verbose && r.elapsed_ms > 0 {
                    format!(" ({}ms)", r.elapsed_ms)
                } else {
                    String::new()
                };
                if format == "short" {
                    // short: каждая строка ошибки на отдельной строке.
                    for line in msg.lines() {
                        eprintln!("{}: {}", r.file.display(), line);
                    }
                } else {
                    eprintln!("{} {}{}", red("FAIL:"), r.file.display(), timing);
                    for line in msg.lines() {
                        eprintln!("  {}", line);
                    }
                }
                for w in &r.warnings {
                    if format == "short" {
                        eprintln!("{}", w);
                    } else {
                        eprintln!("  {} {}", bold(&yellow("warning:")), w);
                    }
                    warn_count += 1;
                }
            }
        }
    }

    let elapsed = start.elapsed();

    // Summary — всегда (даже в --quiet).
    if format != "short" {
        println!();
        println!("===== SUMMARY =====");
    }
    let timing_suffix = if verbose {
        format!(" ({:.2}s)", elapsed.as_secs_f64())
    } else {
        String::new()
    };
    if fail == 0 {
        if warn_count == 0 {
            println!("{}: {}  FAIL: 0{}", green("PASS"), pass, timing_suffix);
        } else {
            println!("{}: {}  FAIL: 0  WARN: {}{}",
                green("PASS"), pass, warn_count, timing_suffix);
        }
        Ok(())
    } else {
        println!("PASS: {}  {}: {}  WARN: {}{}",
            pass, red("FAIL"), fail, warn_count, timing_suffix);
        Err(anyhow!("{} file(s) failed type-check", fail))
    }
}

#[derive(Debug)]
struct CheckResult {
    file: PathBuf,
    error: Option<String>,
    /// Lint warnings (Plan 36 Ф.0) — non-fatal, отображаются под file
    /// если present. PASS если только warnings (no error).
    warnings: Vec<String>,
    /// Per-file elapsed (milliseconds) — only filled когда verbose=true.
    /// 0 = not measured (Plan 36.D).
    elapsed_ms: u64,
}

/// D199 validation is part of rewriting. Keep the same order as test-build
/// and avoid planning layouts for units without any const functions.
fn lower_const_functions(
    module: &mut nova_codegen::ast::Module,
    env: &nova_codegen::types::ModuleEnv,
) -> Result<(), Vec<nova_codegen::diag::Diagnostic>> {
    if !module.items.iter().any(|item| matches!(item,
        nova_codegen::ast::Item::Fn(f) if f.return_is_const || f.params.iter().any(|p| p.is_const)
    )) {
        return Ok(());
    }
    let plan = nova_codegen::codegen::CEmitter::plan_value_sums(module, &env.resolved_types);
    let errors = nova_codegen::const_fn_eval::rewrite_const_fn_calls_with_layout(module, &plan);
    if !errors.is_empty() {
        return Err(errors);
    }
    let errors = nova_codegen::const_fn_mono::specialize_mixed_const_fns(module);
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

/// Single-file check — full pipeline (Plan 36 Ф.0 correctness fix).
/// Phases:
///   1. parse
///   2. check_module_path (D78)
///   3. types::check_module (типы + effects/capability inference embedded)
///   4. types::infer_effects (D28 — effects на private fn)
///   5. lints::lint_module (anonymous-embed override и т.д.)
///
/// До Plan 36 Ф.0 `cmd_check` дёргал только 1-3 — molча пропускал
/// effect-inference и lints, которые `cmd_build` ловит. Это был
/// silent correctness gap.
fn check_one_file(path: &Path, verbose: bool, conv_lint: bool) -> CheckResult {
    let t0 = if verbose { Some(std::time::Instant::now()) } else { None };
    let measure = |t0: Option<std::time::Instant>| -> u64 {
        t0.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0)
    };

    let src = match read_file(path) {
        Ok(s) => s,
        Err(e) => return CheckResult {
            file: path.to_path_buf(),
            error: Some(format!("read: {:#}", e)),
            warnings: Vec::new(),
            elapsed_ms: measure(t0),
        },
    };
    let path_str = path.to_string_lossy();

    // 1. parse
    let (mut module, parser_warnings) =
        match nova_codegen::parser::parse_collecting_warnings(&src) {
            Ok(pair) => pair,
            Err(d) => return CheckResult {
                file: path.to_path_buf(),
                error: Some(d.render(&src, &path_str)),
                warnings: Vec::new(),
                elapsed_ms: measure(t0),
            },
        };

    // `[M-oot-dash-module-name-e78]` (2026-07-21): resolve repo root once,
    // reused both for the D78 gate right below and for the import-resolve
    // block further down (was previously resolved only there).
    let repo_opt = find_repo_root().ok();

    // 2. check_module_path
    if let Err(e) = check_module_path(path, &module, repo_opt.as_deref()) {
        return CheckResult {
            file: path.to_path_buf(),
            error: Some(format!("{:#}", e)),
            warnings: Vec::new(),
            elapsed_ms: measure(t0),
        };
    }

    // 2.5 Plan 35 R31 / Plan 262 Ф.А.1-bis (registry №531): cross-file
    // resolve + sig-table + embed-resolve + alpha_rename + number_exprs, all
    // via `nova_codegen::check_pipeline::prepare_module_for_check` — the ONE
    // function every entry point (`nova build`, `nova test`, the doc-test
    // runner, nova-lsp) now calls instead of re-listing these five passes
    // itself (see that module's doc comment for the full rationale, and for
    // why `desugar_module`/`check_module_path` are deliberately excluded).
    // `include_test_peers=true` unconditionally —
    // [M-tls-cert-modes-test-undefined-helpers] (2026-07-11): `path` came
    // from `walk_nv` (test_runner), which for a folder-module WITH
    // test-блоки already collapsed the whole folder to ONE representative
    // entry (often itself a `*_test.nv` peer, e.g. `cert_modes_test.nv` for
    // `std/tls`, picked as first-alphabetical — see `folder_module_has_tests`
    // in test_runner.rs). That entry's sibling `*_test.nv` peers (e.g.
    // `handshake_test.nv`, defining `fixture_cert`/`must_tls`/…) MUST merge
    // into the same compile unit exactly like `nova test`'s `codegen_to_c`
    // does, or peer-only helpers spuriously read as `undefined identifier`.
    let mut sig_table_opt: Option<nova_codegen::imports::ModuleSigTable> = None;
    let embed_warnings: Vec<String>;
    {
        // [M-104.10-diag-pipeline-correctness] (CLI degraded-CU parity with
        // nova-lsp's already-fixed `[M-104.10-degraded-cu-red]`): the old
        // gate here was a BARE `find_repo_root()` (CWD-anchored nova.toml
        // walk) — when it failed (no ancestor `nova.toml` from the CURRENT
        // DIRECTORY, e.g. checking a single out-of-project file, or a file
        // that lives under a DIFFERENT repo than the invoking CWD), import
        // resolution was skipped ENTIRELY: no prelude merge, no peers, no
        // sig-table. The module was then still type-checked as if complete,
        // so `println`/`Vec`/every prelude symbol false-reddened as
        // "undefined identifier" for perfectly valid Nova code — the exact
        // false-red class this marker's LSP fix already eliminated on the
        // IDE side. Worse: `resolve_std_path` (Plan 91.9) explicitly
        // supports a `NOVA_STD_PATH` env override for exactly this
        // standalone/no-manifest scenario, but the bare gate never even
        // reached that call — the override was silently ignored.
        //
        // Fix: best-effort repo anchor, mirroring the LSP's fallback chain
        // (nearest ancestor `nova.toml` -> ... -> entry-dir): try the
        // CWD-anchored root first (unchanged common case), then the entry
        // file's OWN ancestor `nova.toml` (`find_repo_root_from`), then
        // finally the entry file's own directory so `NOVA_STD_PATH`
        // (absolute) or a sibling `std/` still resolve for a genuinely
        // standalone probe. `prepare_module_for_check` is safe to call even
        // when the resulting `stdlib_dir` does not exist — the prelude
        // auto-import is a no-op then (see `imports.rs` prelude guard),
        // identical to today's skip-everything behavior — so this can only
        // IMPROVE resolution, never regress it.
        let repo_for_imports = find_repo_root()
            .ok()
            .or_else(|| nova_codegen::test_runner::find_repo_root_from(path))
            .or_else(|| path.parent().map(|p| p.to_path_buf()));
        match repo_for_imports {
            Some(repo) => {
                let paths = resolve_paths(&repo);
                match nova_codegen::check_pipeline::prepare_module_for_check(
                    path, &mut module, &repo, &paths.stdlib_dir, true,
                ) {
                    Ok(prepared) => {
                        sig_table_opt = prepared.sig_table;
                        embed_warnings = prepared.embed_warnings
                            .into_iter()
                            .map(|w| {
                                let (line, col) =
                                    nova_codegen::diag::byte_to_line_col(&src, w.diag.span.start);
                                format!("{}:{}:{}: {} [{}]", path.display(), line, col, w.diag.message, w.rule)
                            })
                            .collect();
                    }
                    Err(nova_codegen::check_pipeline::PrepareError::Import(e)) => {
                        return CheckResult {
                            file: path.to_path_buf(),
                            error: Some(format!("import resolution: {:#}", e)),
                            warnings: Vec::new(),
                            elapsed_ms: measure(t0),
                        };
                    }
                    Err(nova_codegen::check_pipeline::PrepareError::FromItems(diags)
                        | nova_codegen::check_pipeline::PrepareError::StaticPacks(diags)) => {
                        let smap = build_source_map(&module, &src, path);
                        return CheckResult {
                            file: path.to_path_buf(),
                            error: Some(
                                diags
                                    .iter()
                                    .map(|d| d.render_with_map(&smap))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            ),
                            warnings: Vec::new(),
                            elapsed_ms: measure(t0),
                        };
                    }
                    Err(nova_codegen::check_pipeline::PrepareError::Embed(diags)) => {
                        return CheckResult {
                            file: path.to_path_buf(),
                            error: Some(
                                diags
                                    .iter()
                                    .map(|d| d.render(&src, &path.to_string_lossy()))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            ),
                            warnings: Vec::new(),
                            elapsed_ms: measure(t0),
                        };
                    }
                }
            }
            None => {
                // A `.nv` file with NO discoverable repo root at all (no
                // ancestor `nova.toml` from CWD or from the file itself, and
                // no parent directory — i.e. a filesystem root entry) has no
                // anchor to resolve even a `NOVA_STD_PATH`-relative override
                // against; imports/embeds stay skipped in that
                // unreachable-in-practice corner case. `alpha_rename` /
                // `number_exprs` still need to run on the as-parsed module
                // so the checker sees the same shape every other path gives
                // it (both are no-ops here: no rebinds/imports to rename,
                // and numbering the entry file's own exprs is harmless and
                // matches what `prepare_module_for_check` would have done
                // anyway on the Some(repo) branch).
                nova_codegen::alpha_rename::alpha_rename(&mut module);
                let _ = nova_codegen::number_exprs::number_exprs(&mut module);
                embed_warnings = Vec::new();
            }
        }
    }

    // 3. types::check_module — use sig-table variant when the pre-pass above
    // succeeded (parity with `codegen_to_c`'s `sig_table_opt` dispatch,
    // [M-per-file-check-no-prelude-protocol-scope]).
    let check_result = match sig_table_opt {
        Some(sig_table) => nova_codegen::types::check_module_with_sig_table(&module, sig_table),
        None => nova_codegen::types::check_module(&module),
    };
    // Lint the original source before dropping const declarations.
    let check_env = match check_result {
        Ok(env) => env,
        Err(errs) => {
            // Plan 81 Ф.8.1: cross-file рендер — ошибка из импортированного
            // модуля показывается в правильном файле (через SourceMap по
            // file_id), а не byte-offset'ом в entry-исходнике.
            let smap = build_source_map(&module, &src, path);
            let msgs: Vec<String> =
                errs.iter().map(|d| d.render_with_map(&smap)).collect();
            return CheckResult {
                file: path.to_path_buf(),
                error: Some(msgs.join("\n")),
                warnings: Vec::new(),
                elapsed_ms: measure(t0),
            };
        }
    };

    // 4. infer_effects (D28) — fills in inferred effects on private fn.
    nova_codegen::types::infer_effects(&mut module);

    // 5. lints::lint_module — anonymous-embed override, unused-import, etc.
    // [M-lint-phantom-prelude-unused-import] (владелец 2026-07-31): a lint
    // finding can carry a NON-entry `span.file_id` (per-peer unused-import,
    // Plan 42.15 Rule C — `lint_unused_imports` walks the entry module's own
    // co-equal peer files, each with ITS OWN byte offsets). Decoding such a
    // span against the ENTRY file's `src` unconditionally (old code) landed
    // line:col on unrelated text in the entry file (another import, a doc
    // comment) — same class of cross-file misattribution already fixed for
    // hard errors via `build_source_map`/`render_with_map` above (Plan 81
    // Ф.8.1). Mirrored here, but built ONLY on demand (peer sources are
    // re-read from disk) — most files have zero non-entry-file lint findings,
    // so this must not cost every `nova check` a disk read per peer.
    let raw_lint_warnings = nova_codegen::lints::lint_module(&module);
    let needs_lint_smap = raw_lint_warnings
        .iter()
        .any(|w| w.diag.span.file_id != nova_codegen::diag::MAIN_FILE_ID);
    let lint_smap = if needs_lint_smap {
        Some(build_source_map(&module, &src, path))
    } else {
        None
    };
    let mut lint_warnings: Vec<String> = raw_lint_warnings
        .into_iter()
        .map(|w| {
            let (warn_src, warn_path): (&str, String) =
                if w.diag.span.file_id == nova_codegen::diag::MAIN_FILE_ID {
                    (src.as_str(), path.display().to_string())
                } else {
                    let map = lint_smap.as_ref().expect("built above when file_id != MAIN");
                    (map.source_for(w.diag.span.file_id), map.path_for(w.diag.span.file_id).to_string())
                };
            let (line, col) = nova_codegen::diag::byte_to_line_col(warn_src, w.diag.span.start);
            // Plan 181 (D347): demangle synthesized `__sN` rebind names so a lint
            // on a rebound variable shows the original user name, not `x__s1`.
            let msg = nova_codegen::alpha_rename::demangle_rebind_names(&w.diag.message);
            format!("{}:{}:{}: {} [{}]", warn_path, line, col, msg, w.rule)
        })
        .collect();
    // Plan 210: embed_dir's W_EMBED_DIR_* (captured earlier, before
    // lint_warnings existed) join the same reported-warnings surface.
    lint_warnings.extend(embed_warnings);
    for warning in parser_warnings {
        let (line, col) = nova_codegen::diag::byte_to_line_col(&src, warning.span.start);
        lint_warnings.push(format!("{}:{}:{}: {}", path.display(), line, col, warning.message));
    }

    // 6. Plan 185: `--lint` — конвенционные W_*-правила поверх ТОГО ЖЕ
    // реестра, что и `nova lint`. Прогоняем по СВЕЖЕМУ per-file parse
    // (без import-inline): findings только из самого файла, span'ы —
    // file-local (иначе реестр линтовал бы вмерженный prelude/std в
    // каждый проверяемый файл).
    if conv_lint {
        if let Ok((fresh, _)) = nova_codegen::parser::parse_collecting_warnings(&src) {
            let opts = conv_lint_options_for(path);
            for w in nova_codegen::lints::run_conv_rules(Some(&fresh), &src, &opts, None) {
                let (line, col) =
                    nova_codegen::diag::byte_to_line_col(&src, w.diag.span.start);
                lint_warnings.push(format!(
                    "{}:{}:{}: {} [{}]",
                    path.display(), line, col, w.diag.message, w.rule
                ));
            }
        }
    }

    let error = lower_const_functions(&mut module, &check_env).err().map(|errs| {
        let smap = build_source_map(&module, &src, path);
        errs.iter().map(|d| d.render_with_map(&smap)).collect::<Vec<_>>().join("\n")
    });
    CheckResult {
        file: path.to_path_buf(),
        error,
        warnings: lint_warnings,
        elapsed_ms: measure(t0),
    }
}

/// Plan 185: полный рекурсивный обход .nv (для lint — включая peer-файлы
/// folder-модулей, которые test-discovery walker пропускает).
fn lint_walk_all_nv(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let entries = std::fs::read_dir(root)
        .map_err(|e| anyhow!("read_dir {}: {:#}", root.display(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| anyhow!("read_dir entry: {:#}", e))?;
        let path = entry.path();
        if path.is_dir() {
            lint_walk_all_nv(&path, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some("nv") {
            out.push(path);
        }
    }
    Ok(())
}

/// Plan 185: контекст файла для реестра конвенционных правил.
fn conv_lint_options_for(path: &Path) -> nova_codegen::lints::ConvLintOptions {
    let s = path.to_string_lossy().replace('\\', "/");
    let in_std = (s.contains("/std/") || s.starts_with("std/"))
        && !s.ends_with("_test.nv");
    // Definition-site `Vec[T]` — папка std/collections/vec/ ПЛЮС её
    // вынесенные поверхности vec_iter.nv / vec_lazy.nv (реализация самого
    // Vec[T]-итератор-слоя; receiver-позиция требует номинального спеллинга).
    // Plan 195: std на `src/` — оба substring-варианта ("/collections/vec/",
    // "/collections/vec_") уже layout-agnostic (не зависят от того, что
    // предшествует "collections" в пути), поэтому доп. хардкод не нужен.
    let in_vec_module = s.contains("/collections/vec/")
        || s.contains("/collections/vec_")
        || s.starts_with("std/collections/vec");
    // Пути от `nova lint <dir>` относительные (`spec_tests/...`, `nova_tests/...`,
    // без ведущего `/`); матчим БЕЗ ведущего слэша, иначе in_test-исключение
    // (W_VEC_SPELLING off в тестах — .of-вариадик канон владельца) тихо не
    // срабатывало на CI-прогонах `nova lint spec_tests`/`nova lint nova_tests`
    // → 13 ложных находок держали gate красным (fix 2026-07-11).
    let in_test = s.ends_with("_test.nv") || s.contains("nova_tests/")
        || s.contains("spec_tests/");
    // Владелец 2026-07-21: `std/src/runtime/string/**` — реализация самого
    // str-примитива (`@concat`/etc., transform.nv и соседи) — не сайт для
    // W_STR_CONCAT_METHOD-канонизации, это и есть канон-определение.
    let in_str_runtime_impl = s.contains("/runtime/string/")
        || s.starts_with("std/runtime/string/")
        || s.starts_with("runtime/string/");
    nova_codegen::lints::ConvLintOptions {
        in_std, in_vec_module, in_test, in_str_runtime_impl,
    }
}

/// Plan 185: `nova lint [paths]` — прогон реестра конвенционных правил
/// по .nv-файлам без type-check/codegen. Без `--deny` находки —
/// информационные (exit 0 даже если есть находки, как rustc warn-lints).
/// Ф.3 ([M-185-lint-deny-gate]): `--deny` — CI/приёмочный гейт (W→E):
/// денай-находки печатаются как `error` и переводят exit-код в 1.
fn cmd_lint(
    paths: &[PathBuf],
    rule: Option<&str>,
    list_rules: bool,
    include_runtime: bool,
    skip: &[String],
    quiet: bool,
    deny: Option<&str>,
) -> Result<()> {
    use std::collections::HashSet;

    // Ф.3: режим --deny. Без значения — денай ВСЕХ правил реестра;
    // `--deny=W_X,W_Y` — только перечисленные (валидация id как у --rule).
    enum DenyMode {
        Off,
        All,
        Rules(HashSet<String>),
    }
    let deny_mode = match deny {
        None => DenyMode::Off,
        Some(spec) if spec.trim().is_empty() => DenyMode::All,
        Some(spec) => {
            let known: HashSet<&str> =
                nova_codegen::lints::conv_rule_ids().into_iter().collect();
            let mut set = HashSet::new();
            for id in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if !known.contains(id) {
                    return Err(usage_err(format!(
                        "unknown lint rule `{}` in --deny; see `nova lint --list-rules`",
                        id
                    )));
                }
                set.insert(id.to_string());
            }
            if set.is_empty() {
                return Err(usage_err("--deny: empty rule list"));
            }
            DenyMode::Rules(set)
        }
    };

    if list_rules {
        println!("Registry of convention rules (Plan 185):");
        for r in nova_codegen::lints::CONV_RULES {
            println!("  {:28} {}", r.id, r.summary);
        }
        return Ok(());
    }

    // --rule W_X,W_Y — выборочное включение (с валидацией id).
    let enabled: Option<HashSet<String>> = match rule {
        None => None,
        Some(spec) => {
            let known: HashSet<&str> =
                nova_codegen::lints::conv_rule_ids().into_iter().collect();
            let mut set = HashSet::new();
            for id in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if !known.contains(id) {
                    return Err(usage_err(format!(
                        "unknown lint rule `{}`; see `nova lint --list-rules`",
                        id
                    )));
                }
                set.insert(id.to_string());
            }
            if set.is_empty() {
                return Err(usage_err("--rule: empty rule list"));
            }
            Some(set)
        }
    };

    // Сбор файлов — как в cmd_check.
    let owned_root;
    let resolved_paths: Vec<PathBuf> = if paths.is_empty() {
        owned_root = find_repo_root()?;
        vec![owned_root.clone()]
    } else {
        paths.to_vec()
    };
    let std_runtime_dir = std_runtime_dir_hint();
    let mut files: Vec<PathBuf> = Vec::new();
    for p in &resolved_paths {
        if !p.exists() {
            return Err(usage_err(format!("path not found: {}", p.display())));
        }
        if p.is_file() {
            require_nova_source(p)?;
            files.push(p.clone());
        } else if p.is_dir() {
            // НЕ test_runner::walk_nv: тот — test-discovery walker и молча
            // пропускает peer-файлы folder-модулей (wire.nv и т.п.), а lint
            // должен видеть ВСЕ .nv-файлы. Полный рекурсивный обход.
            let mut found = Vec::new();
            lint_walk_all_nv(p, &mut found)
                .map_err(|e| anyhow!("walk {}: {:#}", p.display(), e))?;
            for f in found {
                // `neg/`/`*_neg/`-фикстуры — намеренно неканонический код
                // (EXPECT_COMPILE_ERROR), конвенции к ним не применяются.
                let is_neg_fixture = f.components().any(|c| {
                    c.as_os_str().to_str().map_or(false, |s| {
                        s == "neg" || s.ends_with("_neg")
                    })
                });
                if is_neg_fixture {
                    continue;
                }
                // `lint/`-фикстуры (spec_tests/conformance/lint/…) — намеренные
                // находки/чистые эталоны для самого линт-реестра (Plan 198),
                // конвенции к ним не применяются при рекурсивном обходе.
                // Явный вызов `nova lint <файл>` (ветка `p.is_file()` выше)
                // этот фильтр обходит — self-test job линтует их напрямую.
                let is_lint_fixture = f.components().any(|c| {
                    c.as_os_str().to_str().map_or(false, |s| s == "lint")
                });
                if is_lint_fixture {
                    continue;
                }
                if !should_skip_path_full(&f, Some(p), include_runtime, skip, std_runtime_dir.as_deref()) {
                    files.push(f);
                }
            }
        } else {
            return Err(usage_err(format!(
                "path is neither file nor directory: {}",
                p.display()
            )));
        }
    }
    let mut seen = std::collections::HashSet::new();
    files.retain(|p| match p.canonicalize() {
        Ok(c) => seen.insert(c),
        Err(_) => true,
    });
    files.sort();

    if files.is_empty() {
        if !quiet {
            println!("no .nv files to lint");
        }
        return Ok(());
    }

    let mut findings = 0usize;
    let mut deny_hits = 0usize;
    let mut parse_failures = 0usize;
    for f in &files {
        let src = match read_file(f) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{}: read: {:#}", f.display(), e);
                parse_failures += 1;
                continue;
            }
        };
        // Per-file parse без import-resolution: правила синтаксические,
        // span'ы file-local. Parse-fail → текст-правила всё равно работают.
        let module = match nova_codegen::parser::parse_collecting_warnings(&src) {
            Ok((m, warnings)) => {
                // Parser warnings are independent of the optional convention
                // registry. A filtered lint run reports only requested rules.
                if enabled.is_none() {
                    for warning in warnings {
                        let (line, col) = nova_codegen::diag::byte_to_line_col(&src, warning.span.start);
                        if nova_codegen::lints::parser_style_allowed(&src, line, &warning.message) {
                            continue;
                        }
                        let denied = matches!(deny_mode, DenyMode::All);
                        if denied { deny_hits += 1; }
                        findings += 1;
                        let level = if denied { "error" } else { "warning" };
                        println!("{}:{}:{}: {}: {}", f.display(), line, col, level, warning.message);
                    }
                }
                Some(m)
            }
            Err(d) => {
                // Файл не парсится — это дело `nova check`, не lint.
                // Прогоняем только текст-правила, прогон не валим.
                if !quiet {
                    eprintln!("{}: parse failed ({}) — text-rules only",
                        f.display(), d.message.lines().next().unwrap_or(""));
                }
                parse_failures += 1;
                None
            }
        };
        let opts = conv_lint_options_for(f);
        let warnings = nova_codegen::lints::run_conv_rules(
            module.as_ref(),
            &src,
            &opts,
            enabled.as_ref(),
        );
        for w in &warnings {
            let (line, col) =
                nova_codegen::diag::byte_to_line_col(&src, w.diag.span.start);
            // Ф.3: денай-хиты печатаются как `error` (W→E), остальное как
            // `warning` — тот же текстовый формат, что и check.
            let is_denied = match &deny_mode {
                DenyMode::Off => false,
                DenyMode::All => true,
                DenyMode::Rules(set) => set.contains(w.rule),
            };
            if is_denied {
                deny_hits += 1;
            }
            let level = if is_denied { "error" } else { "warning" };
            println!(
                "{}:{}:{}: {}: {} [{}]",
                f.display(), line, col, level, w.diag.message, w.rule
            );
        }
        findings += warnings.len();
    }

    if !quiet || findings > 0 {
        println!();
        println!(
            "lint: {} file(s), {} finding(s){}{}",
            files.len(),
            findings,
            if !matches!(deny_mode, DenyMode::Off) {
                format!(", {} denied (--deny, exit 1)", deny_hits)
            } else {
                String::new()
            },
            if parse_failures > 0 {
                format!(", {} parse-failure(s) (text-rules only)", parse_failures)
            } else {
                String::new()
            }
        );
    }
    // Без --deny находки информационные (exit 0) — CI/приёмка обязана
    // явно попросить гейт `--deny` (Ф.3, [M-185-lint-deny-gate]).
    if deny_hits > 0 {
        Err(anyhow!("{} lint finding(s) denied (--deny)", deny_hits))
    } else {
        Ok(())
    }
}

/// Plan 195: манифест-derived `<std-source-root>/runtime` (уважает `[lib]
/// src` в `std/nova.toml` через `resolve_std_path`) — используется вместо
/// хардкода литерала `"std/runtime/"` или `"std/src/runtime/"`, чтобы skip
/// не зависел от того, живёт ли std плоско или на `src/`. `None`, если repo
/// root не резолвится (redundant safety net — тогда skip просто не
/// применяется).
fn std_runtime_dir_hint() -> Option<PathBuf> {
    let repo = find_repo_root().ok()?;
    Some(nova_codegen::manifest::resolve_std_path(&repo).join("runtime"))
}

/// Marker written verbatim at the top of every file `nova-codegen
/// emit-runtime-stubs` still regenerates (Plan 13). [`is_autogen_runtime_stub`]
/// probes for this instead of trusting directory location — see that fn's doc.
const AUTOGEN_STUB_MARKER: &str = "AUTO-GENERATED by `nova-codegen";

/// Is `p` still literally overwritten by `nova-codegen emit-runtime-stubs`?
/// [M-check-folder-enumerator-skips-no-prelude] (2026-07-17): the runtime-skip
/// in [`classify_skip_path`] used to be PATH-based (anything under
/// `std_runtime_dir_hint()`, i.e. all of `std/src/runtime/**`) — stale since
/// the Plan 152 folder-module split + the char/numeric/str "NOT auto-gen
/// anymore" retirements (`compiler-codegen/src/codegen/runtime_registry.rs`:
/// only `math_runtime()` still returns real entries; `str_runtime()` /
/// `numeric_runtime()` return `vec![]`). The blanket directory form silently
/// hid every hand-written file under `runtime/` — e.g. the whole
/// `runtime/string/*` folder-module — from `nova check <dir>`/`nova lint
/// <dir>`. Read the file's own header marker instead: `math.nv` (and the
/// unrelated `std/src/unicode/*_data.nv` generated tables, already outside
/// `std_runtime_dir`) still carry it; everything else under `runtime/`
/// doesn't. Read failure ⇒ conservatively NOT a stub (let the real check
/// surface whatever the read error implies, rather than silently hiding it).
fn is_autogen_runtime_stub(p: &Path) -> bool {
    match std::fs::read_to_string(p) {
        Ok(s) => s.lines().take(3).any(|l| l.contains(AUTOGEN_STUB_MARKER)),
        Err(_) => false,
    }
}

/// [M-check-folder-enumerator-skips-no-prelude]: WHY a candidate `.nv` file is
/// excluded from a folder-walk `nova check`/`nova lint` run — lets callers
/// report an honest "skipped N file(s) (reason)" instead of an ambiguous
/// silent "no .nv files to check" (which used to fire identically whether a
/// directory was genuinely empty or every file in it got filtered).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SkipReason {
    /// Matched a user-supplied `--skip <substr>` pattern.
    UserPattern,
    /// Still-regenerated `nova-codegen emit-runtime-stubs` output (see
    /// [`is_autogen_runtime_stub`]) — editing it is pointless, content is derived.
    AutogenStub,
    /// Dotfile/`_`-prefixed path component, or `target`/`node_modules`/`vendor`.
    Housekeeping,
}

/// Hard-coded skip patterns (Plan 36 R3 minimal version), classified by reason.
/// `include_runtime=true` отключает skip auto-gen std-runtime.
/// `skip` — user-provided substrings (--skip flag).
/// `std_runtime_dir` — см. [`std_runtime_dir_hint`]; передаётся вызывающим
/// кодом один раз (не пересчитывается на каждый файл).
fn classify_skip_path(
    p: &Path,
    root: Option<&Path>,
    include_runtime: bool,
    skip: &[String],
    std_runtime_dir: Option<&Path>,
) -> Option<SkipReason> {
    let s = p.to_string_lossy().replace('\\', "/");
    // User-provided skip patterns first.
    for pat in skip {
        if !pat.is_empty() && s.contains(pat) {
            return Some(SkipReason::UserPattern);
        }
    }
    // Skip auto-gen std-runtime stubs (unless --include-runtime). Path-scoped
    // (canonicalize + starts_with — корень читается из манифеста std, `[lib]
    // src`, поэтому одинаково корректен для любой раскладки std-пакета) PLUS
    // content-marker-gated (2026-07-17 fix, see [`is_autogen_runtime_stub`]) —
    // only genuinely-still-generated files under the runtime tree are skipped,
    // not the whole tree.
    if !include_runtime {
        if let Some(dir) = std_runtime_dir {
            let under_runtime = match (p.canonicalize(), dir.canonicalize()) {
                (Ok(pc), Ok(dc)) => pc.starts_with(&dc),
                // canonicalize может не сработать (напр. синтетический path
                // в unit-тестах) — best-effort fallback на raw prefix.
                _ => p.starts_with(dir),
            };
            if under_runtime && is_autogen_runtime_stub(p) {
                return Some(SkipReason::AutogenStub);
            }
        }
    }
    // Служебные каталоги — `_`/`.`-префикс, target/node_modules/vendor.
    //
    // СУДИТСЯ ТОЛЬКО ТО, ЧТО ВНУТРИ ЗАПРОШЕННОГО ДЕРЕВА, и это не мелочь
    // оформления. Раньше правило шло по ВСЕМ компонентам полного пути, и
    // `nova check .` не проверял НИЧЕГО: первый компонент — `.`, значит каждый
    // найденный файл объявлялся служебным, обход оставался пустым, команда
    // печатала «no .nv files to check» и возвращала НОЛЬ. Зелёный свет на
    // проекте, который не компилируется, — худший вид отказа: он неотличим от
    // успеха. Замер на одной рабочей области с одной намеренной ошибкой типа:
    // `.` → 0/ничего, `./src` → 0/ничего, `src` → 1/ошибка найдена,
    // абсолютный путь → 1/ошибка найдена.
    //
    // По той же причине не судятся ПРЕДКИ корня: проект, лежащий в
    // `~/.config/proj`, — обычный проект, а не служебный каталог.
    //
    // `Component::Normal` обязателен: `.` и `..` — это способ записи пути, а не
    // имена каталогов, и «начинается с точки» к ним неприменимо.
    let rel = root.and_then(|r| p.strip_prefix(r).ok()).unwrap_or(p);
    for comp in rel.components() {
        let std::path::Component::Normal(os) = comp else { continue };
        if let Some(name) = os.to_str() {
            if name.starts_with('_') || name.starts_with('.') {
                return Some(SkipReason::Housekeeping);
            }
            if matches!(name, "target" | "node_modules" | "vendor") {
                return Some(SkipReason::Housekeeping);
            }
        }
    }
    None
}

/// Hard-coded skip patterns (Plan 36 R3 minimal version).
/// `include_runtime=true` отключает skip auto-gen std-runtime.
/// `skip` — user-provided substrings (--skip flag).
/// `std_runtime_dir` — см. [`std_runtime_dir_hint`]; передаётся вызывающим
/// кодом один раз (не пересчитывается на каждый файл).
fn should_skip_path_full(
    p: &Path,
    root: Option<&Path>,
    include_runtime: bool,
    skip: &[String],
    std_runtime_dir: Option<&Path>,
) -> bool {
    classify_skip_path(p, root, include_runtime, skip, std_runtime_dir).is_some()
}

/// Backward-compat shim (default flags — no override).
#[allow(dead_code)]
fn should_skip_path(p: &Path) -> bool {
    should_skip_path_full(p, None, false, &[], std_runtime_dir_hint().as_deref())
}

fn num_cpus() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

fn cmd_run(_path: &Path) -> Result<()> {
    // Интерпретатор Nova (treewalk) сейчас НЕ поддерживается. Nova
    // тестируется и шипится через C-codegen; `nova run` оставлен видимой
    // командой только чтобы дать понятную ошибку и направить на codegen.
    // Сам treewalk-движок (compiler-codegen/src/interp) сохранён для
    // справки, но не обслуживается.
    bail!(
        "the Nova interpreter (`nova run`) is currently NOT supported.\n\
         Use `nova build <file>` to compile to an executable, or `nova test` \
         to compile and run tests (both via C codegen)."
    )
}

/// Plan 45 Ф.12 / D107: `nova doc <file> [--format markdown|json]
/// [--json-schema]`.
///
/// MVP: один входной файл, вывод в stdout. Никаких подкоманд (workspace/
/// --output-dir/--watch — Plan 45.A или отдельные субкоманды позже).
fn cmd_doc(path: &Path, format: &str, json_schema: bool, include_private: bool, run_doc_tests: bool, check: bool, watch: bool, coverage: bool, coverage_threshold: Option<u32>, jobs: usize, scrape_examples: Option<&Path>, strict: bool, mutate_contracts: bool, real_exec: bool, output_dir: Option<&Path>) -> Result<()> {
    // Plan 45 Ф.33.3: load nova.toml [doc] config if present. CLI args override.
    let (final_strict, final_coverage_threshold) =
        apply_doc_config(strict, coverage_threshold);
    let strict = final_strict;
    let coverage_threshold = final_coverage_threshold;
    // `--json-schema` — печатает embedded схему и выходит (D107).
    if json_schema {
        println!("{}", nova_doc_embedded_schema());
        return Ok(());
    }

    // Registry 821: `doc` was the one entry of eight without an extension check,
    // so `nova doc hello.txt` exited 0 with an empty document instead of refusing.
    // It goes through the same door as the other seven now. Guarded by `is_file`
    // because a directory is legal here -- that is workspace mode, just below.
    if path.is_file() {
        require_nova_source(path)?;
    }
    // Plan 45 Ф.21.7: workspace-режим. Если path — каталог, рекурсивно
    // парсим все *.nv и строим multi-module DocTree.
    if path.is_dir() {
        // Plan 45 Ф.25.4: mutate_contracts пока single-file only (workspace
        // mode требует cross-module test-runner integration — Ф.25.5).
        return cmd_doc_workspace(path, format, include_private, run_doc_tests, check, coverage, coverage_threshold, jobs, strict, mutate_contracts, real_exec, output_dir);
    }
    if !path.is_file() {
        bail!("file not found: {}", path.display());
    }
    if watch {
        return cmd_doc_watch(path, format, include_private, run_doc_tests, check, coverage, strict);
    }
    let src = read_file(path)?;
    let path_str = path.to_string_lossy();
    let (mut module, parser_warnings) = nova_codegen::parser::parse_collecting_warnings(&src)
        .map_err(|d| anyhow!("{}", d.render(&src, &path_str)))?;
    check_module_path(path, &module, find_repo_root().ok().as_deref())?;
    // Plan 45 MVP: для single-file mode `nova doc <file>` НЕ резолвим
    // импорты — иначе items из auto-imported std/prelude и других
    // модулей попадают в output. Это даёт "documentation of THIS
    // file" по дефолту. Workspace-режим (`nova doc --workspace`) и
    // multi-module DocTree — Plan 45.A.
    //
    // Без resolve_imports type-check может ругаться на cross-file
    // символы. Для MVP doc-pipeline'а мы прощаем type-check ошибки
    // (но всё ещё парсим — без parse fail нельзя получить AST).
    // Если type-check падает — продолжаем с partial information;
    // production-grade `nova doc --check` (Plan 45 Ф.14) будет
    // делать полный type-check.
    let _ = nova_codegen::types::check_module(&module);
    nova_codegen::types::infer_effects(&mut module);
    // Plan 71 / D127: seed peer_files[0].path для DocModule.source_paths →
    // fixture-detection lints. Без resolve_imports_inline peer_files empty.
    ensure_entry_peer_path(&mut module, path);
    let mut tree = nova_codegen::doc::build(&module);
    for warning in parser_warnings {
        let (rule, message) = warning.message.split_once(": ").unwrap_or(("parser", &warning.message));
        tree.warnings.push(nova_codegen::doc::doctree::DocWarning {
            rule: rule.into(), item_id: "<module>".into(), message: message.into(),
        });
    }
    // Plan 45 Ф.26.2 / Ф.23.4: populate handler matrix (Effect.handlers).
    nova_codegen::doc::populate_handler_matrix(&mut tree, &src);
    // Plan 45 Ф.22.3 / D107: source_root = parent dir файла, relative
    // от CWD (для portable/deterministic output across machines).
    tree.source_root = path.parent().map(|d| {
        let s = d.display().to_string();
        if s.is_empty() { ".".to_string() } else { s.replace('\\', "/") }
    });
    if !include_private {
        nova_codegen::doc::strip_private(&mut tree);
    }
    // Plan 45 Ф.24.9: --scrape-examples <workspace>
    if let Some(ws) = scrape_examples {
        nova_codegen::doc::scraper::scrape_examples(&mut tree, ws);
    }
    if coverage {
        return cmd_doc_coverage(&tree, coverage_threshold);
    }
    if check {
        let lint_config = build_lint_config_for(path);
        return cmd_doc_check(&tree, format, &lint_config, strict);
    }
    if mutate_contracts {
        return cmd_doc_mutate_contracts(&tree, format, if real_exec { Some(&src) } else { None });
    }
    if run_doc_tests {
        let summary = nova_codegen::doc::test_runner::run_doc_tests_with_context(&tree.doc_tests, Some(&src), Some(path));
        let total = summary.results.len();
        let passed = summary.passed();
        let failed = summary.failed();
        let skipped = summary.skipped();
        for r in &summary.results {
            match &r.outcome {
                nova_codegen::doc::test_runner::DocTestOutcome::Passed => {
                    println!("ok   {}", r.id);
                }
                nova_codegen::doc::test_runner::DocTestOutcome::Failed(msg) => {
                    println!("FAIL {} — {}", r.id, msg);
                }
                nova_codegen::doc::test_runner::DocTestOutcome::Skipped(reason) => {
                    println!("skip {} ({})", r.id, reason);
                }
            }
        }
        println!(
            "\ndoc-tests: {} passed, {} failed, {} skipped (total {})",
            passed, failed, skipped, total
        );
        if !summary.all_passed() {
            std::process::exit(1);
        }
        return Ok(());
    }
    // Plan 45 Ф.31.4: html + --output-dir → multi-page output.
    if format == "html" {
        if let Some(out_dir) = output_dir {
            return write_html_multipage(&tree, out_dir);
        }
    }
    let out = match format {
        "markdown" | "md" => nova_codegen::doc::render_markdown_with_source(&tree, &src),
        "json" => nova_codegen::doc::render_json_with_source(&tree, &src),
        // Plan 45 Ф.31.1: HTML output MVP (single-page, embedded CSS).
        "html" => nova_codegen::doc::render_html(&tree),
        other => {
            return Err(usage_err(format!(
                "unknown --format `{}` (supported: `markdown`, `json`, `html`)",
                other
            )));
        }
    };
    print!("{}", out);
    // Plan 45 Ф.25.1: --strict — fail на любые diagnostic warnings.
    if strict && !tree.warnings.is_empty() {
        eprintln!("\ndoc: {} warning(s) (--strict mode)", tree.warnings.len());
        for w in &tree.warnings {
            eprintln!("  [{}] {}: {}", w.rule, w.item_id, w.message);
        }
        std::process::exit(1);
    }
    Ok(())
}

/// Plan 45 Ф.21.7 — workspace mode. Рекурсивно собирает все *.nv
/// в каталоге, парсит каждый, строит unified DocTree (cross-module
/// intra-doc-links резолвятся). Поддерживает --format / --check /
/// --test / --coverage / --include-private.
fn cmd_doc_workspace(
    dir: &Path,
    format: &str,
    include_private: bool,
    run_doc_tests: bool,
    check: bool,
    coverage: bool,
    coverage_threshold: Option<u32>,
    jobs: usize,
    strict: bool,
    mutate_contracts: bool,
    real_exec: bool,
    output_dir: Option<&Path>,
) -> Result<()> {
    let mut files: Vec<PathBuf> = Vec::new();
    walk_nv_files(dir, &mut files)?;
    files.sort();
    if files.is_empty() {
        bail!("no .nv files found under `{}`", dir.display());
    }

    // Plan 45 Ф.24.13: parallel parse+typecheck via std::thread::scope.
    // Threshold: ≥4 files. Below — sequential (thread overhead not worth it).
    // jobs=0 → auto (logical CPUs); jobs=1 → sequential; jobs=N → N threads.
    const PARALLEL_THRESHOLD: usize = 4;
    let use_parallel = files.len() >= PARALLEL_THRESHOLD && jobs != 1;

    // Result type per file: Ok(source, module) or Err(warning_string).
    type ParseResult = Result<(String, nova_codegen::ast::Module), String>;

    let raw_results: Vec<ParseResult> = if use_parallel {
        let num_threads = if jobs == 0 {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .min(files.len())
        } else {
            jobs.min(files.len())
        };

        // Chunk files into num_threads buckets; each thread processes its chunk
        // sequentially. This avoids spawning one thread per file while still
        // saturating available CPUs.
        let chunk_size = files.len().div_ceil(num_threads);
        let chunks: Vec<&[PathBuf]> = files.chunks(chunk_size).collect();

        // Use a Mutex-wrapped results Vec so threads can push in order-agnostic way.
        // Then we re-sort by original file index to maintain deterministic order.
        let indexed_results: std::sync::Mutex<Vec<(usize, ParseResult)>> =
            std::sync::Mutex::new(Vec::with_capacity(files.len()));

        std::thread::scope(|s| {
            let mut base = 0usize;
            for chunk in &chunks {
                let chunk = *chunk;
                let start_idx = base;
                base += chunk.len();
                let results_ref = &indexed_results;
                s.spawn(move || {
                    for (i, f) in chunk.iter().enumerate() {
                        let file_idx = start_idx + i;
                        let pr = parse_one_file(f);
                        results_ref.lock().unwrap().push((file_idx, pr));
                    }
                });
            }
        });

        // Reconstruct in original file order.
        let mut indexed = indexed_results.into_inner().unwrap();
        indexed.sort_by_key(|(i, _)| *i);
        indexed.into_iter().map(|(_, r)| r).collect()
    } else {
        // Sequential path — identical logic, no threads.
        files.iter().map(|f| parse_one_file(f)).collect()
    };

    // Plan 45 Ф.22.5 / D107: workspace graceful-fail — продолжаем при
    // parse-ошибках в отдельных файлах (как rustdoc), выводим warnings
    // в stderr. Hard-fail только если 0 файлов распарсилось.
    let mut modules: Vec<nova_codegen::ast::Module> = Vec::with_capacity(files.len());
    let mut sources: Vec<String> = Vec::with_capacity(files.len());
    let mut parse_warnings: Vec<String> = Vec::new();

    for pr in raw_results {
        match pr {
            Ok((src, m)) => {
                sources.push(src);
                modules.push(m);
            }
            Err(w) => parse_warnings.push(w),
        }
    }
    for w in &parse_warnings {
        eprintln!("{}", w);
    }
    if modules.is_empty() && !files.is_empty() {
        bail!("all files in `{}` contain parse errors", dir.display());
    }
    let mut tree = nova_codegen::doc::build_workspace(&modules);
    // Plan 45 Ф.27.1: workspace handler matrix через per-module sources map.
    // Modules и sources Vec'ы parallel'ные (same length, same order), но
    // tree.modules sorted by path. Поэтому строим map module_path → source.
    let sources_by_module: std::collections::BTreeMap<String, String> = modules.iter()
        .zip(sources.iter())
        .map(|(m, s)| (m.name.join("."), s.clone()))
        .collect();
    nova_codegen::doc::populate_handler_matrix_workspace(&mut tree, &sources_by_module);
    // Plan 45 Ф.22.3 / D107: workspace source_root = переданный dir,
    // как есть (relative от CWD для portability).
    tree.source_root = Some(dir.display().to_string().replace('\\', "/"));
    if !include_private {
        nova_codegen::doc::strip_private(&mut tree);
    }
    if coverage {
        return cmd_doc_coverage(&tree, coverage_threshold);
    }
    if check {
        let lint_config = build_lint_config_for(dir);
        return cmd_doc_check(&tree, format, &lint_config, strict);
    }
    if mutate_contracts {
        // Plan 45 Ф.29.4: workspace-mode mutation testing real-exec.
        let report = if real_exec {
            nova_codegen::doc::mutation::run_mutation_analysis_executed_workspace(&tree, &sources_by_module)
        } else {
            nova_codegen::doc::mutation::run_mutation_analysis(&tree)
        };
        return print_mutation_report(&report, format);
    }
    if run_doc_tests {
        // Plan 45 Ф.22.7: workspace doc-tests с crate-scope.
        // Каждый тест получает source своего исходного модуля для
        // crate-scope injection (аналог single-file Ф.21.1).
        // Используем concatenated sources как best-effort fallback:
        // doc-test'ам нужен только scope своего модуля, но merged
        // sources покрывают cross-module cases тоже.
        let combined_source = sources.join("\n\n");
        let summary = nova_codegen::doc::test_runner::run_doc_tests_with_context(
            &tree.doc_tests,
            Some(&combined_source),
            Some(dir),
        );
        return print_doc_test_summary(summary);
    }
    // Plan 45 Ф.31.4: html + --output-dir → multi-page output (workspace mode).
    if format == "html" {
        if let Some(out_dir) = output_dir {
            return write_html_multipage(&tree, out_dir);
        }
    }
    let out = match format {
        "markdown" | "md" => nova_codegen::doc::render_markdown(&tree),
        "json" => nova_codegen::doc::render_json(&tree),
        // Plan 45 Ф.31.1: HTML output MVP в workspace mode.
        "html" => nova_codegen::doc::render_html(&tree),
        other => bail!("unknown --format `{}` (supported: `markdown`, `json`, `html`)", other),
    };
    print!("{}", out);
    // Plan 45 Ф.25.1: --strict — fail на любые diagnostic warnings.
    if strict && !tree.warnings.is_empty() {
        eprintln!("\ndoc: {} warning(s) (--strict mode)", tree.warnings.len());
        for w in &tree.warnings {
            eprintln!("  [{}] {}: {}", w.rule, w.item_id, w.message);
        }
        std::process::exit(1);
    }
    Ok(())
}

fn walk_nv_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            walk_nv_files(&p, out)?;
        } else if p.extension().map(|e| e == "nv").unwrap_or(false) {
            out.push(p);
        }
    }
    Ok(())
}

/// Helper для check-mode (используется и single-file и workspace).
/// Plan 45 Ф.23.12: теперь агрегирует все §11.5 lints.
// Plan 45 Ф.24.4: structured check issue (rule + item_id + message + severity).
struct CheckIssue {
    rule: String,
    item_id: String,
    message: String,
    severity: &'static str,
}

/// Plan 71 / D127: load manifest near `path` (file or dir) and build a
/// `LintConfig` reflecting `enforce-stability` flag and canonical fixture
/// directories. `path` может быть file (нормальный walk-up к nova.toml)
/// или directory (используем sentinel-файл внутри для canonicalize).
///
/// Manifest не найден → default lenient config (strict_stability=false).
fn build_lint_config_for(path: &Path) -> nova_codegen::doc::LintConfig {
    let mut cfg = nova_codegen::doc::LintConfig::default();
    // `find_manifest` ожидает существующий path (canonicalize'ит). Для
    // directory передаём sentinel-файл внутри (он не обязан существовать —
    // canonicalize упадёт и мы fallback'нем к walking parents from dir).
    let manifest = if path.is_dir() {
        // Используем any-file-like sentinel: parent walk from <dir>/anything
        // даст nova.toml в самом <dir> либо выше.
        nova_codegen::manifest::find_manifest(&path.join("__lint_probe__"))
            .or_else(|| {
                // Fallback: walking parents from path itself, ищем nova.toml
                // через manual loop (find_manifest требует canonicalize).
                let mut dir = path.to_path_buf();
                loop {
                    let toml = dir.join("nova.toml");
                    if toml.is_file() {
                        return nova_codegen::manifest::parse_manifest(&toml, &dir);
                    }
                    if !dir.pop() {
                        return None;
                    }
                }
            })
    } else {
        nova_codegen::manifest::find_manifest(path)
    };
    if let Some(m) = manifest {
        cfg.strict_stability = m.enforce_stability;
    }
    cfg
}

fn cmd_doc_check(
    tree: &nova_codegen::doc::DocTree,
    format: &str,
    lint_config: &nova_codegen::doc::LintConfig,
    strict: bool,
) -> Result<()> {
    let mut issues: Vec<CheckIssue> = Vec::new();
    // Broken links.
    for link in &tree.links {
        if link.target_id.is_none() {
            let from = link.from_id.as_deref().unwrap_or("<module>").to_string();
            issues.push(CheckIssue {
                rule: "broken-link".to_string(),
                item_id: from,
                message: format!("broken link [{}]", link.text),
                severity: "error",
            });
        }
    }
    // Missing summaries.
    for m in &tree.modules {
        for it in &m.items {
            if it.visibility == nova_codegen::doc::Visibility::Export && it.summary.is_none() {
                issues.push(CheckIssue {
                    rule: "missing-summary".to_string(),
                    item_id: it.id.clone(),
                    message: "exported item has no summary".to_string(),
                    severity: "error",
                });
            }
        }
    }
    // Lint violations. Plan 71 / D127: severity-aware — `public-missing-stability`
    // emit'ится с Warning по default; Error только под `enforce-stability = true`.
    for v in nova_codegen::doc::run_lints(tree, lint_config) {
        issues.push(CheckIssue {
            rule: v.rule.to_string(),
            item_id: v.item_id,
            message: v.message,
            severity: v.severity.as_str(),
        });
    }

    // Plan 45 Ф.25.1: doc-collection warnings (malformed attrs, ambiguous links,
    // unknown modifiers). Severity = warning — `--check` сам по себе не fail'ит
    // на warnings; `--strict` поверх него — fail. CI выбирает policy.
    for w in &tree.warnings {
        issues.push(CheckIssue {
            rule: w.rule.clone(),
            item_id: w.item_id.clone(),
            message: w.message.clone(),
            severity: "warning",
        });
    }

    // Plan 71 / D127: `--strict` эскалирует warnings до errors для CI gate'а.
    // Без `--strict` только true-error severity блокирует exit 1.
    let has_errors = issues
        .iter()
        .any(|i| i.severity == "error" || (strict && i.severity == "warning"));

    if format == "json" {
        // Plan 45 Ф.24.4: structured JSON output for CI.
        let mut by_rule: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for i in &issues {
            *by_rule.entry(i.rule.clone()).or_insert(0) += 1;
        }
        let by_rule_str = by_rule
            .iter()
            .map(|(k, v)| format!("    {:?}: {}", k, v))
            .collect::<Vec<_>>()
            .join(",\n");
        let issues_str = issues
            .iter()
            .map(|i| format!(
                "    {{\"rule\": {:?}, \"item_id\": {:?}, \"message\": {:?}, \"severity\": {:?}}}",
                i.rule, i.item_id, i.message, i.severity
            ))
            .collect::<Vec<_>>()
            .join(",\n");
        println!("{{\n  \"summary\": {{\n    \"count\": {},\n    \"by_rule\": {{\n{}\n    }}\n  }},\n  \"issues\": [\n{}\n  ]\n}}",
            issues.len(), by_rule_str, issues_str);
    } else {
        if issues.is_empty() {
            println!("doc-check: ok ({} item(s), {} link(s))",
                tree.modules.iter().map(|m| m.items.len()).sum::<usize>(),
                tree.links.len());
            return Ok(());
        }
        for i in &issues {
            eprintln!("doc-check: [{}] {}: {}", i.rule, i.item_id, i.message);
        }
        eprintln!("\ndoc-check: {} issue(s)", issues.len());
    }

    if has_errors {
        std::process::exit(1);
    }
    Ok(())
}

/// Plan 45 Ф.25.4 + Ф.28.2 — `nova doc --mutate-contracts [--real-exec]` mutation testing.
fn cmd_doc_mutate_contracts(
    tree: &nova_codegen::doc::DocTree,
    format: &str,
    source: Option<&str>,
) -> Result<()> {
    let report = match source {
        Some(src) => nova_codegen::doc::mutation::run_mutation_analysis_executed(tree, src),
        None => nova_codegen::doc::mutation::run_mutation_analysis(tree),
    };
    print_mutation_report(&report, format)
}

/// Plan 45 Ф.32.1 + Ф.32.2 — query doc output via DSL.
///
/// Accepts both:
/// - `.nv` source: re-parses + builds DocTree + queries (slower, fresh data).
/// - `.json` file: parses pre-generated `nova doc --format json` output
///   via custom JSON parser, executes query на parsed items array (fast,
///   no Nova compilation needed).
fn cmd_doc_query(path: &Path, query_str: &str) -> Result<()> {
    let q = nova_codegen::doc::query::parse_query(query_str)
        .map_err(|e| anyhow!("query parse error: {:#}", e))?;

    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext == "nv" {
        let src = read_file(path)?;
        let path_str = path.to_string_lossy();
        let mut module = nova_codegen::parser::parse(&src)
            .map_err(|d| anyhow!("{}", d.render(&src, &path_str)))?;
        let _ = nova_codegen::types::check_module(&module);
        nova_codegen::types::infer_effects(&mut module);
        let tree = nova_codegen::doc::build(&module);
        let results = nova_codegen::doc::query::execute(&tree, &q);
        print!("{}", nova_codegen::doc::query::render_results_json(&results));
        Ok(())
    } else if ext == "json" {
        // Plan 45 Ф.32.2: parse pre-generated JSON, query directly on items array.
        let content = read_file(path)?;
        let json = nova_codegen::doc::json_parse::parse(&content)
            .map_err(|e| anyhow!("JSON parse error in {}: {:#}", path.display(), e))?;
        let results = nova_codegen::doc::query::execute_json(&json, &q);
        print!("{}", nova_codegen::doc::query::render_results_json(&results));
        Ok(())
    } else {
        bail!("unknown file extension `{}` — expected .nv or .json", ext);
    }
}

/// Plan 45 Ф.33.3 — load nova.toml [doc] config, apply to env, merge с CLI args.
///
/// Returns (effective_strict, effective_coverage_threshold). CLI values take
/// priority когда explicitly set; config fills defaults.
///
/// Lookup: walk up от CWD до root looking for `nova.toml`. If found, parse.
/// If not found OR parse fails, use defaults (no error — config optional).
fn apply_doc_config(cli_strict: bool, cli_coverage_threshold: Option<u32>) -> (bool, Option<u32>) {
    let cfg = match load_nova_toml_doc_config() {
        Some(c) => c,
        None => return (cli_strict, cli_coverage_threshold),
    };
    // Apply env vars (для downstream readers).
    cfg.apply_env();
    // CLI overrides config: если CLI flag set — use it, иначе config value.
    let strict = cli_strict || cfg.strict;
    let coverage_threshold = cli_coverage_threshold.or(cfg.coverage_threshold);
    (strict, coverage_threshold)
}

fn load_nova_toml_doc_config() -> Option<nova_codegen::doc::config::DocConfig> {
    let mut dir = std::env::current_dir().ok()?;
    for _ in 0..16 { // safety: max 16 parent walks
        let candidate = dir.join("nova.toml");
        if candidate.is_file() {
            if let Ok(content) = std::fs::read_to_string(&candidate) {
                if let Ok(cfg) = nova_codegen::doc::config::DocConfig::from_toml_str(&content) {
                    return Some(cfg);
                }
            }
            // Found but parse failed — bail (don't keep walking).
            return None;
        }
        if !dir.pop() { break; }
    }
    None
}

/// Plan 45 Ф.32.3 + Ф.34.1 — `nova doc-mcp <file>` MCP server.
/// Default — stdio JSON-RPC loop. With `--port N` — HTTP server on 127.0.0.1:N.
fn cmd_doc_mcp(path: &Path, port: Option<u16>) -> Result<()> {
    // Load tree JSON: .nv → build + render_json, .json → read directly.
    let tree_json_str = match path.extension().and_then(|e| e.to_str()) {
        Some("nv") => {
            let src = read_file(path)?;
            let path_str = path.to_string_lossy();
            let mut module = nova_codegen::parser::parse(&src)
                .map_err(|d| anyhow!("{}", d.render(&src, &path_str)))?;
            let _ = nova_codegen::types::check_module(&module);
            nova_codegen::types::infer_effects(&mut module);
            let tree = nova_codegen::doc::build(&module);
            nova_codegen::doc::render_json_with_source(&tree, &src)
        }
        Some("json") => read_file(path)?,
        Some(other) => bail!("unknown file extension `.{}` — expected .nv or .json", other),
        None => bail!("file has no extension — expected .nv or .json"),
    };
    let tree_json = nova_codegen::doc::json_parse::parse(&tree_json_str)
        .map_err(|e| anyhow!("JSON parse: {:#}", e))?;
    eprintln!("nova doc-mcp: loaded doc tree from {}", path.display());
    match port {
        Some(p) => {
            // Plan 45 Ф.34.1: HTTP server mode.
            nova_codegen::doc::mcp::run_http_server(&tree_json, p)?;
        }
        None => {
            // Default: stdio JSON-RPC loop.
            eprintln!("nova doc-mcp: ready (read JSON-RPC on stdin)");
            let stdin = std::io::stdin();
            let stdout = std::io::stdout();
            nova_codegen::doc::mcp::run_mcp_loop(&tree_json, stdin.lock(), stdout.lock())?;
        }
    }
    Ok(())
}

/// Plan 45 Ф.31.4 — write multi-page HTML output to directory.
/// Creates directory if not exists. Writes each `(filename, html)` pair.
fn write_html_multipage(tree: &nova_codegen::doc::DocTree, out_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(out_dir)?;
    let pages = nova_codegen::doc::render_html_multipage(tree);
    let mut count = 0;
    for (filename, content) in &pages {
        let target = out_dir.join(filename);
        std::fs::write(&target, content)?;
        count += 1;
    }
    eprintln!("nova doc --format html --output-dir: wrote {} file(s) to {}",
        count, out_dir.display());
    Ok(())
}

/// Plan 45 Ф.29.4 — shared mutation report printer (single-file + workspace).
fn print_mutation_report(
    report: &nova_codegen::doc::mutation::MutationReport,
    format: &str,
) -> Result<()> {
    if format == "json" {
        let mutants_str = report.mutants.iter()
            .map(|m| format!(
                "    {{\"item_id\": {:?}, \"contract_kind\": {:?}, \"operator\": {:?}, \"original_expr\": {:?}, \"mutated_expr\": {:?}, \"outcome\": {:?}}}",
                m.item_id, m.contract_kind, m.operator, m.original_expr, m.mutated_expr, m.outcome.as_str()
            ))
            .collect::<Vec<_>>()
            .join(",\n");
        println!("{{\n  \"summary\": {{\n    \"total\": {},\n    \"killed\": {},\n    \"survived\": {}\n  }},\n  \"mutants\": [\n{}\n  ]\n}}",
            report.total, report.killed, report.survived, mutants_str);
    } else {
        println!("doc-mutate: {} mutant(s) — killed {}, survived {}",
            report.total, report.killed, report.survived);
        if report.total == 0 {
            println!("  (no functions with contracts found — nothing to mutate)");
            return Ok(());
        }
        for m in &report.mutants {
            let symbol = match m.outcome {
                nova_codegen::doc::mutation::MutantOutcome::Killed => "[killed]",
                nova_codegen::doc::mutation::MutantOutcome::Survived => "[SURVIVED]",
                nova_codegen::doc::mutation::MutantOutcome::NoTests => "[no-tests]",
            };
            println!("  {} {}: {} `{}` → `{}` ({})",
                symbol, m.item_id, m.contract_kind, m.original_expr, m.mutated_expr, m.operator);
        }
        if report.survived > 0 {
            eprintln!("\n  {} mutant(s) survived — contracts may be under-tested",
                report.survived);
        }
    }
    if report.survived > 0 {
        std::process::exit(1);
    }
    Ok(())
}

/// Helper: print doc-test summary + exit 1 on failures.
fn print_doc_test_summary(summary: nova_codegen::doc::test_runner::DocTestSummary) -> Result<()> {
    let total = summary.results.len();
    let passed = summary.passed();
    let failed = summary.failed();
    let skipped = summary.skipped();
    for r in &summary.results {
        match &r.outcome {
            nova_codegen::doc::test_runner::DocTestOutcome::Passed => println!("ok   {}", r.id),
            nova_codegen::doc::test_runner::DocTestOutcome::Failed(msg) => println!("FAIL {} — {}", r.id, msg),
            nova_codegen::doc::test_runner::DocTestOutcome::Skipped(reason) => println!("skip {} ({})", r.id, reason),
        }
    }
    println!("\ndoc-tests: {} passed, {} failed, {} skipped (total {})", passed, failed, skipped, total);
    if !summary.all_passed() {
        std::process::exit(1);
    }
    Ok(())
}

/// Plan 45 Ф.21.6 / D105: doc-coverage метрика. Считает items
/// (всего/задокументированных) и links (всего/broken). Output на
/// stdout, exit code = процент-непокрытых (0 если 100% покрыто).
///
/// Plan 45 Ф.33.2: optional `threshold` — если задан и actual coverage %
/// < threshold, exit 1 (CI gate). 0 если threshold None или satisfied.
fn cmd_doc_coverage(tree: &nova_codegen::doc::DocTree, threshold: Option<u32>) -> Result<()> {
    use std::collections::BTreeMap;
    let mut total: BTreeMap<&str, usize> = BTreeMap::new();
    let mut documented: BTreeMap<&str, usize> = BTreeMap::new();
    let mut with_examples: BTreeMap<&str, usize> = BTreeMap::new();
    for m in &tree.modules {
        for it in &m.items {
            let kind: &str = match &it.kind {
                nova_codegen::doc::ItemKind::Fn(_) => "fn",
                nova_codegen::doc::ItemKind::Type(_) => "type",
                nova_codegen::doc::ItemKind::Const { .. } => "const",
                nova_codegen::doc::ItemKind::Effect { .. } => "effect",
                nova_codegen::doc::ItemKind::Protocol { .. } => "protocol",
                nova_codegen::doc::ItemKind::ReExport { .. } => "reexport",
            };
            *total.entry(kind).or_insert(0) += 1;
            if it.summary.is_some() {
                *documented.entry(kind).or_insert(0) += 1;
            }
            // Plan 45 Ф.23.19: track items with Examples section or doc-tests.
            let has_examples = it.sections.contains_key("examples")
                || tree.doc_tests.iter().any(|t| t.from_id.as_deref() == Some(&it.id));
            if has_examples {
                *with_examples.entry(kind).or_insert(0) += 1;
            }
        }
    }
    let total_items: usize = total.values().sum();
    let documented_items: usize = documented.values().sum();
    let total_with_examples: usize = with_examples.values().sum();
    let total_links = tree.links.len();
    let broken_links = tree.links.iter().filter(|l| l.target_id.is_none()).count();

    println!("doc-coverage:");
    println!("  items: {}/{} documented ({:.1}%)",
        documented_items, total_items,
        if total_items == 0 { 100.0 } else { 100.0 * documented_items as f64 / total_items as f64 });
    println!("  examples: {}/{} with examples ({:.1}%)",
        total_with_examples, total_items,
        if total_items == 0 { 100.0 } else { 100.0 * total_with_examples as f64 / total_items as f64 });
    for (kind, &total_n) in &total {
        let doc_n = documented.get(kind).copied().unwrap_or(0);
        let ex_n = with_examples.get(kind).copied().unwrap_or(0);
        println!("    {}: {}/{} documented, {}/{} with examples", kind, doc_n, total_n, ex_n, total_n);
    }
    println!("  links: {}/{} resolved ({} broken)",
        total_links - broken_links, total_links, broken_links);
    // Plan 45 Ф.33.2: CI gate.
    if let Some(min) = threshold {
        let pct = if total_items == 0 { 100.0 } else {
            100.0 * documented_items as f64 / total_items as f64
        };
        if (pct as u32) < min {
            eprintln!("\nERROR: documentation coverage {:.1}% < threshold {}%",
                pct, min);
            std::process::exit(1);
        }
        println!("\nOK: documentation coverage {:.1}% >= threshold {}%", pct, min);
    }
    Ok(())
}

/// Plan 45 Ф.15: watch mode — re-render при изменении `path` (mtime
/// poll каждые 500ms). Без `notify` dep'ы для minimal footprint.
/// Ctrl-C завершает loop.
fn cmd_doc_watch(
    path: &Path,
    format: &str,
    include_private: bool,
    run_doc_tests: bool,
    check: bool,
    coverage: bool,
    strict: bool,
) -> Result<()> {
    // Plan 45 Ф.34.2: use WatchCache для incremental parse.
    let mut cache = nova_codegen::doc::watch_cache::WatchCache::new();
    let mut last_mtime: Option<std::time::SystemTime> = None;
    eprintln!("nova doc --watch: monitoring {} (Ctrl-C to exit)", path.display());
    loop {
        let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if mtime != last_mtime {
            last_mtime = mtime;
            // План 252 Ф.2: watch — не один прогон, а много. Снимок дерева
            // пересобирается на каждой итерации, иначе `--watch` показывал бы
            // содержимое, снятое при запуске.
            nova_codegen::source_index::reset();
            // Очистка экрана + cursor home (ANSI). Сохраняем scrollback.
            eprint!("\x1b[2J\x1b[H");
            eprintln!(
                "─── nova doc --watch ({}) ───",
                chrono_like_now()
            );
            // Plan 45 Ф.34.2: parse через cache (re-uses unchanged AST).
            match cache.parse_with_cache(path) {
                Ok((module_arc, src, outcome)) => {
                    let tag = match outcome {
                        nova_codegen::doc::watch_cache::CacheOutcome::Miss => "parsed",
                        nova_codegen::doc::watch_cache::CacheOutcome::Hit => "cached",
                        nova_codegen::doc::watch_cache::CacheOutcome::Stale => "re-parsed",
                    };
                    eprintln!("({})", tag);
                    let mut tree = nova_codegen::doc::build(&*module_arc);
                    nova_codegen::doc::populate_handler_matrix(&mut tree, &src);
                    tree.source_root = path.parent().map(|d| {
                        let s = d.display().to_string();
                        if s.is_empty() { ".".to_string() } else { s.replace('\\', "/") }
                    });
                    if !include_private {
                        nova_codegen::doc::strip_private(&mut tree);
                    }
                    if coverage {
                        let _ = cmd_doc_coverage(&tree, None);
                    } else if check {
                        let lint_config = build_lint_config_for(path);
                        let _ = cmd_doc_check(&tree, format, &lint_config, strict);
                    } else if run_doc_tests {
                        let summary = nova_codegen::doc::test_runner::run_doc_tests_with_context(&tree.doc_tests, Some(&src), Some(path));
                        let _ = print_doc_test_summary(summary);
                    } else {
                        let out = match format {
                            "markdown" | "md" => nova_codegen::doc::render_markdown_with_source(&tree, &src),
                            "json" => nova_codegen::doc::render_json_with_source(&tree, &src),
                            "html" => nova_codegen::doc::render_html(&tree),
                            other => { eprintln!("unknown --format `{}`", other); continue; }
                        };
                        print!("{}", out);
                    }
                }
                Err(e) => eprintln!("error: {:#}", e),
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// MVP timestamp для watch-header'а. Без chrono dep'ы — простая
/// HH:MM:SS из SystemTime (UTC).
fn chrono_like_now() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let rem = now % 86_400;
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;
    format!("{:02}:{:02}:{:02} UTC", h, m, s)
}

// ── Plan 45 Ф.24.10: semver diff ─────────────────────────────────────────────

/// Severity of a doc API change.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum DiffSeverity {
    Patch,  // docs-only: summary/description changed, signature same
    Minor,  // added public item or new export
    Major,  // removed item, changed signature, changed kind
}

impl DiffSeverity {
    fn label(&self) -> &'static str {
        match self {
            DiffSeverity::Patch => "patch",
            DiffSeverity::Minor => "minor",
            DiffSeverity::Major => "major",
        }
    }
    /// CLI exit code per severity level.
    /// 0 = no changes, 1 = major, 2 = minor, 3 = patch.
    fn exit_code(max: Option<DiffSeverity>) -> u8 {
        match max {
            None => 0,
            Some(DiffSeverity::Major) => 1,
            Some(DiffSeverity::Minor) => 2,
            Some(DiffSeverity::Patch) => 3,
        }
    }
}

struct DiffChange {
    severity: DiffSeverity,
    item_id: String,
    description: String,
}

/// Plan 45 Ф.24.10: structural diff of two `nova doc --format json` outputs.
/// Compares items by stable ID, classifies changes, exits with severity code.
fn cmd_doc_diff(old_path: &Path, new_path: &Path) -> Result<()> {
    let old_src = std::fs::read_to_string(old_path)
        .map_err(|e| anyhow!("cannot read {}: {:#}", old_path.display(), e))?;
    let new_src = std::fs::read_to_string(new_path)
        .map_err(|e| anyhow!("cannot read {}: {:#}", new_path.display(), e))?;

    let old_json: serde_json::Value = serde_json::from_str(&old_src)
        .map_err(|e| anyhow!("{}: invalid JSON: {:#}", old_path.display(), e))?;
    let new_json: serde_json::Value = serde_json::from_str(&new_src)
        .map_err(|e| anyhow!("{}: invalid JSON: {:#}", new_path.display(), e))?;

    // Build id → item maps from "items" array.
    let old_items = collect_items_by_id(&old_json);
    let new_items = collect_items_by_id(&new_json);

    let mut changes: Vec<DiffChange> = Vec::new();

    // 1. Removed items (major).
    for (id, old_item) in &old_items {
        if is_public(old_item) && !new_items.contains_key(id.as_str()) {
            changes.push(DiffChange {
                severity: DiffSeverity::Major,
                item_id: id.clone(),
                description: "removed public item".to_string(),
            });
        }
    }

    // 2. Added items (minor).
    for (id, new_item) in &new_items {
        if is_public(new_item) && !old_items.contains_key(id.as_str()) {
            changes.push(DiffChange {
                severity: DiffSeverity::Minor,
                item_id: id.clone(),
                description: "added public item".to_string(),
            });
        }
    }

    // 3. Changed items.
    for (id, old_item) in &old_items {
        if let Some(new_item) = new_items.get(id.as_str()) {
            if !is_public(old_item) && !is_public(new_item) {
                continue; // private → private, skip
            }
            // visibility change: private→public (minor) or public→private (major)
            if is_public(old_item) != is_public(new_item) {
                let sev = if is_public(old_item) {
                    DiffSeverity::Major // was public, now private → breaking
                } else {
                    DiffSeverity::Minor // was private, now public → additive
                };
                changes.push(DiffChange {
                    severity: sev,
                    item_id: id.clone(),
                    description: if is_public(old_item) {
                        "item became private (was public)".to_string()
                    } else {
                        "item became public (was private)".to_string()
                    },
                });
                continue;
            }
            // kind change → major
            let old_kind = old_item.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let new_kind = new_item.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            if old_kind != new_kind {
                changes.push(DiffChange {
                    severity: DiffSeverity::Major,
                    item_id: id.clone(),
                    description: format!("kind changed {} → {}", old_kind, new_kind),
                });
                continue;
            }
            // signature change → major (compare signature sub-object as JSON)
            let old_sig = old_item.get("signature");
            let new_sig = new_item.get("signature");
            if signature_changed(old_sig, new_sig) {
                changes.push(DiffChange {
                    severity: DiffSeverity::Major,
                    item_id: id.clone(),
                    description: "signature changed".to_string(),
                });
                continue;
            }
            // docs-only change → patch
            let old_summary = old_item.get("summary").and_then(|v| v.as_str()).unwrap_or("");
            let new_summary = new_item.get("summary").and_then(|v| v.as_str()).unwrap_or("");
            let old_desc = old_item.get("description").and_then(|v| v.as_str()).unwrap_or("");
            let new_desc = new_item.get("description").and_then(|v| v.as_str()).unwrap_or("");
            if old_summary != new_summary || old_desc != new_desc {
                changes.push(DiffChange {
                    severity: DiffSeverity::Patch,
                    item_id: id.clone(),
                    description: "documentation changed".to_string(),
                });
            }
        }
    }

    // Sort: major first, then minor, then patch; within each — by id.
    changes.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.item_id.cmp(&b.item_id)));

    let max_severity = changes.iter().map(|c| c.severity).max();

    // Output.
    if changes.is_empty() {
        println!("doc-diff: no changes between {} and {}", old_path.display(), new_path.display());
    } else {
        println!("doc-diff: {} change(s) [{} max severity]",
            changes.len(),
            max_severity.map(|s| s.label()).unwrap_or("none"));
        for c in &changes {
            println!("  [{}] {}: {}", c.severity.label(), c.item_id, c.description);
        }
    }

    let code = DiffSeverity::exit_code(max_severity);
    if code != 0 {
        std::process::exit(code as i32);
    }
    Ok(())
}

/// Build a map of item_id → &Value from `items` array in a doc JSON output.
fn collect_items_by_id(doc: &serde_json::Value) -> std::collections::BTreeMap<String, &serde_json::Value> {
    let mut map = std::collections::BTreeMap::new();
    if let Some(arr) = doc.get("items").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                map.insert(id.to_string(), item);
            }
        }
    }
    map
}

fn is_public(item: &serde_json::Value) -> bool {
    item.get("visibility").and_then(|v| v.as_str()) == Some("export")
}

/// Signature comparison: compare params array + return_type + effects.
/// Ignores line/column source info and verify_status (runtime result, not API).
fn signature_changed(old_sig: Option<&serde_json::Value>, new_sig: Option<&serde_json::Value>) -> bool {
    match (old_sig, new_sig) {
        (None, None) => false,
        (Some(_), None) | (None, Some(_)) => true,
        (Some(o), Some(n)) => {
            // Compare structural fields relevant to API compat.
            let fields = ["params", "return_type", "effects", "receiver"];
            for f in fields {
                if o.get(f) != n.get(f) {
                    return true;
                }
            }
            false
        }
    }
}

/// Embedded JSON Schema (D107) — пока минимальная заглушка с
/// корректным `format_version` дискриминатором. Полная схема —
/// Plan 45 Ф.9 (schema.rs); этот placeholder уже валидный JSON Schema
/// 2020-12, описывающий обязательный `format_version: u32` (1) и
/// высокоуровневый shape.
fn nova_doc_embedded_schema() -> &'static str {
    nova_codegen::doc::schema::schema_v1()
}

/// Plan 03.1 Ф.5: каталог Nova-пакета, в котором запущена команда —
/// ближайший вверх от cwd `nova.toml`. `None` — не внутри пакета.
fn package_dir_from_cwd() -> Option<PathBuf> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        if dir.join("nova.toml").is_file() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// Plan 03.1 Ф.5: вставить запись `name = <value>` в секцию
/// `[dependencies]` текста `nova.toml`. Если секции нет — создаётся в
/// конце файла. Дубль имени → ошибка.
fn insert_dependency(text: &str, name: &str, value: &str) -> Result<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut dep_header: Option<usize> = None;
    let mut in_deps = false;
    for (i, raw) in lines.iter().enumerate() {
        let t = raw.trim();
        if t.starts_with('[') {
            in_deps = t == "[dependencies]";
            if in_deps {
                dep_header = Some(i);
            }
            continue;
        }
        if in_deps {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim() == name {
                    return Err(usage_err(format!(
                        "dependency `{}` is already declared in [dependencies] -- \
                         edit nova.toml by hand, or use `nova update`",
                        name,
                    )));
                }
            }
        }
    }
    let new_line = format!("{} = {}", name, value);
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    match dep_header {
        Some(idx) => out.insert(idx + 1, new_line),
        None => {
            if out.last().map(|l| !l.is_empty()).unwrap_or(false) {
                out.push(String::new());
            }
            out.push("[dependencies]".to_string());
            out.push(new_line);
        }
    }
    let mut result = out.join("\n");
    result.push('\n');
    Ok(result)
}

/// Plan 03.1 Ф.5: `nova add` — добавить зависимость в `nova.toml`
/// текущего пакета и обновить `nova.lock.toml`.
fn cmd_add(
    name: &str,
    path: Option<&str>,
    git: Option<&str>,
    tag: Option<&str>,
    branch: Option<&str>,
    rev: Option<&str>,
    version: Option<&str>,
    allow_external_path: bool,
) -> Result<()> {
    let pkg_dir = package_dir_from_cwd().ok_or_else(|| {
        usage_err("`nova add` runs inside a Nova package (no nova.toml here)")
    })?;
    let toml_path = pkg_dir.join("nova.toml");
    // Только пакет (с `[package]`), не голый workspace-манифест.
    if nova_codegen::manifest::parse_manifest(&toml_path, &pkg_dir).is_none() {
        return Err(usage_err(format!(
            "{} has no [package] section -- `nova add` edits a package, \
             not a workspace",
            toml_path.display(),
        )));
    }

    let value = match (path, git) {
        (Some(p), None) => {
            // Plan 204 дофикс №2 (owner correction №3): a `--path` target
            // that escapes the current git repo isn't clone-safe (`git
            // clone` won't bring it along) — refuse to silently write a
            // bare `path` into [dependencies] unless explicitly allowed.
            // In-repo paths (workspace members, nested test packages) are
            // unaffected — same rule as `W_DEP_PATH_NO_RELEASE` scoping.
            let cwd = std::env::current_dir().unwrap_or_else(|_| pkg_dir.clone());
            let target_dir = cwd.join(p);
            let same_repo = match (
                nova_codegen::manifest::git_repo_root(&pkg_dir),
                nova_codegen::manifest::git_repo_root(&target_dir),
            ) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            };
            if !same_repo && !allow_external_path {
                return Err(usage_err(format!(
                    "--path `{}` leaves the current git repository \
                     -- not clone-safe (`git clone` will NOT bring `{}`)\n  \
                     hint: the release form is `nova add {} --git <URL> --version <x.y>`, \
                     and `path` is a dev override in `nova.override.toml` (not committed):\n    \
                     [replace]\n    {} = {{ path = \"{}\" }}\n  \
                     to write a bare external path into [dependencies] anyway \
                     (not recommended) -- repeat with --allow-external-path",
                    p, target_dir.display(), name, name, p,
                )));
            }
            format!("{{ path = \"{}\" }}", p)
        }
        (None, Some(url)) => {
            let pin = match (tag, branch, rev, version) {
                (Some(t), _, _, _) => format!(", tag = \"{}\"", t),
                (_, Some(b), _, _) => format!(", branch = \"{}\"", b),
                (_, _, Some(r), _) => format!(", rev = \"{}\"", r),
                (_, _, _, Some(v)) => format!(", version = \"{}\"", v),
                _ => String::new(),
            };
            format!("{{ git = \"{}\"{} }}", url, pin)
        }
        (None, None) => {
            return Err(usage_err(
                "name the dependency source: --path <DIR> or --git <URL>",
            ))
        }
        (Some(_), Some(_)) => unreachable!("clap conflicts_with path/git"),
    };

    let text = read_file(&toml_path)?;
    let updated = insert_dependency(&text, name, &value)?;
    std::fs::write(&toml_path, &updated)
        .map_err(|e| anyhow!("writing {}: {:#}", toml_path.display(), e))?;
    println!(
        "{} `{}` → {}",
        green("added:"),
        name,
        toml_path.display(),
    );

    // Обновить nova.lock.toml (материализует git-зависимость, фиксирует commit).
    nova_codegen::lockfile::sync(&pkg_dir)
        .map_err(|e| anyhow!("nova.lock.toml was not updated: {:#}", e))?;
    println!("{} nova.lock.toml updated", green("locked:"));
    Ok(())
}

/// Plan 03.1 Ф.5: `nova update` — пере-резолвить git-пины и обновить
/// `nova.lock.toml`.
fn cmd_update(name: Option<&str>, precise: Option<&str>) -> Result<()> {
    let pkg_dir = package_dir_from_cwd().ok_or_else(|| {
        usage_err("`nova update` runs inside a Nova package (no nova.toml here)")
    })?;
    let toml_path = pkg_dir.join("nova.toml");
    let manifest = nova_codegen::manifest::parse_manifest(&toml_path, &pkg_dir)
        .ok_or_else(|| {
            usage_err(format!(
                "{} has no [package] section",
                toml_path.display(),
            ))
        })?;

    // `--precise NAME@VERSION` — зафиксировать точную версию git-deps.
    if let Some(spec) = precise {
        let (pname, vstr) = spec.rsplit_once('@').ok_or_else(|| {
            usage_err(format!(
                "--precise: expected the form NAME@VERSION, got `{}`",
                spec,
            ))
        })?;
        let version = nova_codegen::semver::Version::parse(vstr)
            .map_err(|e| usage_err(format!("--precise: {:#}", e)))?;
        let dep = manifest
            .dependencies
            .iter()
            .find(|d| d.name == pname)
            .ok_or_else(|| {
                usage_err(format!(
                    "dependency `{}` is not declared in [dependencies]",
                    pname,
                ))
            })?;
        let url = match &dep.source {
            nova_codegen::manifest::DepSource::Git { url, .. } => url.clone(),
            _ => {
                return Err(usage_err(format!(
                    "--precise applies only to a git dependency (`{}` is not one)",
                    pname,
                )))
            }
        };
        nova_codegen::lockfile::update_precise(&pkg_dir, pname, &url, &version)
            .map_err(|e| anyhow!("updating dependencies: {:#}", e))?;
        println!(
            "{} `{}` pinned to version {}",
            green("updated:"),
            pname,
            version,
        );
        return Ok(());
    }

    // Если указано имя — проверить, что это объявленная git-зависимость.
    if let Some(n) = name {
        match manifest.dependencies.iter().find(|d| d.name == n) {
            None => {
                return Err(usage_err(format!(
                    "dependency `{}` is not declared in [dependencies]",
                    n,
                )))
            }
            Some(d) => {
                if !matches!(d.source, nova_codegen::manifest::DepSource::Git { .. }) {
                    return Err(usage_err(format!(
                        "dependency `{}` is not a git one -- path dependencies have no \
                         pin, so there is nothing to update",
                        n,
                    )));
                }
            }
        }
    }
    let graph = nova_codegen::lockfile::update(&pkg_dir, name)
        .map_err(|e| anyhow!("updating dependencies: {:#}", e))?;
    match name {
        Some(n) => println!("{} git pin `{}` re-resolved", green("updated:"), n),
        None => println!(
            "{} git pins re-resolved ({} dependencies in the graph)",
            green("updated:"),
            graph.len(),
        ),
    }
    Ok(())
}

/// Plan 03.4: резолвит цель `nova info` (путь либо имя зависимости) в
/// effect-surface публичного API + имя пакета.
fn info_surface(
    target: &str,
) -> Result<(nova_codegen::effect_surface::EffectSurface, String)> {
    // --- резолв цели в каталог/файл пакета ---------------------------
    let path = Path::new(target);
    let (pkg_root, default_name): (PathBuf, String) = if path.exists() {
        let p = path
            .canonicalize()
            .map_err(|e| usage_err(format!("{}: {:#}", target, e)))?;
        let name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(target)
            .to_string();
        (p, name)
    } else {
        // Не путь → имя зависимости текущего пакета.
        let pkg_dir = package_dir_from_cwd().ok_or_else(|| {
            usage_err(format!(
                "`{}` is neither a path nor inside a Nova package (no nova.toml to \
                 look the dependency up in)",
                target,
            ))
        })?;
        let manifest = nova_codegen::manifest::parse_manifest(
            &pkg_dir.join("nova.toml"),
            &pkg_dir,
        )
        .ok_or_else(|| usage_err("nova.toml has no [package] section"))?;
        let dep = manifest
            .dependencies
            .iter()
            .find(|d| d.name == target)
            .ok_or_else(|| {
                usage_err(format!(
                    "`{}` is neither a path nor a declared dependency",
                    target,
                ))
            })?;
        let dir = match &dep.source {
            nova_codegen::manifest::DepSource::Path(rel) => pkg_dir.join(rel),
            nova_codegen::manifest::DepSource::Git { url, pin } => {
                nova_codegen::git_cache::resolve_git_dep(url, pin, None)
                    .map_err(|e| anyhow!("git dependency `{}`: {:#}", target, e))?
                    .checkout
            }
            _ => {
                return Err(usage_err(format!(
                    "dependency `{}` is a registry version; `nova info` for the \
                     registry arrives with Plan 03.3",
                    target,
                )))
            }
        };
        (dir, target.to_string())
    };

    // --- собрать .nv-файлы пакета ------------------------------------
    let mut files: Vec<PathBuf> = Vec::new();
    if pkg_root.is_file() {
        files.push(pkg_root.clone());
    } else {
        walk_nv_files(&pkg_root, &mut files)?;
    }
    if files.is_empty() {
        bail!("no .nv files found in `{}`", pkg_root.display());
    }
    files.sort();

    // --- парс модулей -----------------------------------------------
    let mut modules: Vec<nova_codegen::ast::Module> = Vec::new();
    for f in &files {
        let src = read_file(f)?;
        let m = nova_codegen::parser::parse(&src)
            .map_err(|d| anyhow!("{}", d.render(&src, &f.to_string_lossy())))?;
        modules.push(m);
    }

    // --- effect-surface публичного API ------------------------------
    let mut tree = nova_codegen::doc::build_workspace(&modules);
    nova_codegen::doc::strip_private(&mut tree);
    let surface = nova_codegen::effect_surface::compute(&tree);

    // Имя пакета — из nova.toml, иначе имя цели.
    let pkg_name = if pkg_root.is_dir() {
        nova_codegen::manifest::parse_manifest(&pkg_root.join("nova.toml"), &pkg_root)
            .map(|m| m.package_name)
            .unwrap_or(default_name)
    } else {
        default_name
    };
    Ok((surface, pkg_name))
}

/// Plan 03.4 Ф.1/Ф.2: `nova info` — effect-surface пакета (и
/// effect-diff с `--diff`).
fn cmd_info(
    target: &str,
    format: &str,
    diff: Option<&str>,
    fail_on_new: bool,
) -> Result<()> {
    let (surface, pkg_name) = info_surface(target)?;

    // --- Ф.2: effect-diff с базовой целью ---------------------------
    if let Some(base_target) = diff {
        let (base, base_name) = info_surface(base_target)?;
        let d = nova_codegen::effect_surface::diff(&base, &surface);
        if format == "json" {
            let out = serde_json::json!({
                "package": pkg_name,
                "base": base_name,
                "added": d.added,
                "removed": d.removed,
            });
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else {
            println!(
                "{} {} (base: {})",
                bold("Effect-diff:"),
                pkg_name,
                base_name,
            );
            if d.is_empty() {
                println!("  no change -- the effect-surface is identical");
            } else {
                for e in &d.added {
                    println!("  {} {}  -- new effect", green("+"), e);
                }
                for e in &d.removed {
                    println!("  {} {}  -- removed", yellow("-"), e);
                }
            }
        }
        if fail_on_new && !d.added.is_empty() {
            return Err(anyhow!(
                "effect-diff: new effects appeared ({}) -- review required",
                d.added.join(", "),
            ));
        }
        return Ok(());
    }

    if format == "json" {
        let by_effect: serde_json::Map<String, serde_json::Value> = surface
            .by_effect
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::json!(v)))
            .collect();
        let out = serde_json::json!({
            "package": pkg_name,
            "public_fns": surface.total_public_fns,
            "effectful_fns": surface.effectful_fns,
            "effect_surface": surface.effects,
            "by_effect": by_effect,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    // human
    println!("{} {}", bold("Package:"), pkg_name);
    println!(
        "Public API: {} functions, {} with effects",
        surface.total_public_fns, surface.effectful_fns,
    );
    println!();
    if surface.is_pure() {
        println!(
            "{} ∅ -- public API with no effects (pure)",
            bold("Effect-surface:"),
        );
    } else {
        println!("{} {}", bold("Effect-surface:"), surface.effects.join(", "));
        let width = surface.effects.iter().map(|e| e.chars().count()).max().unwrap_or(0);
        for eff in &surface.effects {
            let fns = surface.by_effect.get(eff).cloned().unwrap_or_default();
            println!(
                "  {:<width$}  ← {}",
                eff,
                fns.join(", "),
                width = width,
            );
        }
    }
    Ok(())
}

// ── Plan 100.8 / D7: `nova consume-analyze` ──────────────────────────────

/// Count `let consume` bindings in a Block (top-level stmts only — V1 approximation).
/// Full recursive walk would require traversing Expr variants; for V1 the top-level
/// count gives a useful hygiene signal with minimal complexity.
fn count_consume_bindings_in_block(block: &nova_codegen::ast::Block) -> usize {
    block.stmts.iter().filter(|s| {
        matches!(s, nova_codegen::ast::Stmt::Let(ld) if ld.consume)
    }).count()
}

/// Count consume bindings across all top-level function blocks in a module.
fn module_consume_count(module: &nova_codegen::ast::Module) -> usize {
    let mut total = 0;
    for item in &module.items {
        if let nova_codegen::ast::Item::Fn(fd) = item {
            match &fd.body {
                nova_codegen::ast::FnBody::Block(b) => {
                    total += count_consume_bindings_in_block(b);
                }
                nova_codegen::ast::FnBody::Expr(_) | nova_codegen::ast::FnBody::External => {}
            }
        }
    }
    total
}

/// Parse a single .nv file and run type-check (includes check_consume).
/// Returns (module, diagnostics).
fn consume_analyze_parse(
    path: &Path,
) -> Result<(nova_codegen::ast::Module, Vec<nova_codegen::diag::Diagnostic>)> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| anyhow!("cannot read {}: {:#}", path.display(), e))?;
    let tokens = nova_codegen::lexer::lex(&src)
        .map_err(|d| anyhow!("{}", d.message))?;
    let mut parser = nova_codegen::parser::Parser::new(tokens);
    let module = parser.parse_module().map_err(|d| anyhow!("{}", d.message))?;
    let diags = match nova_codegen::types::check_module(&module) {
        Ok(_) => vec![],
        Err(errs) => errs,
    };
    Ok((module, diags))
}

fn cmd_consume_analyze(path: &Path, format: &str, fail_on_uncovered: bool) -> Result<()> {
    // Collect .nv files (file or directory).
    let files: Vec<PathBuf> = if path.is_file() {
        vec![path.to_path_buf()]
    } else if path.is_dir() {
        let mut fs = Vec::new();
        nova_codegen::test_runner::walk_nv(path, &mut fs)
            .map_err(|e| anyhow!("walk {}: {:#}", path.display(), e))?;
        fs.sort();
        fs
    } else {
        return Err(usage_err(format!("path not found: {}", path.display())));
    };

    // Per-file analysis results.
    struct FileReport {
        file: PathBuf,
        total: usize,
        uncovered: usize,
        uncovered_msgs: Vec<String>,
    }

    let mut reports: Vec<FileReport> = Vec::new();
    for file in &files {
        let (module, diags) = consume_analyze_parse(file)?;
        let total = module_consume_count(&module);
        let d133_errs: Vec<_> = diags
            .iter()
            .filter(|d| d.message.contains("D133"))
            .collect();
        let uncovered = d133_errs.len();
        let uncovered_msgs: Vec<String> = d133_errs
            .iter()
            .map(|d| d.message.clone())
            .collect();
        reports.push(FileReport { file: file.clone(), total, uncovered, uncovered_msgs });
    }

    let grand_total: usize = reports.iter().map(|r| r.total).sum();
    let grand_uncovered: usize = reports.iter().map(|r| r.uncovered).sum();
    let grand_covered = grand_total.saturating_sub(grand_uncovered);

    if format == "json" {
        let file_entries: Vec<serde_json::Value> = reports.iter().map(|r| {
            serde_json::json!({
                "file": r.file.display().to_string(),
                "consume_bindings": r.total,
                "covered": r.total.saturating_sub(r.uncovered),
                "uncovered": r.uncovered,
                "uncovered_diagnostics": r.uncovered_msgs,
            })
        }).collect();
        let out = serde_json::json!({
            "schema": "nova-consume-analyze/v1",
            "total_bindings": grand_total,
            "covered": grand_covered,
            "uncovered": grand_uncovered,
            "files": file_entries,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{}", bold("Coverage report (consume-analyze):"));
        println!();
        for r in &reports {
            let covered = r.total.saturating_sub(r.uncovered);
            let status = if r.uncovered == 0 { "✅" } else { "❌" };
            println!(
                "  {} {}: {} bindings; {} covered, {} NOT COVERED",
                status,
                r.file.display(),
                r.total,
                covered,
                r.uncovered,
            );
            for msg in &r.uncovered_msgs {
                println!("    ⚠  {}", msg);
            }
        }
        println!();
        println!(
            "  Summary: {} total bindings, {} covered, {} uncovered",
            grand_total, grand_covered, grand_uncovered,
        );
    }

    if fail_on_uncovered && grand_uncovered > 0 {
        return Err(anyhow!(
            "consume-analyze: {} uncovered consume binding(s) — CI gate failed",
            grand_uncovered,
        ));
    }
    Ok(())
}

/// Plan 144.0 / H4: `nova gc-effect-analyze <path> [--format text|json]`.
///
/// Compile-time introspection over the may-GC effect pre-pass. Collects every
/// non-external function across the module set (file or directory), runs the
/// whole-program `compute_may_gc_set`, and reports each function's key with its
/// classification (NoGC / MayGC) plus a summary. EMITS NOTHING into generated
/// C — purely diagnostic.
///
/// SOUNDNESS: the lattice default is MayGC (top); a function is reported NoGC
/// only when the pre-pass PROVED it (fully resolved + non-allocating static
/// call cone). At any doubt the verdict is MayGC.
fn cmd_gc_effect_analyze(path: &Path, format: &str) -> Result<()> {
    use nova_codegen::ast::{Item, Module};

    // Collect .nv files (file or directory) — identical to consume-analyze.
    let files: Vec<PathBuf> = if path.is_file() {
        vec![path.to_path_buf()]
    } else if path.is_dir() {
        let mut fs = Vec::new();
        nova_codegen::test_runner::walk_nv(path, &mut fs)
            .map_err(|e| anyhow!("walk {}: {:#}", path.display(), e))?;
        fs.sort();
        fs
    } else {
        return Err(usage_err(format!("path not found: {}", path.display())));
    };

    // Parse every file and KEEP the owned modules alive so the FnDecl
    // references we hand to `compute_may_gc_set` stay valid for the whole call.
    let mut modules: Vec<(PathBuf, Module)> = Vec::with_capacity(files.len());
    for file in &files {
        // Reuse the consume-analyze parse helper (parse + type-check); the
        // may-GC pass only consumes the parsed AST, diagnostics are ignored.
        let (module, _diags) = consume_analyze_parse(file)?;
        modules.push((file.clone(), module));
    }

    // Gather ALL non-external FnDecls across the whole module set — mirrors
    // how `emit_c` builds `all_fns` for the codegen pre-pass (top-level items
    // plus peer-file items). `compute_may_gc_set` skips externals internally.
    let mut all_fns: Vec<&nova_codegen::ast::FnDecl> = Vec::new();
    for (_file, module) in &modules {
        for item in &module.items {
            if let Item::Fn(f) = item {
                all_fns.push(f);
            }
        }
        for pf in &module.peer_files {
            for item in &pf.items_here {
                if let Item::Fn(f) = item {
                    all_fns.push(f);
                }
            }
        }
    }

    let set = nova_codegen::codegen::may_gc::compute_may_gc_set(all_fns.iter().copied());

    // Build the per-function classification report. Only non-external
    // functions are graph nodes; external (FFI) decls are not classified here
    // (their may-GC is unknown — callers of them are already MayGC).
    struct FnReport {
        key: String,
        no_gc: bool,
    }
    let mut fn_reports: Vec<FnReport> = Vec::new();
    for f in &all_fns {
        let is_external =
            f.is_external || matches!(f.body, nova_codegen::ast::FnBody::External);
        if is_external {
            continue;
        }
        let key = nova_codegen::codegen::may_gc::fn_key(f);
        let no_gc = set.is_no_gc(&key);
        fn_reports.push(FnReport { key, no_gc });
    }
    // Stable, deterministic ordering for reproducible output.
    fn_reports.sort_by(|a, b| a.key.cmp(&b.key));
    fn_reports.dedup_by(|a, b| a.key == b.key);

    let total = fn_reports.len();
    let no_gc_count = fn_reports.iter().filter(|r| r.no_gc).count();
    let may_gc_count = total - no_gc_count;

    if format == "json" {
        let fn_entries: Vec<serde_json::Value> = fn_reports
            .iter()
            .map(|r| {
                serde_json::json!({
                    "key": r.key,
                    "effect": if r.no_gc { "NoGC" } else { "MayGC" },
                    "no_gc": r.no_gc,
                })
            })
            .collect();
        let out = serde_json::json!({
            "schema": "nova-gc-effect-analyze/v1",
            "populated": set.populated(),
            "functions_analyzed": total,
            "no_gc": no_gc_count,
            "may_gc": may_gc_count,
            "functions": fn_entries,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{}", bold("may-GC effect report (gc-effect-analyze):"));
        println!();
        if !set.populated() {
            // Empty universe → conservatively EVERYONE is MayGC; nothing proven.
            println!("  (no functions analyzed — universe empty; all callers treated as MayGC)");
        }
        for r in &fn_reports {
            let (status, label) = if r.no_gc {
                ("✅", "NoGC ")
            } else {
                ("⚠ ", "MayGC")
            };
            println!("  {} {}  {}", status, label, r.key);
        }
        println!();
        println!(
            "  Summary: {} function(s) analyzed; {} NoGC, {} MayGC",
            total, no_gc_count, may_gc_count,
        );
    }

    Ok(())
}

/// Plan 144.1 / Ф.1: `nova gc-layout-analyze <path> [--format text|json]`.
///
/// Compile-time introspection over the per-type GC pointer-offset bitmap pass.
/// Builds the TypeDecl registry across the module set (via the same
/// `build_type_decl_registry` the const-eval / size_of pass uses), runs
/// `compute_gc_layout`, and reports each type's GC-pointer offsets (per-variant
/// for sum types). EMITS NOTHING into generated C and writes NO layout-id into
/// object headers — purely diagnostic.
///
/// LAYOUT ACCURACY: offsets are folded alongside the canonical
/// `type_size_or_align_resolved` field walk, sized per the emitted C
/// representation, so they match what codegen actually emits.
fn cmd_gc_layout_analyze(path: &Path, format: &str) -> Result<()> {
    use nova_codegen::ast::Module;
    use nova_codegen::const_fn_eval::build_type_decl_registry;
    use std::collections::HashMap;

    // Collect .nv files (file or directory) — identical to gc-effect-analyze.
    let files: Vec<PathBuf> = if path.is_file() {
        vec![path.to_path_buf()]
    } else if path.is_dir() {
        let mut fs = Vec::new();
        nova_codegen::test_runner::walk_nv(path, &mut fs)
            .map_err(|e| anyhow!("walk {}: {:#}", path.display(), e))?;
        fs.sort();
        fs
    } else {
        return Err(usage_err(format!("path not found: {}", path.display())));
    };

    // Parse every file and merge their TypeDecl registries into one universe.
    let mut type_decls: HashMap<String, nova_codegen::ast::TypeDecl> = HashMap::new();
    for file in &files {
        let (module, _diags): (Module, _) = consume_analyze_parse(file)?;
        for (name, td) in build_type_decl_registry(&module) {
            type_decls.entry(name).or_insert(td);
        }
    }

    let map = nova_codegen::codegen::gc_layout::compute_gc_layout(&type_decls);

    // Deterministic ordering for reproducible output.
    let mut names: Vec<&String> = map.iter().map(|(n, _)| n).collect();
    names.sort();

    let total = names.len();
    let mut total_ptr_slots = 0usize;
    let mut unresolved_count = 0usize;
    for n in &names {
        if let Some(info) = map.get(n) {
            if info.unresolved {
                unresolved_count += 1;
            }
            total_ptr_slots += info.pointer_offsets.len();
            for v in &info.variants {
                total_ptr_slots += v.pointer_offsets.len();
            }
        }
    }

    if format == "json" {
        let type_entries: Vec<serde_json::Value> = names
            .iter()
            .map(|n| {
                let info = map.get(n).unwrap();
                let variants: Vec<serde_json::Value> = info
                    .variants
                    .iter()
                    .map(|v| {
                        serde_json::json!({
                            "name": v.name,
                            "tag": v.tag,
                            "pointer_offsets": v.pointer_offsets,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "type": n,
                    "size": info.size,
                    "align": info.align,
                    "pointer_offsets": info.pointer_offsets,
                    "variants": variants,
                    "unresolved": info.unresolved,
                })
            })
            .collect();
        let out = serde_json::json!({
            "schema": "nova-gc-layout-analyze/v1",
            "populated": map.populated(),
            "types_analyzed": total,
            "pointer_slots": total_ptr_slots,
            "unresolved": unresolved_count,
            "types": type_entries,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{}", bold("GC pointer-offset bitmap report (gc-layout-analyze):"));
        println!();
        if !map.populated() {
            println!("  (no types analyzed — universe empty)");
        }
        for n in &names {
            let info = map.get(n).unwrap();
            let sz = info.size.map(|s| s.to_string()).unwrap_or_else(|| "?".into());
            let al = info.align.map(|a| a.to_string()).unwrap_or_else(|| "?".into());
            let flag = if info.unresolved { "  ⚠ unresolved (scan conservatively)" } else { "" };
            if info.variants.is_empty() {
                println!(
                    "  {}  size={} align={}  ptr_offsets={:?}{}",
                    n, sz, al, info.pointer_offsets, flag,
                );
            } else {
                println!("  {}  size={} align={}  (sum, per-variant){}", n, sz, al, flag);
                for v in &info.variants {
                    println!("      [{}] {}  ptr_offsets={:?}", v.tag, v.name, v.pointer_offsets);
                }
            }
        }
        println!();
        println!(
            "  Summary: {} type(s) analyzed; {} GC-pointer slot(s); {} unresolved",
            total, total_ptr_slots, unresolved_count,
        );
    }

    Ok(())
}

/// Plan 219: `nova daemon <start|stop|status|serve>`.
fn cmd_daemon(sub: DaemonCmd) -> Result<()> {
    let repo = find_repo_root()?;
    match sub {
        DaemonCmd::Start => daemon::cmd_start(&repo),
        DaemonCmd::Stop => daemon::cmd_stop(&repo),
        DaemonCmd::Status => daemon::cmd_status(&repo),
        DaemonCmd::Serve => daemon::run_server(repo),
    }
}

fn cmd_build(
    path: &Path,
    output: Option<&Path>,
    mode: &str,
    toolchain: &str,
    vcvars: Option<&Path>,
    clang: Option<&Path>,
    timeout_secs: u64,
    keep_artifacts: bool,
    mono_depth: Option<usize>,
    contracts: &str,
) -> Result<()> {
    // This crate is the COMPATIBILITY CLI (packaged as nova-compat.exe);
    // the production Windows driver is the separate nova-driver executable.
    // Task 092 (owner decision 2026-10-25): route builds through the Rust
    // backend. The inline Carina path in `carina_build` resolves the
    // workspace from the entry file and refuses entries outside the
    // compiler checkout (e.g. an external package in tests) — a
    // compatibility regression with no production-driver involvement.
    cmd_build_oracle(
        path,
        output,
        mode,
        toolchain,
        vcvars,
        clang,
        timeout_secs,
        keep_artifacts,
        mono_depth,
        contracts,
    )
}

fn cmd_build_oracle(
    path: &Path,
    output: Option<&Path>,
    mode: &str,
    toolchain: &str,
    vcvars: Option<&Path>,
    clang: Option<&Path>,
    timeout_secs: u64,
    keep_artifacts: bool,
    mono_depth: Option<usize>,
    contracts: &str,
) -> Result<()> {
    if timeout_secs == 0 {
        return Err(usage_err("--timeout must be >= 1 second"));
    }
    // Plan 194 A2.1 (замена Plan 140 Ф.2 / D24 amend): contract build-policy
    // режим. Legacy `off` убран — все три значения (`checked`/`optimized`/
    // `verified`) enforce'ят недоказанные контракты (debug И release); см.
    // `ContractsMode` doc.
    let contracts_mode = nova_codegen::ast::ContractsMode::parse(contracts);
    // Plan 36 R6: validate path semantics before canonicalize (better errors).
    // `nova build` принимает **только single file** (по дизайну — `-o output`
    // один binary, multi-source builds через imports внутри одного entry-point).
    if !path.exists() {
        return Err(usage_err(format!("path not found: {}", path.display())));
    }
    if path.is_dir() {
        return Err(usage_err(format!(
            "`nova build` requires a single .nv file, got directory: {}\n\
             For multi-file projects, use imports within one entry-point file.\n\
             To check multiple files: `nova check <dir>` (typecheck only).",
            path.display())));
    }
    require_nova_source(path)?;

    let build_start = std::time::Instant::now();
    let repo = find_repo_root()?;
    let paths = resolve_paths(&repo);

    let path = path.canonicalize()
        .map_err(|e| usage_err(format!("cannot resolve path {}: {:#}", path.display(), e)))?;
    let src = read_file(&path)?;
    let path_str = path.to_string_lossy();

    // parse — Plan 57.C.1 PerfTimer hooks
    let mut module = {
        let _t = nova_codegen::perf_timer::PerfTimer::new("parse");
        nova_codegen::parser::parse(&src)
            .map_err(|d| anyhow!("{}", d.render(&src, &path_str)))?
    };
    check_module_path(&path, &module, Some(&repo))?;

    // Plan 219: build-демон — резидентный cache/config-сервис. Один IPC
    // round-trip здесь спрашивает разом: (а) toolchain/libuv-конфиг (нужны
    // позже, у detect-шага ниже) и (б) можно ли пропустить дорогой
    // dep-lock resolve (нужно немедленно, следующий блок). Недоступность
    // демона/ошибка IPC → `None` — весь путь ниже байт-идентичен
    // pre-219 поведению (см. `daemon.rs` module doc).
    let pkg_dir_opt = nova_codegen::manifest::find_package_dir(&path);
    let daemon_prime = daemon::try_prime(
        &repo, toolchain, clang, vcvars, &paths.rt_dir, pkg_dir_opt.as_deref(),
    );
    if daemon_prime.is_none() {
        daemon::maybe_auto_spawn(&repo);
    }

    // Plan 03.1 Ф.4: синхронизировать `nova.lock.toml` пакета entry-файла —
    // зафиксировать граф зависимостей (path/git) для воспроизводимой
    // сборки. Запускается ДО резолва импортов: материализует git-deps в
    // кэше и загружает зафиксированные commit'ы, которыми затем
    // пользуется резолвер. Файл без пакета (нет `nova.toml`) —
    // зависимостей нет, шаг пропускается.
    if let Some(pkg_dir) = pkg_dir_opt.clone() {
        // Plan 204 дофикс №2 (owner correction): [replace] declared directly
        // in the COMMITTED nova.toml — HARD error (E_REPLACE_IN_MANIFEST),
        // checked FIRST (fail fast, before any git materialization work).
        let toml_path = pkg_dir.join("nova.toml");
        if let Some(m) = nova_codegen::manifest::parse_manifest(&toml_path, &pkg_dir) {
            nova_codegen::manifest::check_no_committed_replace(&m, &toml_path)
                .map_err(|e| anyhow!("{:#}", e))?;
            // №444: кросс-реповый `path` в [dependencies] — ЖЁСТКАЯ ошибка.
            // Раньше был warning'ом и месяцами пролистывался, пока красил CI.
            nova_codegen::manifest::check_no_cross_repo_path_deps(&m, &toml_path)
                .map_err(|e| anyhow!("{:#}", e))?;
        }
        let _t = nova_codegen::perf_timer::PerfTimer::new("dep-lock");
        // Plan 219: демон подтвердил, что entry `nova.toml`+lockfile
        // (`nova.lock.toml`, либо legacy `nova.lock`) не изменились с
        // прошлого резолва в этом сеансе демона (хеш содержимого, см.
        // `daemon::dep_combined_hash`) → пропускаем дорогой
        // resolve_version_deps/collect_dep_graph_ex/перезапись, но
        // git-пины подгружаем ВСЕГДА (`load_pins` — дешёвый первый шаг,
        // который делает и сам `sync()`) — resolve_imports_inline ниже
        // зависит от материализованных git-deps на диске.
        let skip_dep_lock = daemon_prime.as_ref().map(|p| p.skip_dep_lock).unwrap_or(false);
        if skip_dep_lock {
            nova_codegen::lockfile::load_pins(&pkg_dir)
                .map_err(|e| anyhow!("dependency resolution (nova.lock.toml): {:#}", e))?;
            eprintln!("{} build daemon — dep-graph unchanged, skipping lock resolution", green("note:"));
        } else {
            nova_codegen::lockfile::sync(&pkg_dir)
                .map_err(|e| anyhow!("dependency resolution (nova.lock.toml): {:#}", e))?;
            if let Some(hash) = daemon::dep_combined_hash(&pkg_dir) {
                daemon::try_commit(&repo, &pkg_dir, &hash);
            }
        }
        // Plan 03.4 Ф.3: capability-confined deps — проверить, что
        // зависимости с `forbid` не используют запрещённые эффекты.
        nova_codegen::effect_surface::check_forbidden(&pkg_dir)?;
        // Plan 204: dependency-versioning diagnostics — bare `path` в
        // [dependencies] без release-формы (вне git-репы), [replace] на
        // несуществующую запись. Warning-only (не блокирует сборку —
        // существующий path-only corpus, Plan 202/203, не должен ломаться).
        if let Some(m) = nova_codegen::manifest::parse_manifest(&toml_path, &pkg_dir) {
            for w in nova_codegen::manifest::manifest_warnings(&m, &toml_path) {
                eprintln!("  {} {} [{}]", bold(&yellow("warning:")), w.message, w.code);
            }
        }
        // Plan 204 дофикс №2 (D420 go-scope): [replace] declared inside a
        // DEPENDENCY's own manifest is inert (root-only semantics) — warn
        // so the author notices dead configuration, without blocking build.
        for w in nova_codegen::lockfile::collect_replace_scope_warnings(&pkg_dir) {
            eprintln!("  {} {} [{}]", bold(&yellow("warning:")), w.message, w.code);
        }
    }

    // Plan 35 Ф.1 MVP / Plan 262 Ф.А.1-bis (registry №531): cross-file
    // resolve + embed-resolve + alpha_rename + number_exprs, all via
    // `nova_codegen::check_pipeline::prepare_module_for_check_with` — the
    // same shared function `nova check`/`nova test`/the doc-test runner/
    // nova-lsp use (see that module's doc comment). `include_test_peers=
    // false` — production artifact, test-only `*_test.nv` helper files must
    // not leak into the compiled binary (unlike `nova check`/`nova test`,
    // which pass `true`). `sig_table` is discarded below: `nova build`
    // type-checks the whole merged compile unit directly (`check_module`,
    // not `check_module_with_sig_table` — every symbol is already visible,
    // no partial cross-file lookup needed the way a per-file `nova check` /
    // nova-lsp buffer check does).
    //
    // The `Serialize`/`Deserialize` synthesized-method injection
    // ([M-187-http-serde-setcookie-serialize-collision]) is the one pass
    // that must run BETWEEN embed-resolve and alpha-rename (synthesized
    // bodies share the alpha-rename uniquify invariant, so injection cannot
    // run after it) — `prepare_module_for_check_with`'s extension point
    // exists for exactly this.
    //
    // Trade-off, disclosed: before this, `number_exprs` ran only on a build
    // cache MISS (deferred past the cache-key computation below); folding it
    // into the shared function makes it run unconditionally, same as
    // `alpha_rename` already did. Extra cost on a cache HIT is one more
    // O(module size) AST walk — bounded by the same order as the
    // `alpha_rename` pass the cache-hit path already paid for. Correctness
    // is unaffected either way (`number_exprs`'s only observable effect
    // besides its returned seed map is stamping `ExprId`s, which is
    // idempotent).
    let embed_files: Vec<std::path::PathBuf>;
    let resolved_seed;
    {
        let _t = nova_codegen::perf_timer::PerfTimer::new("imports-resolve");
        let prepared = nova_codegen::check_pipeline::prepare_module_for_check_with(
            &path, &mut module, &repo, &paths.stdlib_dir, /* include_test_peers */ false,
            |m| {
                // [M-187-http-serde-setcookie-serialize-collision] fix: inject
                // SERDE synthesized methods (`#impl(Serialize/Deserialize)`)
                // BEFORE numbering + type-check — mirrors `test_runner.rs`'s
                // `codegen_to_c` (the `nova test` path), which already does
                // this. `cmd_build` (`nova build`) had silently OMITTED this
                // pass entirely (same class of `nova build`-lags-behind-
                // `test_runner.rs` gap already fixed for the resolved_types/
                // resolved_callees channels below, per the Ф.4c comment) — a
                // `#impl(Serialize)` record's `@serialize` was NEVER a real
                // `FnDecl` in `module.items` on this path, only virtually
                // satisfied by the checker's on-demand `synthesize_method`
                // bridge (`types/mod.rs` `AutoDeriveQueryBridge`), which
                // type-checks the call but adds nothing for codegen's
                // method-registration scan (`method_overloads`/
                // `mono_method_decls`) to find. A generic `json_encode[T
                // Serialize](v T)`'s `v.serialize(s)` therefore had ZERO
                // type-directed candidates and fell through every receiver-
                // typed dispatch window all the way to the single-key,
                // name-only `method_receivers` last-wins fallback — silently
                // mis-dispatching to WHATEVER OTHER type's concrete
                // `@serialize` was registered last in the compile unit
                // (`http`'s `SetCookie @serialize() -> str`, when `http` is
                // in the CU — an unrelated 0-arg method, arity/type-
                // incompatible with the Serialize contract's `@serialize(s
                // Serializer)`). Injecting here gives `Dto`/`SnapshotDto`'s
                // own derived method a real `FnDecl` + span, so the EXISTING
                // type-keyed dispatch (`method_overloads.get(&(recv_type,
                // method))`, `has_sentinel_here` → `mono_method_decls` mono)
                // finds and monomorphizes the CORRECT receiver-typed callee
                // — no emit_c.rs dispatch-heuristic change needed; the
                // family fix (196.7/98e3663cc) is "route by the checker's/
                // registry's fact instead of by name", but here the fact was
                // simply never registered on this build path.
                nova_codegen::protocols::auto_derive::inject_synthesized_methods_filtered(
                    m, |p| p == "Serialize" || p == "Deserialize");
            },
        )
        .map_err(|e| match e {
            nova_codegen::check_pipeline::PrepareError::Import(e) => e,
            nova_codegen::check_pipeline::PrepareError::FromItems(diags)
            // D511: rendered like embed diagnostics.
            | nova_codegen::check_pipeline::PrepareError::StaticPacks(diags)
            | nova_codegen::check_pipeline::PrepareError::Embed(diags) => {
                // [M-diag-dep-file-span-misattribution]: same file_id-aware
                // fix as the type-check error path below — an `embed(...)`
                // diagnostic's span may belong to a peer/dependency file,
                // not the entry file.
                let smap = build_source_map(&module, &src, &path);
                let msgs: Vec<String> = diags
                    .iter()
                    .map(|d| d.render_with_map(&smap))
                    .collect();
                anyhow!("{}", msgs.join("\n"))
            }
        })?;
        if !prepared.embed_warnings.is_empty() {
            // [M-diag-dep-file-span-misattribution]: resolve each warning's
            // own file_id instead of assuming it always belongs to the entry
            // file (mirrors the diags fix above). Built once, outside the
            // loop — `build_source_map` re-reads every peer file from disk.
            let smap = build_source_map(&module, &src, &path);
            for w in &prepared.embed_warnings {
                let wpath = smap.path_for(w.diag.span.file_id).to_string();
                let (line, col) = nova_codegen::diag::byte_to_line_col(
                    smap.source_for(w.diag.span.file_id), w.diag.span.start);
                eprintln!(
                    "  {} {}:{}:{}: {} [{}]",
                    bold(&yellow("warning:")), wpath, line, col, w.diag.message, w.rule
                );
            }
        }
        embed_files = prepared.embed_files;
        resolved_seed = prepared.resolved_types_seed;
    }

    // Plan 81 Ф.9: content-addressed build cache. После резолва импортов
    // (выше) известен полный набор исходных файлов сборки. При
    // байт-идентичных входах переиспользуем сгенерированный `.c`, минуя
    // type-check / effects / lints / desugar / callnorm / codegen.
    // Отключается NOVA_CACHE=0; пропускается при --keep-artifacts
    // (debug-режим — нужен полный набор реальных промежуточных артефактов).
    enum BuildEmission {
        Single(String),
        Modules(nova_codegen::codegen::ProgramModules),
    }
    // Plan 260 measure 8: ON by default, `NOVA_MULTI_TU=0` opts out. The
    // toolchain is detected again after codegen; here it is asked only to
    // learn whether the per-module build (the multi-TU shape) is possible at
    // all — MSVC has no arm in the multi-TU compile path. An explicitly
    // requested MSVC is read off the preference; under `auto` it is detected
    // up front, and a detection failure is left to the later, reporting one.
    let pref = test_runner::ToolchainPref::parse(toolchain)?;
    let msvc_selected = match pref {
        test_runner::ToolchainPref::Msvc => true,
        test_runner::ToolchainPref::Auto => {
            let probe = test_runner::detect_toolchain(&test_runner::ToolchainOpts {
                pref,
                explicit_clang: clang.clone(),
                explicit_vcvars: vcvars.clone(),
            });
            matches!(probe, Ok(ref tc) if matches!(tc, test_runner::Toolchain::Msvc { .. }))
        }
        _ => false,
    };
    let per_module = nova_codegen::codegen::multi_tu_requested(
        !msvc_selected,
        std::env::var("NOVA_MULTI_TU").ok().as_deref(),
    );
    // The content key is shared by both emission shapes; they live in
    // different files (`.c` and `.modules`), so a flipped default can never
    // be served the other shape's cache entry.
    let cache_key: Option<String> =
        if build_cache::cache_enabled() && !keep_artifacts {
            let feats: Vec<String> =
                nova_codegen::imports::enabled_features().into_iter().collect();
            build_cache::compute_c_key(
                &module.peer_files,
                &feats,
                nova_codegen::imports::current_target_os(),
                mono_depth,
                contracts_mode,
                &embed_files,
                nova_codegen::strict_effects::strict_effects_enabled(),
                &paths.rt_dir,
            )
        } else {
            None
        };

    let cached_output = cache_key.as_deref().and_then(|k| {
        if per_module {
            build_cache::load_modules(&repo, k).map(BuildEmission::Modules)
        } else {
            build_cache::load_c(&repo, k).map(BuildEmission::Single)
        }
    });
    let emit_output = match cached_output {
        Some(cached) => {
            // Cache hit. Кэш пишется ТОЛЬКО после успешной сборки —
            // байт-идентичный вход уже прошёл type-check и codegen.
            eprintln!("{} build cache hit — reusing generated C", green("note:"));
            cached
        }
        None => {
            // Cache miss — полный Rust-side пайплайн.
            // Plan 140 Ф.3 (D24 amend): capture ModuleEnv. check_module runs the
            // VerificationPipeline (env.proven_contracts = report.proven). On the
            // `nova build` path the proven set MUST reach codegen below for
            // zero-cost elision; previously it was discarded → proven empty →
            // proven contracts were runtime-checked anyway (R4).
            // Plan 184 (Р7): stable ExprIds BEFORE type-check so the checker's
            // resolved_types are usably keyed (without numbering every id is
            // UNSET → the channel is off) — chain-norm below needs the REAL map
            // for its value-root guard, else the copy-loss fix is silently
            // disabled on the `nova build` path. Mirrors test_runner /
            // nova-codegen check: number_exprs seed merged UNDER checker
            // annotations (checker wins on collision). `number_exprs` itself
            // already ran unconditionally above, inside
            // `prepare_module_for_check_with` (Plan 262 Ф.А.1-bis) — `resolved_
            // seed` here is that call's returned seed map, captured before the
            // cache-hit/-miss branch so it is available on this (cache-miss)
            // path without a second AST walk.
            let mut build_env = {
                let _t = nova_codegen::perf_timer::PerfTimer::new("type-check");
                nova_codegen::types::check_module(&module).map_err(|errs| {
                    // [M-diag-dep-file-span-misattribution] fix: a type-check
                    // error's span may carry a `file_id` pointing at an
                    // imported PEER file (incl. a path/git DEPENDENCY package
                    // pulled in via `resolve_imports_inline` above) — not
                    // `path`/`src` (the entry file). `cmd_check` already
                    // builds a `SourceMap` + `render_with_map` for exactly
                    // this reason (Plan 81 Ф.8.1, see `build_source_map` doc
                    // above); `cmd_build` (`nova build`, what `nova.toml`
                    // path/git deps actually get compiled through) had never
                    // received the same fix — it rendered every diagnostic
                    // through the single-file resolver (`d.render(&src,
                    // &path_str)`), which ignores `span.file_id` entirely and
                    // applies the dep-file's byte offset to the ENTRY file's
                    // source + path. Symptom: a real `.into()` type error in
                    // a path-dependency's `client/wire.nv` was reported as
                    // `examples/flagship/aggregator/src/main.nv:46: ...` even
                    // though that main.nv line is an unrelated comment.
                    let smap = build_source_map(&module, &src, &path);
                    let msgs: Vec<String> = errs.iter()
                        .map(|d| d.render_with_map(&smap))
                        .collect();
                    anyhow!("{}", msgs.join("\n"))
                })?
            };
            {
                let checker_annotations = std::mem::take(&mut build_env.resolved_types);
                build_env.resolved_types = resolved_seed;
                build_env.resolved_types.extend(checker_annotations);
            }
            // Plan 174 (D409): auto-return lowering для `-> @` тел. check_module
            // выше уже отгейтил E_EXPLICIT_SELF_RETURN на as-written AST.
            nova_codegen::self_return_lower::lower_module(&mut module);
            {
                let _t = nova_codegen::perf_timer::PerfTimer::new("effects-infer");
                nova_codegen::types::infer_effects(&mut module);
            }
            {
                let _t = nova_codegen::perf_timer::PerfTimer::new("lints");
                let lint_warnings = nova_codegen::lints::lint_module(&module);
                if !lint_warnings.is_empty() {
                    // [M-diag-dep-file-span-misattribution]: a lint on a peer/
                    // dependency file must show ITS path/line, not the entry
                    // file's (same file_id-aware fix as the type-check path
                    // above).
                    let smap = build_source_map(&module, &src, &path);
                    for w in &lint_warnings {
                        let wpath = smap.path_for(w.diag.span.file_id).to_string();
                        let (line, col) = nova_codegen::diag::byte_to_line_col(
                            smap.source_for(w.diag.span.file_id), w.diag.span.start);
                        // Plan 181 (D347): demangle synthesized `__sN` rebind names.
                        let msg = nova_codegen::alpha_rename::demangle_rebind_names(&w.diag.message);
                        eprintln!("{} {}:{}:{}: {} [{}]", bold(&yellow("warning:")), wpath, line, col, msg, w.rule);
                    }
                }
            }
            lower_const_functions(&mut module, &build_env).map_err(|errs| {
                let smap = build_source_map(&module, &src, &path);
                anyhow!("{}", errs.iter().map(|d| d.render_with_map(&smap))
                    .collect::<Vec<_>>().join("\n"))
            })?;
            // Plan 126.2 Ф.2 (bugfix A-Q3, 2026-07-21): inject the NON-serde
            // synthesized built-in protocol methods (Equal/Hash/Clone/Compare/
            // Display/Debug) into module.items so codegen emits real C bodies
            // and dispatch (incl. interpolated-string `${p}`/`${p:?}`) resolves
            // them. `cmd_build` (`nova build`) was silently MISSING this call —
            // only the serde-filtered variant ran (line ~5017, pre-check).
            // `test_runner.rs` (`nova test`) already has this exact call in
            // this exact position (after effects/lints, before annotate-maps/
            // desugar) — its absence here is why a `#impl(Debug)` auto-derive
            // record's `println("${p:?}")` fell through every dispatch window
            // to the raw-pointer-as-int fallback (`emit_c.rs`
            // `emit_interpolated_str`, the `nova_int_to_str((nova_int)(v))`
            // last-resort branch) while the byte-identical code inside a
            // `test { }` block (via `nova test`) printed correctly. User-
            // explicit methods still win (`inject_synthesized_methods` skips
            // types that already provide the method).
            {
                let _t = nova_codegen::perf_timer::PerfTimer::new("auto-derive-inject");
                nova_codegen::protocols::auto_derive::inject_synthesized_methods(&mut module);
            }
            // Plan 52 Ф.4: десугаринг map-литералов `[k: v]` → block-expr.
            {
                let _t = nova_codegen::perf_timer::PerfTimer::new("annotate-maps");
                nova_codegen::types::annotate_map_literals(&mut module, &build_env);
            }
            {
                let _t = nova_codegen::perf_timer::PerfTimer::new("desugar");
                nova_codegen::desugar::desugar_module(&mut module);
            }
            // Plan 46 (D102) Ф.2: нормализация call-site — named → positional.
            {
                let _t = nova_codegen::perf_timer::PerfTimer::new("callnorm");
                nova_codegen::callnorm::normalize_module(&mut module, &build_env.resolved_callees);
                // Plan 184 (Р7): REAL resolved_types — the value-root guard must
                // be live on `nova build` (defect-B fix), not just `nova test`.
                nova_codegen::chain_norm::normalize_checked_chains_module(&mut module, &build_env);
            }
            // Plan 123.1 (D217) / 221.1 №304: method-local receiver field
            // caching. `cmd_build` (`nova build`) NEVER called this —
            // `test_runner.rs` (`nova test`) has this exact call at this
            // exact pipeline position (after callnorm/chain_norm, before
            // post-normalize-annotate); `nova build` fell straight through
            // to codegen without it. Consequence (found by window p-fc291,
            // confirmed by diffing generated `.c`): `nova build` and `nova
            // test` compiled DIFFERENT C for byte-identical source — the
            // Plan 123 field-cache optimization was validated exclusively
            // through `nova test`/`nova bench`, never exercised on the path
            // an actual user's `nova build` takes. Pure AST→AST pass,
            // semantic equivalence guaranteed (D217 §1; write-site
            // invalidation hardened by №291, already present in
            // `field_cache.rs`); escape hatch `NOVA_FIELD_CACHE=0` mirrors
            // `test_runner.rs`'s.
            {
                let _t = nova_codegen::perf_timer::PerfTimer::new("field-cache");
                let cfg = nova_codegen::field_cache::FieldCacheConfig::from_env_or_default();
                nova_codegen::field_cache::cache_module(&mut module, &cfg);
            }
            // Plan 196.2 P1: post-normalize-annotate. desugar/callnorm/chain_norm
            // synthesize nodes with UNSET ids (e.g. `?`/operator-lowering Call) —
            // the checker channel cannot key them → their resolved_types are never
            // materialized → Channel-2 miss → legacy `infer_call_ret_c` fallback.
            // Number ONLY the new nodes (2^30 offset, existing ids stable) and
            // re-check the normalized tree that is ACTUALLY emitted (annotate-only:
            // errors suppressed — semantics preserved by the normalizers). Mirrors
            // `test_runner.rs` post-normalize pass. Err → keep old env (degrade).
            let build_env = {
                let _t = nova_codegen::perf_timer::PerfTimer::new("post-normalize-annotate");
                let extra_lits = nova_codegen::number_exprs::number_unset_exprs(&mut module);
                match nova_codegen::types::check_module(&module) {
                    Ok(mut env2) => {
                        for (k, v) in extra_lits { env2.resolved_types.entry(k).or_insert(v); }
                        for (k, v) in build_env.resolved_types.iter() {
                            env2.resolved_types.entry(*k).or_insert_with(|| v.clone());
                        }
                        if env2.proven_contracts.is_empty() {
                            env2.proven_contracts = build_env.proven_contracts.clone();
                        }
                        env2
                    }
                    Err(_) => build_env,
                }
            };
            // Plan 210 Ф.8 (Go-паритет+, OPT-IN, 2026-07-17): `NOVA_C23_EMBED=1`
            // hands the emitter the SAME tmp dir the `.c` file will land in
            // below (`path_hash` is pure given `path` and `default_tmp_dir`
            // returns the same per-process root on every call, so computing
            // them here and again at the existing `tmp_path` binding further
            // down yields byte-identical paths within this one process) so blob statics can sidecar
            // `#embed` files next to the `.c` instead of inlining hex text.
            // Default (env unset) — this whole block is a no-op, ZERO change
            // to the existing `nova build` hot path (the early hash/mkdir
            // work only happens when the operator explicitly opts in).
            let embed_sidecar_dir: Option<std::path::PathBuf> =
                if !per_module && std::env::var("NOVA_C23_EMBED").ok().as_deref() == Some("1") {
                    let early_hash = path_hash(&path);
                    let dir = default_tmp_dir()
                        .join(format!("build-{}", &early_hash[..early_hash.len().min(12)]));
                    match std::fs::create_dir_all(&dir) {
                        Ok(()) => Some(dir),
                        Err(_) => None, // fall back to hex — same as unset
                    }
                } else {
                    None
                };
            let (emit_output, warnings) = {
                let _t = nova_codegen::perf_timer::PerfTimer::new("codegen");
                let mut emitter = nova_codegen::codegen::CEmitter::new();
                emitter.set_source_for_annotations(src.clone());
                // 221.1 №304-смежная находка: `cmd_build` никогда не звал
                // `set_source_file_name` — эмиттер молча падал на дефолт
                // `"<unknown>"` (см. `emit_c.rs` `CEmitter::new`), так что
                // ЛЮБОЙ contract-violation/panic-трейс из бинаря, собранного
                // `nova build`, печатал `<unknown>:45` вместо `main.nv:45`.
                // `test_runner.rs` (`nova test`) уже вызывает это ровно так
                // (см. её же комментарий "Plan 140.1 Ф.2 (D24/D13 amend):
                // source file name for the location-first contract/assert
                // diagnostic prefix") — зеркалим байт-в-байт. Найдено ЭТИМ
                // окном при byte-identity сверке .c для №304 (diff вскрыл
                // `"<unknown>"` vs `"repro.nv"` в `nova_contract_violation`/
                // `nova_throw_trace_push` литералах), не было в брифе.
                {
                    let fname = path
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.to_string_lossy().into_owned());
                    emitter.set_source_file_name(fname);
                }
                if let Some(dir) = embed_sidecar_dir.clone() {
                    emitter.set_blob_sidecar_dir(dir);
                }
                if let Some(n) = mono_depth {
                    emitter.set_mono_depth_limit(n);
                }
                // Plan 194 A2.1 (замена Plan 140 Ф.2): apply build-policy
                // `--contracts` mode.
                emitter.set_contracts_mode(contracts_mode);
                // Plan 140 Ф.3 (D24 amend): feed proven contracts from the
                // VerificationPipeline (run in check_module above) so Z3/Trivial-
                // proven requires/ensures are elided at codegen (zero-cost).
                emitter.set_proven_contracts(&build_env.proven_contracts);
                // Ф.4c (§0 debt) — feed the checker channels the `nova test`
                // (test_runner.rs) and standalone-codegen (main.rs) emit paths
                // already feed, which the `nova build` path had silently omitted:
                // without them the emitter's `resolved_types` (Channel 2) /
                // `resolved_callees` (Channel 1) are empty, so any node whose
                // C-type is knowable ONLY via the checker annotation (e.g. a
                // `str.ptr` field-read feeding `.offset(n)` in the string runtime)
                // hit `[P67-LEGACY] method call return type unknown` — a
                // deterministic ICE on EVERY `nova build`, incl. `fn main(){}`,
                // that conformance never caught (its reachability slice does not
                // reach that code, and `nova test` feeds the channel anyway).
                // Proven index-sites mirror the same paths for bounds-check
                // elision parity with the verified path.
                emitter.set_proven_index_sites(&build_env.proven_index_sites);
                emitter.set_proven_index_sites_contract(&build_env.proven_index_sites_contract);
                emitter.set_resolved_types(&build_env.resolved_types);
                emitter.set_newtype_projections(&build_env.newtype_projections);
                emitter.set_select_endpoints(&build_env.select_endpoints);
                emitter.set_trailing_results(&build_env.trailing_results);
                emitter.set_resolved_callees(&build_env.resolved_callees);
                emitter.set_static_bound_facts(&build_env);
                emitter.set_tuple_call_choices(&build_env.tuple_call_choices);
                emitter.fixed_views.clone_from(&build_env.fixed_views);
                emitter.array_clones.clone_from(&build_env.array_clones);
                emitter.set_lock_codegen_facts(&build_env.lock_transfer_calls, &build_env.lock_synchronous_callbacks);
                // #669 (2026-08-15, third occurrence of the F.4c class): the two
                // OTHER checker channels the test/standalone drivers feed were still
                // missing HERE -- #279 pattern_variant_types and #658
                // resolved_variant_ctors. Removing the std workaround of #658
                // (json.nv bare `Other(...)`) exposed it: `nova build` fell back to
                // the by-name ctor resolution and picked a foreign sum. The
                // driver-parity guard (check-driver-channel-parity.sh) now holds
                // this list in lockstep with test_runner.rs.
                emitter.set_pattern_variant_types(&build_env.pattern_variant_types);
                emitter.set_resolved_variant_ctors(&build_env.resolved_variant_ctors);
                // №2593: feed the proven-constant channel the checker populated.
                emitter.set_proven_const_values(&build_env.proven_const_values);
                // Plan 196.5 subst channel -- same omission, same fix.
                emitter.set_node_substs(&build_env.node_substs);
                // Окно p401b-p67-class: same per-unit panic net test_runner.rs
                // uses for `nova test` batches (`catch_unit_panic`) — a
                // codegen internal-error panic (`[P67-LEGACY]` and any
                // other) becomes an ordinary `Err(String)`, reported through
                // the SAME `anyhow!("codegen error: ...")` path as a real
                // compile error instead of the panic hook's "internal error
                // / please report a bug" + exit(101).
                nova_codegen::test_runner::catch_unit_panic(std::panic::AssertUnwindSafe(|| {
                    if per_module {
                        let cu_name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("cu");
                        emitter.emit_program_modules(&module, cu_name)
                            .map(|(output, warnings)| (BuildEmission::Modules(output), warnings))
                    } else {
                        emitter.emit_module(&module)
                            .map(|(output, warnings)| (BuildEmission::Single(output), warnings))
                    }
                }))
                    .map_err(|e| anyhow!("codegen error: {:#}", e))?
            };
            for w in &warnings {
                eprintln!("{}", w);
            }
            // Store the emission only after successful codegen: the single
            // unit as `.c`, the per-module shape as `.modules`. Module
            // objects use the native build cache below.
            match (&cache_key, &emit_output) {
                (Some(k), BuildEmission::Single(c)) => build_cache::store_c(&repo, k, c),
                (Some(k), BuildEmission::Modules(o)) => build_cache::store_modules(&repo, k, o),
                _ => {}
            }
            emit_output
        }
    };

    // determine output path
    let exe_stem = path.file_stem().unwrap_or_default();
    let exe_name = if cfg!(target_os = "windows") {
        format!("{}.exe", exe_stem.to_string_lossy())
    } else {
        exe_stem.to_string_lossy().into_owned()
    };
    let final_exe = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            // Place output next to CWD, not next to the source file (predictable).
            std::env::current_dir()
                .unwrap_or_else(|_| path.parent().unwrap_or(&path).to_path_buf())
                .join(&exe_name)
        });
    if final_exe.is_dir() {
        bail!("output path is a directory: {}", final_exe.display());
    }

    // write .c to a unique tmp dir; cleaned up on any exit path via Drop
    let hash = path_hash(&path);
    let tmp_path = default_tmp_dir().join(format!("build-{}", &hash[..hash.len().min(12)]));
    std::fs::create_dir_all(&tmp_path)
        .map_err(|e| anyhow!("create tmp dir: {:#}", e))?;
    let _tmp_guard = TmpDirGuard { path: &tmp_path, keep: keep_artifacts };
    let c_file = tmp_path.join(format!("{}.c", exe_stem.to_string_lossy()));
    let exe_file = tmp_path.join(&exe_name);
    // The per-module compiler owns its source files and shared header.
    if let BuildEmission::Single(c_code) = &emit_output {
        std::fs::write(&c_file, c_code)
            .map_err(|e| anyhow!("write .c file: {:#}", e))?;
    }

    // detect toolchain
    let mode = test_runner::Mode::parse(mode)?;
    // Plan 219: используем toolchain от демона, если у него был валидный
    // ответ для ЭТИХ pref/explicit_clang/explicit_vcvars/env (демон сам
    // проверяет это по своему кэш-ключу — см. `daemon::try_prime` doc);
    // иначе — обычный детект, байт-идентично pre-219 поведению.
    let tc = match daemon_prime.as_ref().and_then(|p| p.toolchain.clone()) {
        Some(tc) => tc,
        None => {
            let pref = test_runner::ToolchainPref::parse(toolchain)?;
            let tc_opts = test_runner::ToolchainOpts {
                pref,
                explicit_clang: clang,
                explicit_vcvars: vcvars,
            };
            test_runner::detect_toolchain(&tc_opts)?
        }
    };

    // detect libuv
    let libuv = match daemon_prime.as_ref().and_then(|p| p.libuv.clone()) {
        Some(cfg) => Some(cfg),
        None => test_runner::detect_or_build_libuv(&paths.rt_dir, &repo, tc.vcvars_path()),
    };

    test_runner::install_cancel_handler();

    // compile .c → .exe
    // Plan 149/115: [runtime]+[ffi] resolved from package nova.toml (find_manifest), mirrors test_runner. env still overrides at runtime.
    let manifest = nova_codegen::manifest::find_manifest(&path);
    let own_ffi: Option<test_runner::ResolvedFfiConfig> =
        manifest.as_ref().and_then(test_runner::ResolvedFfiConfig::from_manifest);
    // Plan 03.1 (ext-dep native/FFI propagation), M-187 diamond-fix
    // follow-up (2026-07-15): `nova build` only merged the ENTRY package's
    // OWN `[ffi]` section — a dependency's native shim (e.g. nova-tls's
    // `native/tls_c_shim.c`, providing `tls_client_cfg_new`/`tls_process`/…)
    // was never linked in, even though `nova test`'s pipeline
    // (test_runner.rs's `build_and_run_one`) already merges it via
    // `imports::resolved_dependency_roots`. Pre-existing gap (confirmed on
    // unmodified `main`: `nova build examples/tls/echo_server.nv` already
    // link-FAILs with undefined `tls_*` symbols there too) — orthogonal to
    // the dependency-graph resolver fix, but it blocks verifying that fix
    // end-to-end against a REAL `tls`-consuming binary (not just a test
    // fixture), so it's closed here too. Mirrors test_runner.rs's
    // dependency-ffi merge loop exactly (own package's `[ffi]` first, see
    // `ResolvedFfiConfig::merge`).
    //
    // [M-vendor-ffi-build-race-in-git-dep-cache] (backlog #152): collect
    // each provider's `ResolvedFfiConfig` UNMERGED into `all_ffi` first —
    // merge() happens only AFTER `build_missing_vendor_ffi_libs` has run
    // per-provider below. Mirrors the test_runner.rs `build_and_run_one`
    // fix 1:1 — see that call site's #152 comment for the full
    // cross-provider object-collision explanation (merging BEFORE the
    // vendor build let two different providers' `.c` files with the same
    // basename, e.g. mbedTLS's `library/platform.c` vs brotli's
    // `common/platform.c`, silently clobber each other's `.obj` in one
    // shared build).
    // Ф.1 (#268 [M-tls-vendor-autobuild-not-on-build-path], 2026-08-02):
    // `(package_name, ResolvedFfiConfig)` pairs instead of a bare Vec —
    // `link_prep::diagnose_missing_vendor_ffi` (below) needs the owning
    // package name to name the actual offending package in its FATAL
    // message, not an anonymous merged `[ffi]` blob.
    let mut all_ffi: Vec<(String, test_runner::ResolvedFfiConfig)> = Vec::new();
    if let Some(f) = own_ffi {
        let name = manifest.as_ref().map(|m| m.package_name.clone())
            .unwrap_or_else(|| "<root>".to_string());
        all_ffi.push((name, f));
    }
    if let Some(m) = &manifest {
        for dep_root in nova_codegen::imports::resolved_dependency_roots(&m.manifest_dir) {
            let dep_toml = dep_root.join("nova.toml");
            if let Some(dep_manifest) = nova_codegen::manifest::parse_manifest(&dep_toml, &dep_root) {
                if let Some(dep_ffi) = test_runner::ResolvedFfiConfig::from_manifest(&dep_manifest) {
                    all_ffi.push((dep_manifest.package_name.clone(), dep_ffi));
                }
            }
        }
    }
    // [M-nova-build-vendor-ffi-no-autobuild] (2026-07-15): `nova test`
    // (test_runner.rs's `run_one`) build-and-caches any `[ffi]
    // vendor_src_dirs` native dep (e.g. nova-tls's vendored mbedTLS) from
    // source BEFORE linking, but `nova build` never called that step — it
    // only merged `[ffi] libs`/`lib_dirs` and went straight to the link,
    // so a clean checkout with no pre-built vendor archive failed to link
    // under `nova build` (had to be worked around by manually copying
    // pre-built libs into place). Mirrors test_runner's call site exactly:
    // no-op when `vendor_src_dirs`/`lib_dirs`/`libs` is empty or already
    // cached, never fatal (falls through to the diagnostic/link step
    // below). Called ONCE PER PROVIDER, still unmerged (#152 above).
    for (_, ffi) in &all_ffi {
        nova_codegen::link_prep::build_missing_vendor_ffi_libs(ffi, tc.vcvars_path());
    }
    // Ф.1 (#268, 2026-08-02): loud, actionable diagnostic — checked on the
    // NAMED, still-unmerged provider list right after the auto-build
    // attempt above, BEFORE the real link step. A `[ffi] libs` entry still
    // missing here means the auto-build either didn't apply (no
    // `vendor_src_dirs`) or genuinely failed (its own `nova: warning: ...`
    // is already on stderr) — either way `nova build` aborts here, naming
    // the offending package/lib, instead of falling through to the
    // toolchain's own cryptic linker error (`lld-link: could not open
    // 'mbedtls.lib'`). `nova test` does NOT do this — see
    // `link_prep::diagnose_missing_vendor_ffi` doc for why (SKIP, not
    // abort, is the right degrade there).
    if let Some(msg) = nova_codegen::link_prep::diagnose_missing_vendor_ffi(&all_ffi) {
        eprintln!("{}", msg);
        std::process::exit(1);
    }
    let mut resolved_ffi: Option<test_runner::ResolvedFfiConfig> = None;
    for (_, ffi) in all_ffi {
        match &mut resolved_ffi {
            Some(base) => base.merge(ffi),
            None => resolved_ffi = Some(ffi),
        }
    }
    let resolved_runtime: Option<nova_codegen::manifest::RuntimeConfig> =
        manifest.as_ref().and_then(|m| m.runtime.clone());
    let build_opts = test_runner::BuildOpts {
        c_file: &c_file,
        exe_file: &exe_file,
        obj_dir: &tmp_path,
        cg_include: &paths.cg_include,
        rt_dir: &paths.rt_dir,
        mode,
        libuv: libuv.as_ref(),
        gc_kind: test_runner::GcKind::default(),
        ffi: resolved_ffi.as_ref(),
        runtime: resolved_runtime.as_ref(),
    };
    {
        let _t = nova_codegen::perf_timer::PerfTimer::new("c-compile");
        match &emit_output {
            BuildEmission::Single(_) => {
                test_runner::compile_c_to_exe(&tc, &build_opts, Duration::from_secs(timeout_secs))?;
            }
            BuildEmission::Modules(output) => {
                let cache_root = (build_cache::cache_enabled() && !keep_artifacts)
                    .then(|| build_cache::cache_dir(&repo).join("modules").join(&hash));
                let access = |source: &str, flags: &[std::ffi::OsString], toolchain: &str,
                              dependencies: &str, compiled: Option<&Path>| {
                    let key = build_cache::compute_obj_key_with_dependencies(source, flags, toolchain, dependencies);
                    match compiled {
                        Some(path) => build_cache::store_obj(&repo, &key, path),
                        None => build_cache::load_obj(&repo, &key),
                    }
                };
                let cache = cache_root.as_deref().map(|source_root| test_runner::ModuleObjectCache {
                    source_root,
                    access: &access,
                });
                test_runner::compile_program_modules_to_exe(
                    &tc, &build_opts, output, cache, Duration::from_secs(timeout_secs))?;
            }
        }
    }

    // move exe to final destination
    if let Some(parent) = final_exe.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow!("create output dir: {:#}", e))?;
    }
    std::fs::rename(&exe_file, &final_exe)
        .or_else(|_| std::fs::copy(&exe_file, &final_exe).map(|_| ()))
        .map_err(|e| anyhow!("move executable: {:#}", e))?;

    println!("{} {} ({:.2}s)", green("built:"), final_exe.display(), build_start.elapsed().as_secs_f64());
    Ok(())
}

fn cmd_test(
    input_paths: &[PathBuf],
    filter: Option<&str>,
    jobs: usize,
    format: &str,
    mode: &str,
    toolchain: &str,
    vcvars: Option<&Path>,
    clang: Option<&Path>,
    timeout_secs: u64,
    verbose: bool,
    quiet: bool,
    results_file: Option<&Path>,
    rerun_failed: bool,
    retries: u32,
    keep_artifacts: bool,
    gc: &str,
    list_only: bool,
    filter_from: Option<&Path>,
    shuffle: Option<Option<u64>>,
    skip: &[String],
    mono_depth: Option<usize>,
    slow: bool,
    positive: bool,
    compile_error: bool,
    panic: bool,
    timeout_type: bool,
    exit: bool,
    full: bool,
    exclude_slow: bool,
    max_test_ms: u128,
    report_cc_leaks: bool,
) -> Result<()> {
    if timeout_secs == 0 {
        return Err(usage_err("--timeout must be >= 1 second"));
    }
    if let Some(f) = filter {
        if f.is_empty() {
            return Err(usage_err("--filter cannot be empty"));
        }
    }
    if verbose && quiet {
        return Err(usage_err("cannot use --verbose and --quiet simultaneously"));
    }
    let repo = find_repo_root()?;
    let paths = resolve_paths(&repo);

    let mode = test_runner::Mode::parse(mode)?;
    let pref = test_runner::ToolchainPref::parse(toolchain)?;
    let format = test_runner::OutputFormat::parse(format)?;
    let verbosity = if quiet {
        test_runner::Verbosity::Quiet
    } else if verbose {
        test_runner::Verbosity::Verbose
    } else {
        test_runner::Verbosity::Normal
    };
    let jobs = if jobs == 0 { test_runner::default_jobs() } else { jobs };

    let tc_opts = test_runner::ToolchainOpts {
        pref,
        explicit_clang: clang,
        explicit_vcvars: vcvars,
    };
    let tc = test_runner::detect_toolchain(&tc_opts)?;

    let libuv = test_runner::detect_or_build_libuv(
        &paths.rt_dir,
        &repo,
        tc.vcvars_path(),
    );

    // [36.D.1] Resolve input paths; validate each exists.
    let resolved_inputs: Vec<PathBuf> = if input_paths.is_empty() {
        return Err(usage_err("nova test requires at least one path\n  example: nova test spec_tests/conformance"));
    } else {
        let mut out = Vec::with_capacity(input_paths.len());
        for p in input_paths {
            let abs = if p.is_absolute() {
                p.clone()
            } else {
                std::env::current_dir().unwrap_or_default().join(p)
            };
            if !abs.exists() {
                return Err(usage_err(format!("path not found: {}", p.display())));
            }
            if abs.is_file() {
                require_nova_source(p)?;
            }
            out.push(abs);
        }
        out
    };

    if format == test_runner::OutputFormat::Text {
        let dirs_display: Vec<String> = resolved_inputs.iter()
            .map(|p| p.display().to_string())
            .collect();
        eprintln!(
            "Toolchain: {}, mode={:?}, jobs={}, paths=[{}]",
            tc.name(),
            mode,
            jobs,
            dirs_display.join(", ")
        );
        if libuv.is_none() {
            eprintln!("warning: libuv not found — concurrency tests will fail");
        }
    }

    let effective_filter_ref: Option<&str> = filter;

    // ensure target/ dir exists for the default results file
    let results_path: PathBuf = results_file
        .map(Path::to_path_buf)
        .unwrap_or(paths.default_results_file);
    if results_path.is_dir() {
        bail!("results file path is a directory: {}", results_path.display());
    }
    if rerun_failed && !results_path.is_file() {
        bail!(
            "--rerun-failed requires a previous results file at {}\n\
             Run `nova test` first to generate it.",
            results_path.display()
        );
    }
    if let Some(parent) = results_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow!("cannot create results dir {}: {:#}", parent.display(), e))?;
    }

    let gc_kind = test_runner::GcKind::parse(gc)?;
    // --shuffle: None = no shuffle, Some(None) = random seed, Some(Some(n)) = fixed seed
    let shuffle_seed: Option<u64> = match shuffle {
        None => None,
        Some(None) => Some(0),      // 0 = random seed (resolved in run_all)
        Some(Some(n)) => Some(n),
    };
    let tmp_dir = default_tmp_dir();
    let _tmp_root = TmpRootGuard { path: &tmp_dir, keep: keep_artifacts };
    let opts = test_runner::TestAllOpts {
        input_dirs: &resolved_inputs,
        tests_dir: &paths.tests_dir,
        filter: effective_filter_ref,
        mode,
        toolchain: tc,
        cg_include: &paths.cg_include,
        rt_dir: &paths.rt_dir,
        tmp_dir: &tmp_dir,
        keep_artifacts,
        libuv,
        timeout: Duration::from_secs(timeout_secs),
        jobs,
        format,
        verbosity,
        cache_dir: None,
        results_file: Some(&results_path),
        rerun_failed,
        retries,
        gc_kind,
        list_only,
        filter_from,
        shuffle_seed,
        skip,
        mono_depth,
        // Plan 194 A2.1 (замена Plan 140 Ф.2 / D24 amend): `nova test`
        // enforce'ит контракты по умолчанию (тесты проверяют поведение
        // enforce-with-elision) — `checked` = поведенчески старый `enforce`.
        contracts_mode: nova_codegen::ast::ContractsMode::Checked,
        // Plan 169.1.1: type + slow selection.
        selection: {
            use test_runner::{TestSelection, TestType};
            if full {
                let mut sel = TestSelection::full();
                if exclude_slow {
                    sel.include_slow = false;
                }
                sel
            } else {
                let any_type = positive || compile_error || panic || timeout_type || exit;
                let mut types = std::collections::HashSet::new();
                if !any_type || positive { types.insert(TestType::Positive); }
                if compile_error         { types.insert(TestType::CompileError); }
                if panic                 { types.insert(TestType::Panic); }
                if timeout_type          { types.insert(TestType::Timeout); }
                if exit                  { types.insert(TestType::Exit); }
                TestSelection {
                    types,
                    include_slow: slow,
                }
            }
        },
        // [M-169-timing-report-regression-gate]: --max-test-ms N.
        max_test_ms,
        // Plan 172.1 U.7.1: --report-cc-leaks.
        report_cc_leaks,
        // [M-standalone-out-of-tree-interp-sb-typedef]: same CWD-resolved
        // `repo`/`stdlib_dir` as `cmd_build` already threads through —
        // `codegen_to_c` uses these instead of re-deriving a repo root from
        // each `.nv` file's own filesystem location (which fails for files
        // outside the project tree, e.g. a `%TEMP%` probe file).
        repo: &repo,
        stdlib_dir: &paths.stdlib_dir,
    };

    // Plan 57.D.1: optionally aggregate PerfTimer markers across all
    // tests. Activated по NOVA_PERF_TIMER_AGGREGATE=1 — suppress
    // per-test __PERF__ markers и emit aggregated table в конце.
    let aggregate = std::env::var("NOVA_PERF_TIMER_AGGREGATE")
        .map(|v| v == "1" || v == "true" || v == "yes")
        .unwrap_or(false);
    if aggregate {
        nova_codegen::perf_timer::enable_aggregation();
    }

    let summary = test_runner::run_all(opts)?;
    test_runner::print_summary(&summary, format);

    if aggregate {
        let table = nova_codegen::perf_timer::dump_aggregated();
        if !table.is_empty() {
            eprintln!("{}", table);
        }
        // План 252 Ф.0: счётчики стадии `imports-resolve` (молчат без
        // NOVA_IMPORTS_STATS=1).
        let stats = format!(
            "{}{}",
            nova_codegen::imports_stats::dump_stats(),
            nova_codegen::source_index::stats_line()
        );
        eprintln!("{}", stats);
        // Plan 255 Ф.0: `scripts/tools/measure.sh` — the ONLY sanctioned way
        // to take a timing measurement — redirects the measured command's
        // stdout+stderr to /dev/null (so N repeated runs stay quiet), which
        // would otherwise swallow this table entirely. NOVA_PERF_TIMER_LOG
        // lets the SAME measure.sh-validated run also persist the breakdown
        // to a file. Off by default (empty env var => no-op); appends (not
        // truncates) so every run in a `-n N` series is visible for a
        // spread sanity-check, and each run carries its own header — without
        // it a series of N runs merges into one indistinguishable sheet.
        if let Ok(path) = std::env::var("NOVA_PERF_TIMER_LOG") {
            if !path.is_empty() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true).append(true).open(&path)
                {
                    let _ = writeln!(f, "=== run @ {:?} ===", std::time::SystemTime::now());
                    let _ = writeln!(f, "{}{}", table, stats);
                }
            }
        }
    }

    if summary.fail > 0 {
        Err(anyhow!("{} test(s) failed", summary.fail))
    } else {
        Ok(())
    }
}

fn cmd_test_build(
    path: &Path,
    mode: &str,
    toolchain: &str,
    vcvars: Option<&Path>,
    clang: Option<&Path>,
    timeout_secs: u64,
    keep_artifacts: bool,
    gc: &str,
    mono_depth: Option<usize>,
) -> Result<()> {
    if timeout_secs == 0 {
        bail!("--timeout must be >= 1 second");
    }
    if !path.is_file() {
        bail!("file not found: {}", path.display());
    }
    let repo = find_repo_root()?;
    let paths = resolve_paths(&repo);

    let mode = test_runner::Mode::parse(mode)?;
    let pref = test_runner::ToolchainPref::parse(toolchain)?;
    let tc_opts = test_runner::ToolchainOpts {
        pref,
        explicit_clang: clang,
        explicit_vcvars: vcvars,
    };
    let tc = test_runner::detect_toolchain(&tc_opts)?;

    let libuv = test_runner::detect_or_build_libuv(&paths.rt_dir, &repo, tc.vcvars_path());

    let display = path
        .strip_prefix(&paths.tests_dir)
        .or_else(|_| path.strip_prefix(&repo))
        .unwrap_or(path)
        .with_extension("")
        .to_string_lossy()
        .replace('\\', "/");

    let gc_kind = test_runner::GcKind::parse(gc)?;
    let tmp_dir = default_tmp_dir();
    let _tmp_root = TmpRootGuard { path: &tmp_dir, keep: keep_artifacts };
    let opts = test_runner::TestBuildOpts {
        nv_file: path,
        toolchain: &tc,
        mode,
        cg_include: &paths.cg_include,
        rt_dir: &paths.rt_dir,
        tmp_dir: &tmp_dir,
        display: &display,
        keep_artifacts,
        libuv: libuv.as_ref(),
        timeout: Duration::from_secs(timeout_secs),
        gc_kind,
        verbosity: test_runner::Verbosity::Normal,
        mono_depth,
        // Plan 83.1 Ф.5: single-file run — один процесс, нет
        // oversubscription, бюджет не нужен.
        maxprocs_budget: None,
        // Plan 194 A2.1 (замена Plan 140 Ф.2 / D24 amend): `nova test`
        // enforce'ит контракты по умолчанию (тесты проверяют поведение
        // enforce-with-elision) — `checked` = поведенчески старый `enforce`.
        contracts_mode: nova_codegen::ast::ContractsMode::Checked,
        // [M-standalone-out-of-tree-interp-sb-typedef]: see `cmd_test`.
        repo: &repo,
        stdlib_dir: &paths.stdlib_dir,
    };

    test_runner::install_cancel_handler();
    let mut _split: (u128, u128) = (0, 0);
    let outcome = test_runner::run_one(&opts, &mut _split);
    let label = outcome.label();
    let elapsed = outcome.elapsed();
    let detail = outcome.detail();
    if outcome.is_pass() {
        println!("{} {} ({:.2}s)", green(label), display, elapsed.as_secs_f64());
        Ok(())
    } else {
        eprintln!("{} {} ({:.2}s)", bold(&red(label)), display, elapsed.as_secs_f64());
        if !detail.is_empty() {
            eprintln!("{}", detail);
        }
        Err(anyhow!("test failed"))
    }
}

fn cmd_regen_runtime(check: bool) -> Result<()> {
    let repo = find_repo_root()?;
    // Plan 195: `module_to_path` возвращает module-name-derived путь ВКЛЮЧАЯ
    // package-префикс (`"std/runtime/math.nv"` для module `std.runtime.math`)
    // — это НЕ repo-relative filesystem путь, а module-path. Реальный файл
    // живёт под std-source-root'ом (манифест `[lib] src`, resolve_std_path),
    // поэтому package-префикс `std/` снимается и остаток джойнится на
    // манифест-derived root, а не хардкодится как `repo.join("std/...")`.
    let std_src = nova_codegen::manifest::resolve_std_path(&repo);
    use nova_codegen::codegen::runtime_registry;
    let registry = runtime_registry::all();
    let groups = runtime_registry::group_by_module(&registry);
    let mut total = 0;
    let mut diffs: Vec<String> = Vec::new();
    for (module, fns) in &groups {
        let rel = runtime_registry::module_to_path(module);
        let abs = std_src.join(rel.strip_prefix("std/").unwrap_or(&rel));
        let content = runtime_registry::render_nv(module, fns);
        if check {
            let existing = std::fs::read_to_string(&abs)
                .map_err(|e| anyhow!("failed to read {}: {:#}", abs.display(), e))?;
            let norm = |s: &str| s.replace("\r\n", "\n");
            if norm(&existing) != norm(&content) {
                diffs.push(rel);
            }
        } else {
            if let Some(parent) = abs.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| anyhow!("create dir {}: {:#}", parent.display(), e))?;
            }
            std::fs::write(&abs, &content)
                .map_err(|e| anyhow!("write {}: {:#}", abs.display(), e))?;
            println!("wrote {}", rel);
        }
        total += 1;
    }
    if check {
        if !diffs.is_empty() {
            return Err(anyhow!(
                "auto-generated files diverge from registry:\n  {}\n\
                 Run `nova regen-runtime` to regenerate.",
                diffs.join("\n  ")
            ));
        }
        println!("OK: {} runtime stub file(s) match registry.", total);
    } else {
        println!("emitted {} runtime stub file(s).", total);
    }
    Ok(())
}

// ---------- nova contracts ----------

fn cmd_contracts(sub: ContractsCmd) -> Result<()> {
    match sub {
        ContractsCmd::List { file } => cmd_contracts_list(&file),
        ContractsCmd::Verify { file, backend } => cmd_contracts_verify(&file, backend.as_deref()),
        ContractsCmd::Suggest { file, fn_name } => cmd_contracts_suggest(&file, &fn_name),
        ContractsCmd::Counterexample { file, fn_name, contract_id } => {
            cmd_contracts_counterexample(&file, &fn_name, contract_id)
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────
// Plan 57: `nova bench` command group.
// ─────────────────────────────────────────────────────────────────────────

fn cmd_bench(sub: BenchCmd) -> Result<()> {
    match sub {
        BenchCmd::Run { file, filter, samples, warmup_ms, time_budget_s,
                        gc, mode, toolchain, vcvars, clang, compile_timeout, run_timeout,
                        keep_artifacts, mono_depth, out_json, out_csv, out_md,
                        out_criterion, profile, histogram, maxprocs } => {
            let repo = find_repo_root()?;
            let paths = resolve_paths(&repo);
            let pref = test_runner::ToolchainPref::parse(&toolchain)?;
            let gc_kind = test_runner::GcKind::parse(&gc)?;
            let mode_enum = test_runner::Mode::parse(&mode)?;
            let tc_opts = test_runner::ToolchainOpts {
                pref,
                explicit_clang: clang.as_deref(),
                explicit_vcvars: vcvars.as_deref(),
            };
            let color = should_use_color();
            let opts = bench::run::BenchRunOpts {
                bench_path: &file,
                repo: &repo,
                stdlib_dir: &paths.stdlib_dir,
                cg_include: &paths.cg_include,
                rt_dir: &paths.rt_dir,
                tc_opts,
                filter,
                samples,
                warmup_ms,
                time_budget_s,
                maxprocs,
                gc_kind,
                compile_timeout_secs: compile_timeout,
                run_timeout_secs: run_timeout,
                keep_artifacts,
                mono_depth,
                mode: mode_enum,
                out_json: out_json.as_deref(),
                out_csv: out_csv.as_deref(),
                out_md: out_md.as_deref(),
                out_criterion: out_criterion.as_deref(),
                color,
                histogram,
            };
            // Plan 57.A.5: profile mode — отдельный run после measurement.
            if let Some(prof_args) = profile.as_ref() {
                if prof_args.len() != 2 {
                    return Err(usage_err("--profile expects: MODE OUT (2 args)"));
                }
                let mode = bench::profile::ProfileMode::parse(&prof_args[0])?;
                let prof_out = PathBuf::from(&prof_args[1]);
                eprintln!("profile: building separate bench-exe (no instrumentation overhead in the measurement run)...");
                let exe = bench::run::compile_for_profile(&opts)?;
                // Reduced samples для profile (don't need 100 — just enough trace).
                let prof_opts = bench::profile::ProfileOpts {
                    mode,
                    out: &prof_out,
                    bench_exe: &exe,
                    filter: opts.filter.as_deref(),
                    samples_override: 30,
                };
                let pexit = bench::profile::run(prof_opts)?;
                if pexit != 0 { std::process::exit(pexit); }
                return Ok(());
            }
            let exit = bench::run::run(opts)?;
            if exit != 0 {
                std::process::exit(exit);
            }
            Ok(())
        }
        BenchCmd::Diff { baseline, new, format, explain, ai_config,
                          ai_max_tokens, ai_dry_run, baseline_sha, new_sha } => {
            let fmt = bench::diff::DiffFormat::parse(&format)?;
            if !explain && !ai_dry_run {
                let exit = bench::diff::compare(&baseline, &new, fmt)?;
                if exit != 0 { std::process::exit(exit); }
                return Ok(());
            }
            // Plan 57.F.2: --explain branch — load pair, print regular
            // diff, then AI section.
            let loaded = bench::diff::load_pair(&baseline, &new)?;
            // Print regular diff output (so --explain doesn't suppress).
            let regular = match fmt {
                bench::diff::DiffFormat::Terminal =>
                    bench::diff::terminal_format(&loaded.rows, &loaded.compat_warnings),
                bench::diff::DiffFormat::Markdown =>
                    bench::diff::markdown_format(&loaded.rows, &loaded.compat_warnings),
                bench::diff::DiffFormat::Json =>
                    bench::diff::json_format(&loaded.rows, &loaded.compat_warnings)?,
            };
            print!("{}", regular);
            // Privacy warning (first-use; ignore returned status).
            eprintln!("\nai: --explain sends diff + git context to an external LLM API. \
                Set NOVA_AI_NO_WARN=1 to suppress.");
            let cfg = bench::ai::AiConfig::load(ai_config.as_deref(), ai_max_tokens)?;
            // Resolve SHAs: CLI flag → JSON meta.
            let base_sha = baseline_sha.or_else(||
                loaded.baseline.metadata.compiler.nova_sha.clone());
            let new_sha_resolved = new_sha.or_else(||
                loaded.new.metadata.compiler.nova_sha.clone());
            let repo = find_repo_root().ok();
            let (git_diff, git_commits) = if let Some(r) = repo.as_ref() {
                if cfg.include_git_diff || cfg.include_commits {
                    bench::ai::collect_git_context(r,
                        base_sha.as_deref(), new_sha_resolved.as_deref(),
                        cfg.max_commits)
                } else { (None, None) }
            } else { (None, None) };
            let final_diff = if cfg.include_git_diff { git_diff } else { None };
            let final_commits = if cfg.include_commits { git_commits } else { None };
            let note = match (&base_sha, &new_sha_resolved) {
                (Some(b), Some(n)) => Some(format!("baseline sha: {}; new sha: {}", b, n)),
                _ => None,
            };
            let pb = bench::ai::PromptBuilder {
                diff_rows: &loaded.rows,
                git_diff: final_diff,
                git_commits: final_commits,
                note: note.as_deref(),
            };
            let prompt = pb.build();
            let response = bench::ai::call_api(&cfg, &prompt, ai_dry_run)?;
            let out = match fmt {
                bench::diff::DiffFormat::Markdown =>
                    bench::ai::render_markdown(&response),
                _ => bench::ai::render_terminal(&response),
            };
            print!("{}", out);
            Ok(())
        }
        BenchCmd::Gate { baseline, new, config, noise } => {
            let exit = bench::gate::run(&baseline, &new,
                config.as_deref(), noise.as_deref())?;
            if exit != 0 { std::process::exit(exit); }
            Ok(())
        }
        BenchCmd::Corpus { path, json, html, echarts_url, mode, toolchain, gc } => {
            // Discover nova-cli path (self).
            let self_exe = std::env::current_exe()
                .map_err(|e| anyhow!("locate self: {:#}", e))?;
            let files = if path.is_dir() {
                bench::corpus::list_corpus_files(&path)?
            } else {
                vec![path.clone()]
            };
            if files.is_empty() {
                return Err(usage_err(format!("no .nv files in {}", path.display())));
            }
            eprintln!("nova bench corpus: {} files", files.len());
            let mut entries = Vec::with_capacity(files.len());
            for f in &files {
                eprintln!("nova bench corpus: measuring {}", f.display());
                let e = bench::corpus::measure_file(
                    &self_exe, f, &gc, &mode, &toolchain)?;
                entries.push(e);
            }
            if json {
                let v = bench::corpus::render_json(&entries);
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else if let Some(html_path) = html {
                let h = bench::corpus::render_html(&entries, &echarts_url);
                std::fs::write(&html_path, h)
                    .map_err(|e| anyhow!("write HTML: {:#}", e))?;
                eprintln!("nova bench corpus: wrote HTML to {}", html_path.display());
            } else {
                print!("{}", bench::corpus::render_terminal(&entries));
            }
            Ok(())
        }
        BenchCmd::RunnerBranch => {
            println!("{}", bench::history::default_branch());
            Ok(())
        }
        BenchCmd::FieldCache {
            path, samples, warmup, mode, toolchain, gc,
            build_timeout, run_timeout, out_json, baseline,
            gate_regression_pp, skip_failed,
        } => {
            let self_exe = std::env::current_exe()
                .map_err(|e| anyhow!("locate self: {:#}", e))?;
            let opts = bench::field_cache_wallclock::FieldCacheWallclockOpts {
                path: &path,
                self_exe: &self_exe,
                mode,
                toolchain,
                gc,
                samples,
                warmup,
                build_timeout_secs: build_timeout,
                run_timeout_secs: run_timeout,
                out_json,
                baseline,
                gate_regression_pp,
                skip_failed,
            };
            let exit = bench::field_cache_wallclock::run(opts)?;
            if exit != 0 { std::process::exit(exit); }
            Ok(())
        }
        BenchCmd::Remote(sub) => cmd_bench_remote(sub),
        BenchCmd::HistoryAnomalies { branch, format } => {
            let repo = find_repo_root()?;
            let branch = resolve_history_branch(&branch);
            let results = bench::anomaly::scan_history(&repo, &branch)?;
            if format == "json" {
                let arr: Vec<serde_json::Value> = results.iter().map(|(name, cps)| {
                    let cps_json: Vec<serde_json::Value> = cps.iter().map(|(entry, cp)| {
                        serde_json::json!({
                            "timestamp_unix": entry.timestamp_unix,
                            "git_sha": entry.git_sha,
                            "filename": entry.filename,
                            "index": cp.index,
                            "mean_before_ns": cp.mean_before,
                            "mean_after_ns": cp.mean_after,
                            "delta_pct": cp.delta_pct,
                        })
                    }).collect();
                    serde_json::json!({"bench": name, "changepoints": cps_json})
                }).collect();
                let out = serde_json::json!({
                    "format_version": "1",
                    "kind": "bench-anomalies",
                    "branch": branch,
                    "results": arr,
                });
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!("Anomaly scan on branch `{}`:", branch);
                if results.is_empty() {
                    println!("(no significant changepoints -- all benches stable)");
                } else {
                    for (name, cps) in &results {
                        println!("\n{}: {} changepoint(s) detected:", name, cps.len());
                        for (entry, cp) in cps {
                            let dt = chrono_iso_short(entry.timestamp_unix);
                            let sign = if cp.delta_pct >= 0.0 { "+" } else { "" };
                            println!("  @{} (commit {}): {:.1} ns → {:.1} ns ({}{:.1}%)",
                                dt, &entry.git_sha[..entry.git_sha.len().min(12)],
                                cp.mean_before, cp.mean_after,
                                sign, cp.delta_pct);
                        }
                    }
                }
            }
            Ok(())
        }
        BenchCmd::CpuInstrCheck => {
            println!("CPU instructions counter availability:");
            println!("  OS: {}", std::env::consts::OS);
            println!("  Arch: {}", std::env::consts::ARCH);
            let avail = bench::cpu_instr::available();
            println!("  Available: {}", if avail { "yes ✓" } else { "no ✗" });
            if avail {
                let r = bench::cpu_instr::measure_instructions(|| {
                    let mut x: u64 = 0;
                    for _ in 0..1000 { x = x.wrapping_add(1); }
                    std::hint::black_box(x);
                });
                match r {
                    Ok(n) => println!("  Test (1000-iter loop): {} instructions", n),
                    Err(e) => println!("  Test failed: {}", e),
                }
            } else if cfg!(target_os = "linux") {
                println!("  Hint: try `sudo sysctl -w kernel.perf_event_paranoid=1`");
                println!("        or grant the `CAP_PERFMON` capability to the nova binary.");
            } else {
                println!("  Note: CPU instructions counter is Linux-only \
                          (uses perf_event_open syscall).");
            }
            Ok(())
        }
        BenchCmd::MembwCheck => {
            println!("Memory bandwidth measurement availability:");
            println!("  OS: {}", std::env::consts::OS);
            println!("  Arch: {}", std::env::consts::ARCH);
            let llc_avail = bench::membw::available();
            let mbm_avail = bench::membw::available_mbm();
            println!("  LLC-miss counter: {}",
                if llc_avail { "yes ✓" } else { "no ✗" });
            println!("  Uncore MBM events: {}",
                if mbm_avail { "yes ✓" } else { "no ✗" });
            let codes = bench::membw::mbm_event_codes();
            if !codes.is_empty() {
                println!("\n  Detected PMU events:");
                for ev in &codes {
                    println!("    {:<48}  type={}  config=0x{:x}",
                        ev.name, ev.pmu_type, ev.config);
                }
            }
            if llc_avail {
                println!("\n  Test (10MB memset):");
                // 10 MB allocation + write — forces LLC traffic.
                let r = bench::membw::measure_bandwidth(|| {
                    let mut v = vec![0u8; 10 * 1024 * 1024];
                    for i in 0..v.len() { v[i] = (i & 0xff) as u8; }
                    std::hint::black_box(&v);
                });
                match r {
                    Ok(sample) => println!("    ≈ {} via {}",
                        bench::membw::fmt_bytes(sample.bytes),
                        sample.source.as_str()),
                    Err(e) => println!("    Test failed: {}", e),
                }
            } else if cfg!(target_os = "linux") {
                println!("\n  Hint: try `sudo sysctl -w kernel.perf_event_paranoid=1`");
                println!("        uncore_imc events may require CAP_PERFMON.");
            } else {
                println!("\n  Note: memory bandwidth is Linux-only \
                          (perf_event_open + sysfs uncore_imc).");
            }
            Ok(())
        }
        BenchCmd::CallgrindCheck => {
            println!("Valgrind Callgrind cross-platform CPU instructions (Plan 57.H.3):");
            println!("  OS: {}", std::env::consts::OS);
            let avail = bench::callgrind::available();
            println!("  valgrind in PATH: {}",
                if avail { "yes ✓" } else { "no ✗" });
            if avail {
                if let Some(v) = bench::callgrind::version_string() {
                    println!("  Version: {}", v);
                }
            } else if cfg!(target_os = "linux") {
                println!("  Install: sudo apt-get install valgrind  / dnf install valgrind");
            } else if cfg!(target_os = "macos") {
                println!("  Install: brew install --HEAD valgrind");
            } else {
                println!("  Note: Valgrind does not support Windows. Use the perf_event_open path");
                println!("        (Linux), or install WSL for valgrind on Windows.");
            }
            Ok(())
        }
        BenchCmd::Callgrind { binary, args, cache_sim, workdir, out } => {
            let opts = bench::callgrind::CallgrindOpts {
                binary: &binary,
                args: &args,
                workdir: workdir.as_deref(),
                out_file: None,
                cache_sim,
            };
            let r = bench::callgrind::measure(opts)?;
            println!("callgrind {}:", binary.display());
            println!("  Instructions (Ir): {}", r.instructions);
            if let Some(v) = r.i1_misses {
                println!("  I1 misses:         {}", v);
            }
            if let Some(v) = r.d1_misses {
                println!("  D1 misses:         {}", v);
            }
            if let Some(v) = r.ll_misses {
                println!("  LL misses:         {}", v);
            }
            println!("  Raw output: {}", r.raw_output_path.display());
            if let Some(p) = out {
                let json = serde_json::json!({
                    "format_version": "1",
                    "kind": "callgrind-result",
                    "binary": binary.to_string_lossy(),
                    "instructions": r.instructions,
                    "i1_misses": r.i1_misses,
                    "d1_misses": r.d1_misses,
                    "ll_misses": r.ll_misses,
                });
                std::fs::write(&p, serde_json::to_string_pretty(&json)?)
                    .map_err(|e| anyhow!("write JSON {}: {:#}", p.display(), e))?;
                eprintln!("wrote callgrind JSON to {}", p.display());
            }
            Ok(())
        }
        BenchCmd::Hyperfine { specs, warmup, samples, timeout_secs, workdir, out } => {
            let mut parsed_specs = Vec::with_capacity(specs.len());
            for s in &specs {
                parsed_specs.push(bench::hyperfine::HyperfineSpec::parse(s)?);
            }
            let opts = bench::hyperfine::HyperfineOpts {
                specs: parsed_specs,
                warmup_runs: warmup,
                samples,
                timeout_secs,
                workdir,
            };
            let benches = bench::hyperfine::run(opts)?;
            // Always print terminal table.
            let sampling = bench::repro::SamplingMeta {
                warmup_ns: 0, target_ns: 0,
                samples: samples as u64, time_budget_ns: 0,
            };
            let meta = bench::repro::collect("hyperfine", sampling);
            print!("{}", bench::report::terminal_report(&meta, &benches, should_use_color()));
            if let Some(p) = out {
                bench::hyperfine::write_json(&benches, &p)?;
                eprintln!("wrote JSON to {}", p.display());
            }
            Ok(())
        }
        BenchCmd::Calibrate { runs, out } => {
            let n = bench::noise::calibrate(&runs)?;
            n.save(&out)?;
            eprintln!("calibration: saved to {} (suite noise={:.2}%, {} benches)",
                out.display(), n.suite_noise_pct, n.per_bench.len());
            for (name, noise_pct) in &n.per_bench {
                eprintln!("  {:<40} noise={:.2}%", name, noise_pct);
            }
            Ok(())
        }
        BenchCmd::HistoryAdd { result, branch, push, remote, dry_run } => {
            let repo = find_repo_root()?;
            let branch = resolve_history_branch(&branch);
            let opts = bench::history::HistoryAddOpts {
                result_json: &result,
                branch,
                repo: &repo,
                push,
                remote,
                dry_run,
            };
            let exit = bench::history::add(opts)?;
            if exit != 0 { std::process::exit(exit); }
            Ok(())
        }
        BenchCmd::HistorySquash { before_date, branch, push, remote, dry_run } => {
            let repo = find_repo_root()?;
            let branch = resolve_history_branch(&branch);
            let before_unix = parse_date_to_unix(&before_date)?;
            let exit = bench::history::squash(&repo, &branch, before_unix,
                push, &remote, dry_run)?;
            if exit != 0 { std::process::exit(exit); }
            Ok(())
        }
        BenchCmd::HistoryList { branch } => {
            let repo = find_repo_root()?;
            let branch = resolve_history_branch(&branch);
            let entries = bench::history::list(&repo, &branch)?;
            if entries.is_empty() {
                println!("(no entries in branch `{}`)", branch);
            } else {
                println!("{:<14}  {:<16}  filename", "timestamp", "sha");
                for e in &entries {
                    println!("{:<14}  {:<16}  {}", e.timestamp_unix,
                        e.git_sha, e.filename);
                }
                println!("\n{} total entries", entries.len());
            }
            Ok(())
        }
        BenchCmd::Dashboard { history_branch, out, max_entries, echarts_url } => {
            let repo = find_repo_root()?;
            let history_branch = resolve_history_branch(&history_branch);
            let opts = bench::dashboard::DashboardOpts {
                repo: &repo,
                history_branch,
                out_dir: &out,
                max_entries,
                echarts_url,
            };
            let exit = bench::dashboard::generate(opts)?;
            if exit != 0 { std::process::exit(exit); }
            Ok(())
        }
    }
}

/// Plan 57.F.1: `nova bench remote ...` dispatcher.
fn cmd_bench_remote(sub: BenchRemoteCmd) -> Result<()> {
    use bench::remote::{RemotesFile, RemoteConfig, run_distributed};

    // Resolve config path with subcommand-provided override.
    fn load(explicit: Option<&Path>) -> Result<RemotesFile> {
        let path = RemotesFile::resolve_path(explicit)
            .ok_or_else(|| anyhow!(
                "cannot resolve remotes config path (set --config or \
                 $NOVA_BENCH_REMOTES, or set $HOME/$USERPROFILE)"))?;
        if !path.exists() {
            bail!("remotes config not found at {} \
                   (create it or pass --config)", path.display());
        }
        let f = RemotesFile::load_or_default(&path);
        for err in &f.parse_errors {
            eprintln!("warning: {}: {:#}", path.display(), err);
        }
        Ok(f)
    }

    match sub {
        BenchRemoteCmd::List { config } => {
            let f = load(config.as_deref())?;
            if f.remotes.is_empty() {
                println!("(no remotes configured)");
                return Ok(());
            }
            println!("{:<20}  {:<30}  {:<12}  {:<6}  repo",
                "name", "host", "user", "port");
            println!("{:<20}  {:<30}  {:<12}  {:<6}  ----",
                "----", "----", "----", "----");
            for r in &f.remotes {
                let port = r.ssh_port.map(|p| p.to_string())
                    .unwrap_or_else(|| "22".to_string());
                println!("{:<20}  {:<30}  {:<12}  {:<6}  {}",
                    r.name, r.host, r.user, port, r.repo);
            }
            println!("\n{} remote(s)", f.remotes.len());
            Ok(())
        }
        BenchRemoteCmd::Ping { name, config } => {
            let f = load(config.as_deref())?;
            let r = f.find(&name)
                .ok_or_else(|| anyhow!("remote `{}` not found", name))?;
            eprintln!("ping {} ({}@{}) ...", r.name, r.user, r.host);
            r.ping()?;
            println!("OK: {} reachable", r.name);
            Ok(())
        }
        BenchRemoteCmd::Run { bench, remotes, gather_into, sha, config } => {
            let f = load(config.as_deref())?;
            if f.remotes.is_empty() {
                bail!("no remotes configured — cannot run distributed");
            }
            // Resolve selector → list of &RemoteConfig.
            let selected: Vec<&RemoteConfig> = if remotes == "all" {
                f.remotes.iter().collect()
            } else {
                let mut out = Vec::new();
                for name in remotes.split(',').map(|s| s.trim())
                                            .filter(|s| !s.is_empty()) {
                    let r = f.find(name)
                        .ok_or_else(|| anyhow!("remote `{}` not found", name))?;
                    out.push(r);
                }
                if out.is_empty() {
                    bail!("--remotes resolved to empty set");
                }
                out
            };
            let bench_str = bench.to_string_lossy().to_string();
            eprintln!("nova bench remote run: {} bench={} → {}",
                selected.len(), bench_str, gather_into.display());
            let results = run_distributed(&selected, sha.as_deref(),
                &bench_str, &gather_into);
            // Summary + non-zero exit if any failure.
            let mut failures = 0;
            println!("\nResults:");
            for (name, res) in &results {
                match res {
                    Ok(path) => println!("  ✓ {:<20}  {}", name, path.display()),
                    Err(e) => {
                        println!("  ✗ {:<20}  ERROR: {}", name, e);
                        failures += 1;
                    }
                }
            }
            println!("\n{}/{} succeeded",
                results.len() - failures, results.len());
            if failures > 0 { std::process::exit(2); }
            Ok(())
        }
    }
}

/// Plan 57.E.5: short ISO timestamp YYYY-MM-DD HH:MM для anomaly output.
fn chrono_iso_short(secs: u64) -> String {
    // Reuse repro::ReproMeta::timestamp_iso8601 logic (Howard Hinnant alg).
    let z = (secs / 86400) as i64;
    let h = (secs % 86400) / 3600;
    let m = (secs % 3600) / 60;
    let z_adj = z + 719468;
    let era = if z_adj >= 0 { z_adj } else { z_adj - 146096 } / 146097;
    let doe = (z_adj - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m_cal = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m_cal <= 2 { y + 1 } else { y } as i32;
    format!("{:04}-{:02}-{:02} {:02}:{:02}", year, m_cal, d, h, m)
}

/// Plan 57.D.4: resolve "auto" → bench::history::default_branch()
/// (NOVA_BENCH_RUNNER_ID-aware). Иначе return as-is.
fn resolve_history_branch(s: &str) -> String {
    if s == "auto" { bench::history::default_branch() } else { s.to_string() }
}

/// Plan 57.C.6: parse YYYY-MM-DD to unix timestamp (UTC midnight).
/// Inverse of unix_to_ymdhms (Howard Hinnant alg).
fn parse_date_to_unix(s: &str) -> Result<u64> {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 3 {
        return Err(usage_err(format!("expected YYYY-MM-DD, got `{}`", s)));
    }
    let y: i64 = parts[0].parse()
        .map_err(|_| usage_err(format!("invalid year: {}", parts[0])))?;
    let m: u64 = parts[1].parse()
        .map_err(|_| usage_err(format!("invalid month: {}", parts[1])))?;
    let d: u64 = parts[2].parse()
        .map_err(|_| usage_err(format!("invalid day: {}", parts[2])))?;
    if m < 1 || m > 12 || d < 1 || d > 31 {
        return Err(usage_err(format!("invalid date: {}", s)));
    }
    // Howard Hinnant (inverse of unix_to_ymdhms).
    let yp = if m <= 2 { y - 1 } else { y };
    let era = if yp >= 0 { yp } else { yp - 399 } / 400;
    let yoe = (yp - era * 400) as u64;  // [0, 399]
    let mu = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mu + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_since_epoch = era * 146097 + (doe as i64) - 719468;
    Ok((days_since_epoch * 86400) as u64)
}

/// True if terminal output should be colorized. Mirrors existing color
/// detection — see ColorMode in main(). For bench subcommands мы вызываем
/// эту утилиту до сложного command dispatch parsing.
fn should_use_color() -> bool {
    if std::env::var("NO_COLOR").is_ok() { return false; }
    if let Ok(v) = std::env::var("CI") { if !v.is_empty() { return false; } }
    if let Ok(v) = std::env::var("TERM") { if v == "dumb" { return false; } }
    // Pessimistic — на Windows ConPTY часто работает, но безопаснее false.
    std::env::var("CLICOLOR_FORCE").map(|v| !v.is_empty()).unwrap_or(false)
        || std::io::IsTerminal::is_terminal(&std::io::stdout())
}

fn contracts_parse_file(file: &std::path::Path) -> Result<nova_codegen::ast::Module> {
    let src = std::fs::read_to_string(file)
        .map_err(|e| anyhow!("cannot read {}: {:#}", file.display(), e))?;
    let tokens = nova_codegen::lexer::lex(&src)
        .map_err(|d| anyhow!("{}", d.message))?;
    let mut parser = nova_codegen::parser::Parser::new(tokens);
    parser.parse_module().map_err(|d| anyhow!("{}", d.message))
}

fn cmd_contracts_list(file: &std::path::Path) -> Result<()> {
    let module = contracts_parse_file(file)?;
    let mut items = Vec::new();
    for item in &module.items {
        if let nova_codegen::ast::Item::Fn(fd) = item {
            if fd.contracts.is_empty() { continue; }
            let contracts: Vec<serde_json::Value> = fd.contracts.iter().enumerate().map(|(i, c)| {
                serde_json::json!({
                    "id": i,
                    "kind": format!("{:?}", c.kind).to_lowercase(),
                    "span": { "start": c.span.start, "end": c.span.end }
                })
            }).collect();
            items.push(serde_json::json!({
                "fn": fd.name,
                "verify_mode": format!("{:?}", fd.verify_mode).to_lowercase(),
                "trusted": fd.is_trusted,
                "contracts": contracts
            }));
        }
    }
    let out = serde_json::json!({
        "schema": "nova-contracts-diag/v1",
        "file": file.display().to_string(),
        "module": module.name.join("."),
        "functions": items
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}

fn cmd_contracts_verify(file: &std::path::Path, backend: Option<&str>) -> Result<()> {
    if let Some(b) = backend {
        std::env::set_var("NOVA_SMT_BACKEND", b);
    }
    let module = contracts_parse_file(file)?;
    // Run type-check pass to populate types (needed for verify).
    let report = nova_codegen::verify::verify_module(&module);
    let mut diagnostics = Vec::new();
    for (fn_name, span) in &report.proven {
        diagnostics.push(serde_json::json!({
            "kind": "proven",
            "fn": fn_name,
            "span": { "start": span.start, "end": span.end }
        }));
    }
    for diag in &report.warnings {
        diagnostics.push(serde_json::json!({
            "kind": "warning",
            "message": diag.message,
            "span": { "start": diag.span.start, "end": diag.span.end }
        }));
    }
    for diag in &report.errors {
        diagnostics.push(serde_json::json!({
            "kind": "error",
            "message": diag.message,
            "span": { "start": diag.span.start, "end": diag.span.end }
        }));
    }
    let out = serde_json::json!({
        "schema": "nova-contracts-diag/v1",
        "file": file.display().to_string(),
        "module": module.name.join("."),
        "proven_count": report.proven.len(),
        "warning_count": report.warnings.len(),
        "error_count": report.errors.len(),
        "diagnostics": diagnostics
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    if !report.errors.is_empty() {
        return Err(anyhow!("{} contract error(s)", report.errors.len()));
    }
    Ok(())
}

fn cmd_contracts_suggest(file: &std::path::Path, fn_name: &str) -> Result<()> {
    let module = contracts_parse_file(file)?;
    let fd = module.items.iter().find_map(|item| {
        if let nova_codegen::ast::Item::Fn(f) = item {
            if f.name == fn_name { return Some(f); }
        }
        None
    }).ok_or_else(|| anyhow!("function `{}` not found in {}", fn_name, file.display()))?;

    let mut suggestions = Vec::new();
    if fd.contracts.is_empty() {
        // Generate basic stub suggestions based on return type.
        if let Some(rt) = &fd.return_type {
            let rt_str = format!("{rt:?}");
            if rt_str.contains("Bool") {
                suggestions.push("ensures result == true || result == false");
            } else if rt_str.contains("Int") {
                suggestions.push("requires true");
                suggestions.push("ensures result >= 0");
            }
        }
        if suggestions.is_empty() {
            suggestions.push("requires true");
            suggestions.push("ensures true");
        }
    }

    let out = serde_json::json!({
        "schema": "nova-contracts-diag/v1",
        "fn": fn_name,
        "has_contracts": !fd.contracts.is_empty(),
        "suggestions": suggestions
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}

fn cmd_contracts_counterexample(file: &std::path::Path, fn_name: &str, contract_id: usize) -> Result<()> {
    let module = contracts_parse_file(file)?;
    let report = nova_codegen::verify::verify_module(&module);
    // Find error for this fn + contract_id.
    let msg = report.errors.iter()
        .find(|d| d.message.contains(&format!("`{fn_name}`")))
        .map(|d| d.message.clone())
        .unwrap_or_else(|| format!("no counterexample found for `{fn_name}` contract {contract_id}"));
    let out = serde_json::json!({
        "schema": "nova-contracts-diag/v1",
        "fn": fn_name,
        "contract_id": contract_id,
        "counterexample": msg
    });
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}

// ---------- entry point ----------

/// Точка входа: запускаем всё в потоке с увеличенным стеком (64 MiB).
///
/// AST-обходы (parser, type-checker, codegen emit) взаимно рекурсивны
/// через expr ↔ block ↔ stmt. На Windows стек главного потока по
/// умолчанию мал — для глубоко вложенных выражений и больших модулей
/// (особенно в debug-сборке) этого недостаточно. Spawn с explicit
/// stack_size — тот же паттерн, что в `nova-codegen/src/main.rs`.
fn main() -> ExitCode {
    // План 252 Ф.2: процесс `nova` — ОДИН прогон компиляции, поэтому снимок
    // дерева исходников снимается один раз и дальше неизменен (решение
    // владельца 2026-08-09: правка исходников посреди сборки согласованности
    // не даёт в любом случае, а посделочная сверка отпечатка её не создаёт).
    // Резидентные режимы снимок снимают заново на каждой итерации — см.
    // `cmd_doc_watch`; `nova-lsp` — отдельный бинарь, он его не включает.
    nova_codegen::source_index::enable_snapshot();
    std::thread::Builder::new()
        .name("nova-main".to_string())
        .stack_size(64 * 1024 * 1024)
        .spawn(run_catching)
        .expect("spawn main thread")
        .join()
        .unwrap_or(ExitCode::FAILURE)
}

/// Окно p401b-p67-class (реестр 221.1 №401, "ПЕРЕОТКРЫТ"): outer panic
/// boundary. Wraps [`run`] in `catch_unwind` so a panic that escapes EVERY
/// inner per-unit catcher (`nova_codegen::test_runner`'s `catch_unit_panic`,
/// wrapping each compile-unit's `codegen_to_c` during a `nova test <dir>`
/// batch) still terminates the process with the SAME `exit(101)` convention
/// as before this window — the `exit()` call itself just moved HERE from the
/// panic hook below, so the hook can stay silent (see
/// `catching_panic_active`) when an inner catcher on the SAME thread is
/// about to handle the panic instead of letting it kill the whole process.
/// Byte-identical outcome for every path that has no inner catcher (`nova
/// build` on one file, `nova check`, or a panic anywhere the flag is never
/// set): hook prints the banner, panic unwinds all the way up, caught here,
/// `exit(101)`.
fn run_catching() -> ExitCode {
    match std::panic::catch_unwind(run) {
        Ok(code) => code,
        Err(_) => {
            // Hook already printed "nova: internal error ... / This is a bug
            // in nova. Please report it." — this panic escaped every inner
            // catcher (or there wasn't one), so terminate as before.
            std::process::exit(101);
        }
    }
}

fn run() -> ExitCode {
    // Plan 36 R7: guarantee exit=101 on panic (cargo convention, cross-platform).
    // Без этого default Rust panic handler даёт 101 на Unix но 0xC0000409 на Windows.
    // Окно p401b-p67-class: `process::exit` REMOVED from here — moved to
    // `run_catching` above, so a `catch_unwind` up the SAME thread's stack
    // (test_runner.rs's `catch_unit_panic`, per compile-unit) gets a chance
    // to catch the unwind before the process dies. `catching_panic_active()`
    // additionally silences the banner itself when such a catcher is active
    // — the catcher reports the panic as an ordinary compile-error `FAIL`
    // line instead, no "please report a bug" noise for what is usually a
    // missing `import`, not a compiler defect.
    std::panic::set_hook(Box::new(|info| {
        if nova_codegen::test_runner::catching_panic_active() {
            return;
        }
        let msg = info.payload().downcast_ref::<&str>().copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(|s| s.as_str()))
            .unwrap_or("<no message>");
        let loc = info.location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "<unknown>".to_string());
        eprintln!("nova: internal error at {}: {}", loc, msg);
        // Диагностика P67-LEGACY проб (Plan 172.1): под RUST_BACKTRACE=1 печатаем
        // callstack — иначе hook его глотает и caller паникующего сайта неизвестен.
        if std::env::var_os("RUST_BACKTRACE").is_some() {
            eprintln!("{}", std::backtrace::Backtrace::force_capture());
        }
        eprintln!("This is a bug in nova. Please report it.");
    }));

    fn apply_field_cache_cli_flags(cli: &Cli) {
        // Disable flags take precedence — set env var to "0".
        if cli.no_field_cache { std::env::set_var("NOVA_FIELD_CACHE", "0"); }
        if cli.no_field_cache_licm { std::env::set_var("NOVA_FIELD_CACHE_LICM", "0"); }
        if cli.no_field_cache_pure { std::env::set_var("NOVA_FIELD_CACHE_PURE", "0"); }
        if cli.no_field_cache_chain { std::env::set_var("NOVA_FIELD_CACHE_CHAIN", "0"); }
        if cli.no_field_cache_ipa { std::env::set_var("NOVA_FIELD_CACHE_IPA", "0"); }
        // Threshold/cap flags translate to env vars.
        if let Some(n) = cli.field_cache_threshold { std::env::set_var("NOVA_FIELD_CACHE_THRESHOLD", n.to_string()); }
        if let Some(n) = cli.field_cache_licm_threshold { std::env::set_var("NOVA_FIELD_CACHE_LICM_THRESHOLD", n.to_string()); }
        if let Some(n) = cli.field_cache_pure_threshold { std::env::set_var("NOVA_FIELD_CACHE_PURE_THRESHOLD", n.to_string()); }
        if let Some(n) = cli.field_cache_chain_threshold { std::env::set_var("NOVA_FIELD_CACHE_CHAIN_THRESHOLD", n.to_string()); }
        if let Some(n) = cli.field_cache_max { std::env::set_var("NOVA_FIELD_CACHE_MAX", n.to_string()); }
        if let Some(n) = cli.field_cache_licm_max { std::env::set_var("NOVA_FIELD_CACHE_LICM_MAX", n.to_string()); }
        if let Some(n) = cli.field_cache_chain_depth { std::env::set_var("NOVA_FIELD_CACHE_CHAIN_DEPTH", n.to_string()); }
        // V6.3 (2026-06-02): IPA closure iteration cap.
        if let Some(n) = cli.field_cache_ipa_iter { std::env::set_var("NOVA_FIELD_CACHE_IPA_ITER", n.to_string()); }
    }

    let cli = Cli::try_parse().unwrap_or_else(|err| test_flag_error(err).exit());

    // Plan 36 R10: apply --color setting before any output.
    match ColorMode::parse(&cli.color) {
        Ok(mode) => set_color_mode(mode),
        Err(e) => {
            eprintln!("error: {:#}", e);
            return ExitCode::from(2);
        }
    }

    // Plan 123.6.1 (V6.1): translate field-cache CLI flags → env vars
    // so codegen pipeline picks them up. CLI flags override env vars
    // when present.
    apply_field_cache_cli_flags(&cli);
    // D99: one feature set for the parser, the import loader, the build
    // cache key and every child process.
    features_args::apply(&cli.features);

    // Plan 197 (EXPERIMENTAL, --strict-effects): translate to env var, same
    // idiom as the field-cache flags above — `nova-codegen::strict_effects`
    // reads it at check-time (no signature threading through the checker's
    // ~99 `check_module*` call-sites).
    if cli.strict_effects {
        std::env::set_var("NOVA_STRICT_EFFECTS", "1");
    }

    // №437: SMT-верификация ВЫКЛЮЧЕНА по умолчанию, включается `--verify`.
    // Тот же идиом, что у `--strict-effects` выше: флаг → env, читается в
    // `check_module_impl` (не протягиваем сигнатуру через ~99 call-site'ов).
    if cli.verify {
        std::env::set_var("NOVA_VERIFY", "1");
    }

    let result = match cli.cmd {
        Cmd::Check { paths, jobs, quiet, verbose, list, format, include_runtime, skip, explain_cache, telemetry_cache, telemetry_json, telemetry_baseline, telemetry_gate_affected_drop, telemetry_gate_caches_drop, lint } => cmd_check(
            &paths,
            jobs,
            quiet,
            verbose,
            list,
            &format,
            include_runtime,
            &skip,
            explain_cache,
            telemetry_cache,
            telemetry_json,
            telemetry_baseline.as_deref(),
            telemetry_gate_affected_drop,
            telemetry_gate_caches_drop,
            lint,
        ),
        Cmd::Lint { paths, rule, list_rules, include_runtime, skip, quiet, deny } => {
            cmd_lint(&paths, rule.as_deref(), list_rules, include_runtime, &skip, quiet, deny.as_deref())
        }
        Cmd::Run { file } => cmd_run(&file),
        Cmd::Add { name, path, git, tag, branch, rev, version, allow_external_path } => cmd_add(
            &name,
            path.as_deref(),
            git.as_deref(),
            tag.as_deref(),
            branch.as_deref(),
            rev.as_deref(),
            version.as_deref(),
            allow_external_path,
        ),
        Cmd::Update { name, precise } => cmd_update(name.as_deref(), precise.as_deref()),
        Cmd::Info { target, format, diff, fail_on_new } => {
            cmd_info(&target, &format, diff.as_deref(), fail_on_new)
        }
        Cmd::Doc { file, format, json_schema, include_private, run_doc_tests, check, watch, coverage, coverage_threshold, jobs, diff, scrape_examples, strict, mutate_contracts, real_exec, output_dir } => {
            // Plan 45 Ф.24.10: --diff old.json new.json
            // cmd_doc_diff uses process::exit for severity codes; propagate Err.
            if let Some(paths) = diff {
                cmd_doc_diff(&paths[0], &paths[1])
            } else {
            // Plan 45 Ф.23.17: --json-schema works without FILE argument.
            if json_schema && file.is_none() {
                println!("{}", nova_doc_embedded_schema());
                return ExitCode::SUCCESS;
            }
            let path = file.as_deref().unwrap_or_else(|| {
                eprintln!("error: FILE argument required (unless --json-schema)");
                std::process::exit(1);
            });
            cmd_doc(path, &format, json_schema, include_private, run_doc_tests, check, watch, coverage, coverage_threshold, jobs, scrape_examples.as_deref(), strict, mutate_contracts, real_exec, output_dir.as_deref())
            } // else (no --diff)
        }
        Cmd::DocQuery { json_file, query } => cmd_doc_query(&json_file, &query),
        Cmd::DocMcp { file, port } => cmd_doc_mcp(&file, port),
        Cmd::Build { file, output, mode, toolchain, vcvars, clang, timeout, keep_artifacts, mono_depth, contracts } => {
            // Plan 194 A2.1: дефолт `--contracts` по профилю сборки —
            // dev → `checked`, release → `optimized` (в этом атоме оба
            // поведенчески идентичны; см. ContractsMode doc).
            let contracts = contracts.unwrap_or_else(|| {
                if mode == "release" { "optimized".to_string() } else { "checked".to_string() }
            });
            cmd_build(
                &file,
                output.as_deref(),
                &mode,
                &toolchain,
                vcvars.as_deref(),
                clang.as_deref(),
                timeout,
                keep_artifacts,
                mono_depth,
                &contracts,
            )
        }
        Cmd::Test {
            paths, filter, jobs, format, mode, toolchain, vcvars, clang, timeout,
            verbose, quiet, results_file, rerun_failed, retries,
            keep_artifacts, gc,
            list, filter_from, shuffle, skip, mono_depth,
            slow, positive, compile_error, panic, timeout_type, exit, full,
            exclude_slow,
            max_test_ms, report_cc_leaks,
        } => cmd_test(
            &paths,
            filter.as_deref(),
            jobs,
            &format,
            &mode,
            &toolchain,
            vcvars.as_deref(),
            clang.as_deref(),
            timeout,
            verbose,
            quiet,
            results_file.as_deref(),
            rerun_failed,
            retries,
            keep_artifacts,
            gc.as_deref().unwrap_or("boehm"),
            list,
            filter_from.as_deref(),
            shuffle,
            &skip,
            mono_depth,
            slow,
            positive,
            compile_error,
            panic,
            timeout_type,
            exit,
            full,
            exclude_slow,
            max_test_ms,
            report_cc_leaks,
        ),
        Cmd::TestBuild { file, mode, toolchain, vcvars, clang, timeout, keep_artifacts, gc, mono_depth } => cmd_test_build(
            &file,
            &mode,
            &toolchain,
            vcvars.as_deref(),
            clang.as_deref(),
            timeout,
            keep_artifacts,
            gc.as_deref().unwrap_or("boehm"),
            mono_depth,
        ),
        Cmd::RegenRuntime { check } => cmd_regen_runtime(check),
        Cmd::Contracts(sub) => cmd_contracts(sub),
        Cmd::Bench(sub) => cmd_bench(sub),
        Cmd::ConsumeAnalyze { path, format, fail_on_uncovered } => {
            cmd_consume_analyze(&path, &format, fail_on_uncovered)
        }
        Cmd::GcEffectAnalyze { path, format } => {
            cmd_gc_effect_analyze(&path, &format)
        }
        Cmd::GcLayoutAnalyze { path, format } => {
            cmd_gc_layout_analyze(&path, &format)
        }
        Cmd::Daemon(sub) => cmd_daemon(sub),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{} {:#}", bold(&red("error:")), e);
            // Plan 36 R7: usage errors → exit=2, diagnostics → exit=1.
            // Discriminate через downcast UsageError type.
            if e.downcast_ref::<UsageError>().is_some() {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE  // = 1
            }
        }
    }
}

// Only redirect flags rejected by clap. Never scan positional paths or values.
fn test_flag_error(err: clap::Error) -> clap::Error {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    if err.kind() == ErrorKind::UnknownArgument {
        if let Some(ContextValue::String(flag)) = err.get(ContextKind::InvalidArg) {
            let replacement = match flag.as_str() {
                "--include-slow" => "--slow",
                "--slow-only" => "--full",
                _ => return err,
            };
            return clap::Error::raw(ErrorKind::UnknownArgument,
                format!("removed test flag `{flag}`, use `{replacement}` instead\n"));
        }
    }
    err
}

#[test]
fn retired_test_flags() {
    for (old, new) in [("--include-slow", "--slow"), ("--slow-only", "--full")] {
        let err = Cli::try_parse_from(["nova", "test", "spec_tests", old]).err().unwrap();
        assert!(test_flag_error(err).to_string().contains(&format!("use `{new}`")));
        assert!(Cli::try_parse_from(["nova", "test", "spec_tests", new]).is_ok());
        assert!(Cli::try_parse_from(["nova", "test", "--", old]).is_ok());
    }
}

#[cfg(test)]
mod plan03_1_tests {
    use super::insert_dependency;

    #[test]
    fn insert_into_existing_section() {
        let t = "[package]\nname = \"x\"\n[dependencies]\nfoo = { path = \"../foo\" }\n";
        let out = insert_dependency(t, "bar", "{ path = \"../bar\" }").unwrap();
        assert!(out.contains("bar = { path = \"../bar\" }"), "out: {}", out);
        assert!(out.contains("foo = { path = \"../foo\" }"), "foo preserved");
    }

    #[test]
    fn create_section_when_absent() {
        let t = "[package]\nname = \"x\"\n";
        let out = insert_dependency(t, "bar", "{ git = \"u\", tag = \"v1\" }").unwrap();
        assert!(out.contains("[dependencies]"), "section created: {}", out);
        assert!(out.contains("bar = { git = \"u\", tag = \"v1\" }"));
    }

    #[test]
    fn duplicate_is_error() {
        let t = "[dependencies]\nfoo = { path = \"../foo\" }\n";
        assert!(insert_dependency(t, "foo", "{ path = \"../x\" }").is_err());
    }

    #[test]
    fn duplicate_check_scoped_to_dependencies() {
        // Ключ `foo` в [package] не блокирует зависимость `foo`.
        let t = "[package]\nfoo = \"bar\"\n[dependencies]\n";
        let out = insert_dependency(t, "foo", "{ path = \"../foo\" }").unwrap();
        assert!(out.contains("foo = { path = \"../foo\" }"), "out: {}", out);
    }
}

/// №2090: the per-process temp root must survive a sweeper that learned the
/// old prefix, and must be private. The sweeper is played literally — delete
/// everything under the base matching `nova_tests-*` — as the probe scripts of
/// the Vela waves did to live runs.
#[cfg(test)]
mod tmp_root_tests {
    use super::{create_private_root, default_tmp_dir};

    fn base(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let b = std::env::temp_dir().join(format!(
            "nova_tmp_root_test_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&b).unwrap();
        b
    }

    fn file_name(p: &std::path::Path) -> String {
        p.file_name().unwrap().to_string_lossy().into_owned()
    }

    #[test]
    fn root_survives_a_sweeper_of_the_old_prefix() {
        let b = base("sweep");
        // What a live run looked like before: a legacy-named root next to ours.
        std::fs::create_dir(b.join(format!("nova_tests-{}", std::process::id()))).unwrap();
        let root = create_private_root(&b).unwrap();
        let artifact = root.join("t-0");
        std::fs::create_dir_all(&artifact).unwrap();
        std::fs::write(artifact.join("a.c"), "int x;").unwrap();

        // The sweeper: `rm -rf <base>/nova_tests-*`.
        for e in std::fs::read_dir(&b).unwrap() {
            let e = e.unwrap();
            if file_name(&e.path()).starts_with("nova_tests-") {
                std::fs::remove_dir_all(e.path()).unwrap();
            }
        }
        assert_eq!(
            std::fs::read_to_string(artifact.join("a.c")).unwrap(),
            "int x;",
            "the run's root was swept with the legacy-named ones"
        );
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn roots_are_distinct_private_and_unprefixed() {
        let b = base("distinct");
        let a = create_private_root(&b).unwrap();
        let c = create_private_root(&b).unwrap();
        assert_ne!(a, c, "two roots must not be the same directory");
        for r in [&a, &c] {
            let name = file_name(r);
            assert!(
                name.ends_with("-nova_tests") && name.len() == 16 + "-nova_tests".len(),
                "root name must be <random hex>-nova_tests, got {name}"
            );
            assert!(
                !name.starts_with("nova_tests"),
                "a fixed leading prefix is what a sweeper matches"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(r).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700, "root must be private, got {mode:o}");
            }
        }
        // default_tmp_dir: same directory on every call of one process.
        let r1 = default_tmp_dir();
        let r2 = default_tmp_dir();
        assert_eq!(r1, r2, "one process, one root");
        assert!(r1.is_dir(), "the root must exist once returned");
        // This process's own root: ours, and no other test uses it.
        let _ = std::fs::remove_dir_all(&r1);
        std::fs::remove_dir_all(&b).unwrap();
    }

    /// The root of a run is removed when the command goes out of scope, and
    /// is kept whole with `--keep-artifacts`. A panic unwinding through the
    /// frame takes the same path.
    #[test]
    fn root_is_removed_on_exit_and_kept_on_request() {
        let b = base("guard");
        let kept = create_private_root(&b).unwrap();
        std::fs::write(kept.join("unit.c"), "int x;").unwrap();
        {
            let _g = super::TmpRootGuard { path: &kept, keep: true };
        }
        assert!(kept.join("unit.c").is_file(), "keep must keep the artifacts");

        let removed = create_private_root(&b).unwrap();
        std::fs::write(removed.join("unit.c"), "int x;").unwrap();
        let root_copy = removed.clone();
        let result = std::panic::catch_unwind(|| {
            let _g = super::TmpRootGuard { path: &root_copy, keep: false };
            panic!("a failed run");
        });
        assert!(result.is_err(), "the panic must not be swallowed");
        assert!(!removed.exists(), "a panicking run left its root behind");

        let normal = create_private_root(&b).unwrap();
        std::fs::write(normal.join("unit.c"), "int x;").unwrap();
        {
            let _g = super::TmpRootGuard { path: &normal, keep: false };
        }
        assert!(!normal.exists(), "an ordinary run left its root behind");
        std::fs::remove_dir_all(&b).unwrap();
    }
}
