//! Plan 24: cross-platform test runner. Реализует `nova-codegen test-build`
//! и `nova-codegen test-all` — кросс-платформенный аналог `run_tests.ps1`.
//!
//! Pipeline для одного .nv:
//!   1. Парсит D89 EXPECT-маркер из первых 30 строк.
//!   2. Codegen .nv → .c через `CEmitter::emit_module`.
//!   3. Если `EXPECT_COMPILE_ERROR` — проверяет pattern в codegen-error.
//!   4. Иначе компилирует .c → .exe через выбранный toolchain (clang/cl/gcc).
//!   5. Запускает .exe, читает stdout/stderr, exit code.
//!   6. Сравнивает с EXPECT (или с default exit=0).
//!
//! Toolchain detection — кросс-платформенный:
//!   - Windows: Clang (LLVM install), MSVC (через vcvars64.bat), GCC (MSYS).
//!   - Linux/macOS: Clang (system), GCC (system).

use crate::ast;
use crate::codegen::CEmitter;
use crate::manifest;
use crate::parser;
use crate::types;
use anyhow::{anyhow, Result};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// ---------- Окно p401b-p67-class (реестр 221.1 №401, "ПЕРЕОТКРЫТ"): per-unit
// panic containment ----------
//
// A codegen-side internal-error panic (any `panic!` reached during
// `codegen_to_c` — the `[P67-LEGACY]` class among others) used to be fatal to
// the WHOLE `nova test <dir>` process: the CLI's global panic hook
// (`nova-cli/src/main.rs`) called `std::process::exit(101)` unconditionally
// on ANY thread's panic, so one file's gap killed every file queued after it
// — "цена" documented in реестр 221.1 №401. This flag (thread-local: each
// `jobs` worker owns its own) tells that hook "a caller up this SAME thread's
// stack is about to `catch_unwind` around a single compile-unit — stay quiet,
// don't print the misleading 'internal error / please report a bug' banner,
// and don't exit the process; let the panic unwind to that catcher." The
// catcher (below, wrapping the `codegen_to_c` call) reports the panic through
// the EXACT SAME `Result<_, String>` channel `codegen_to_c` already uses for
// ordinary compile errors (`E_FFI_C_NAME_OVERLOAD_CONFLICT` and siblings) —
// so the rest of the per-test pipeline (FAIL reporting, results-file
// writing, batch continuation to the NEXT file) needs zero changes: it
// already handles `Err(String)` from this exact call correctly (verified:
// a genuine syntax error in one file of a batch does NOT stop the batch).
//
// Outside this window (`nova build` on a single file, `nova check`, or any
// panic NOT reached through this wrapped call) the flag stays `false` and
// behavior is BYTE-IDENTICAL to before: hook prints the banner, and the
// outermost `catch_unwind` in `nova-cli::main` exits 101 (same user-visible
// result, only the `exit` call itself moved from the hook to the outer
// catcher so THIS thread-local can intercept it first).
thread_local! {
    static CATCHING_UNIT_PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `nova-cli`'s panic hook (crate boundary: the hook lives in the `nova`
/// binary, this flag lives in the `nova_codegen` library both link against)
/// calls this to decide whether to print the "internal error ... please
/// report it" banner. `true` = a `catch_unwind` up this thread's OWN stack
/// is about to handle the panic as an ordinary per-unit compile failure —
/// suppress the banner (the catcher reports it as a normal `FAIL`/`CC-FAIL`-
/// style line instead, no "please report a bug" noise).
pub fn catching_panic_active() -> bool {
    CATCHING_UNIT_PANIC.with(|f| f.get())
}

/// Run `f` with a per-compile-unit panic net: sets [`catching_panic_active`]
/// for the duration (suppressing the misleading crash banner in the hook),
/// runs `f` under `catch_unwind`, and on a caught panic formats the payload
/// into the SAME `Err(String)` shape `codegen_to_c`'s ordinary compile-error
/// path already returns — so callers need no new match arm. `pub`: also used
/// by `nova-cli`'s `cmd_build` (single-file build path) around
/// `emitter.emit_module_multi_tu(...)`, which already returns
/// `Result<_, String>` for ordinary codegen errors — same reuse, same
/// reasoning, one file instead of a whole batch.
pub fn catch_unit_panic<T>(f: impl FnOnce() -> Result<T, String> + std::panic::UnwindSafe) -> Result<T, String> {
    CATCHING_UNIT_PANIC.with(|flag| flag.set(true));
    let result = std::panic::catch_unwind(f);
    CATCHING_UNIT_PANIC.with(|flag| flag.set(false));
    match result {
        Ok(inner) => inner,
        Err(payload) => {
            let msg = payload.downcast_ref::<&str>().map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "<no panic message>".to_string());
            Err(format!("[INTERNAL-PANIC] {}", msg))
        }
    }
}

// ---------- Plan 26 Ф.1: per-test timeout ----------

/// Запускает `child` и ждёт завершения с timeout. Возвращает:
/// - `Ok(Some(status))` — child завершился до timeout;
/// - `Ok(None)` — timeout, child killed (best-effort).
///
/// Кросс-платформенно через poll-loop `try_wait`. Дёшево (10 ms sleep
/// между опросами), для тестов в диапазоне 100 ms — 60 s overhead < 1%.
/// [M-test-runner-tempdir-race-jobs]: classify a `Command::spawn()` failure
/// as a TRANSIENT Windows exec-lock (worth retrying) vs a genuine error
/// (missing binary, permissions the user actually needs to fix, etc — must
/// fail immediately, never silently retried into a false PASS). Raw OS error
/// codes, not string-matching: `spawn()` failures are OS-level (`CreateFileW`
/// under the hood), carrying no descriptive child-process text to match on
/// (unlike the CC/link retry above, which greps the CHILD's own stdout/
/// stderr). `5` = `ERROR_ACCESS_DENIED`, `32` = `ERROR_SHARING_VIOLATION` —
/// the two codes Windows returns when another process (classically Defender/
/// AV scanning a freshly-written .exe on first execution) holds a
/// conflicting handle for a moment. Pure/pub(crate) so a unit test can feed
/// synthetic `io::Error`s without needing an actual locked file on disk.
pub(crate) fn is_transient_exec_lock_error(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5) | Some(32))
}

/// Стандартный `Command::output()` блокирует вечно если child зависает.
/// Эта функция запускает child + читает stdout/stderr через pipes +
/// убивает по таймауту. Threads нужны потому что piped stdout/stderr
/// надо drain'ить параллельно (full pipe-buffer = deadlock).
pub use nova_driver_support::process::*;

// ---------- D89 EXPECT-маркеры ----------

#[derive(Debug, Clone, PartialEq)]
pub enum ExpectMarker {
    /// codegen error содержит pattern.
    CompileError(String),
    /// C-compiler (cc/clang/cl) error содержит pattern.
    /// Используется для capability-isolation тестов (D91): Nova codegen
    /// успешен, но C-компилятор выдаёт ошибку (no member, undeclared id).
    CcError(String),
    /// exe exit != 0 + stderr содержит pattern.
    RuntimePanic(String),
    /// exit code == N (любой stdout/stderr).
    ExitCode(i32),
    /// stdout содержит pattern (любой exit code).
    Stdout(String),
    /// stderr содержит pattern (любой exit code).
    Stderr(String),
    /// Plan 52 Ф.9: lint warning (от `lints::lint_module`) содержит
    /// pattern. Allows asserting NaN-key, duplicate-map-key, и других
    /// lint выдач, которые не error'ятся и не leak'ятся в stdout/stderr.
    /// Multi-pattern (как Stdout/Stderr) — несколько маркеров OK.
    CompileWarning(String),
    /// №463 (owner review, p463 window, 2026-08-08): `nova lint`'s
    /// CONV_RULES registry (`lints::run_conv_rules`) содержит правило с
    /// этим ID (`W_...` rule id, ТОЧНОЕ совпадение, не substring сообщения)
    /// среди находок. ОТДЕЛЬНЫЙ канал от `CompileWarning` — та сверяется
    /// только с `lints::lint_module` (unconditional AST-lint pass, часть
    /// build/check pipeline), а CONV_RULES (`nova lint`-only опциональный
    /// реестр конвенций) туда НЕ попадает: `nova test` без этого маркера
    /// вообще не вызывал `run_conv_rules` — фикстура на CONV_RULES-правило
    /// не ассертила НИЧЕГО (обнаружено ревью владельца — `EXPECT_LINT_WARNING`
    /// изобретён окном p463 и молча игнорировался раннером, страж
    /// `check-expect-markers.sh` поймал). Multi-pattern (как CompileWarning).
    LintWarning(String),
}

/// №1494: THE reading of a header directive line, shared by every reader of
/// one (`parse_expect`, `detect_test_type`, `parse_timeout_ms`,
/// `parse_smt_backend_requirement`, `parse_alloc_constraint`,
/// `parse_contracts_policy`, `parse_env`): a `//` comment, any indentation
/// before it and any spacing after it, whose BODY is returned for the caller to
/// match a directive name at its START. A directive named inside prose or code
/// is not a directive. Before this each reader had its own: the lane door
/// matched a substring anywhere in the line (№1494) and three readers demanded
/// exactly `// ` -- one marker, read three ways.
pub fn marker_body(line: &str) -> Option<&str> {
    Some(line.trim_start().strip_prefix("//")?.trim_start())
}

/// Enable strict effects for the compilation rooted at this entry file.
fn requests_strict_effects(src: &str) -> bool {
    src.lines()
        .take(30)
        .filter_map(marker_body)
        .any(|body| body.trim_end() == "TEST_STRICT_EFFECTS")
}

/// Require detached fibers to finish within exit grace for this test process.
fn expects_detached_finish(src: &str) -> bool {
    src.lines()
        .take(30)
        .filter_map(marker_body)
        .any(|body| body.trim_end() == "EXPECT_DETACHED_FINISH")
}

/// Парсит D89 EXPECT-маркеры из первых 30 строк.
///
/// Возвращает все маркеры в порядке появления. Несколько маркеров разных
/// типов поддерживаются одновременно (например `EXPECT_RUNTIME_PANIC` +
/// `EXPECT_STDOUT` для тестов где defer fires перед panic).
///
/// Ограничения совместимости: не более одного `COMPILE_ERROR` и не более
/// одного `CC_ERROR` (дублирование этих двух выдаёт warning и берёт первый).
/// `RUNTIME_PANIC`, `STDOUT`, `STDERR`, `EXIT_CODE` — можно несколько,
/// хотя на практике больше одного `RUNTIME_PANIC` или `EXIT_CODE` не имеет
/// смысла (проверяется только один exit-code/panic-pattern).
///
/// **Важно**: non-comment lines пропускаются (`continue`), не прерывают
/// поиск — маркер в строке 5 находится даже если строка 1 = `module foo`.
pub fn parse_expect(src: &str) -> Vec<ExpectMarker> {
    let mut found: Vec<ExpectMarker> = Vec::new();
    for line in src.lines().take(30) {
        let Some(body) = marker_body(line) else { continue };

        let parsed: Option<ExpectMarker> = if let Some(rest) = body.strip_prefix("EXPECT_COMPILE_ERROR") {
            let arg = rest.trim();
            // Empty pattern matches any compile error (same as EXPECT_CC_ERROR behaviour).
            Some(ExpectMarker::CompileError(arg.to_string()))
        } else if let Some(rest) = body.strip_prefix("EXPECT_CC_ERROR") {
            let arg = rest.trim();
            Some(ExpectMarker::CcError(arg.to_string()))
        } else if let Some(rest) = body.strip_prefix("EXPECT_RUNTIME_PANIC") {
            let arg = rest.trim();
            (!arg.is_empty()).then(|| ExpectMarker::RuntimePanic(arg.to_string()))
        } else if let Some(rest) = body.strip_prefix("EXPECT_EXIT_CODE") {
            rest.trim().parse::<i32>().ok().map(ExpectMarker::ExitCode)
        } else if let Some(rest) = body.strip_prefix("EXPECT_STDOUT") {
            let arg = rest.trim();
            (!arg.is_empty()).then(|| ExpectMarker::Stdout(arg.to_string()))
        } else if let Some(rest) = body.strip_prefix("EXPECT_STDERR") {
            let arg = rest.trim();
            (!arg.is_empty()).then(|| ExpectMarker::Stderr(arg.to_string()))
        } else if let Some(rest) = body.strip_prefix("EXPECT_COMPILE_WARNING") {
            // Plan 52 Ф.9: multi-pattern (like Stdout/Stderr) — несколько
            // EXPECT_COMPILE_WARNING могут coexist (например NaN + dup-key
            // в одном литерале).
            let arg = rest.trim();
            (!arg.is_empty()).then(|| ExpectMarker::CompileWarning(arg.to_string()))
        } else if let Some(rest) = body.strip_prefix("EXPECT_LINT_WARNING") {
            // №463: `nova lint` CONV_RULES rule id (точное совпадение,
            // напр. `W_REDUNDANT_PAREN`), multi-pattern как CompileWarning.
            let arg = rest.trim();
            (!arg.is_empty()).then(|| ExpectMarker::LintWarning(arg.to_string()))
        } else {
            None
        };

        if let Some(marker) = parsed {
            // Each marker type is only kept once (first-wins for same type),
            // but different types can coexist.
            // Exception: STDOUT and STDERR can appear multiple times (all patterns checked).
            let is_dup = match &marker {
                ExpectMarker::CompileError(_) => found.iter().any(|m| matches!(m, ExpectMarker::CompileError(_))),
                ExpectMarker::CcError(_)      => found.iter().any(|m| matches!(m, ExpectMarker::CcError(_))),
                ExpectMarker::RuntimePanic(_) => found.iter().any(|m| matches!(m, ExpectMarker::RuntimePanic(_))),
                ExpectMarker::ExitCode(_)     => found.iter().any(|m| matches!(m, ExpectMarker::ExitCode(_))),
                // STDOUT, STDERR, COMPILE_WARNING, LINT_WARNING allow multiple patterns.
                ExpectMarker::Stdout(_) | ExpectMarker::Stderr(_)
                | ExpectMarker::CompileWarning(_) | ExpectMarker::LintWarning(_) => false,
            };
            if is_dup {
                eprintln!(
                    "warning: duplicate D89 EXPECT marker (type already present) — ignoring: {:?}",
                    marker
                );
            } else {
                found.push(marker);
            }
        }
    }
    found
}

// ---------- toolchain detection ----------

pub use nova_driver_support::{bytes_to_string, detect_toolchain, strip_verbatim_prefix, BoehmConfig, BuildOpts, GcKind, GcKindTag, LibuvConfig, Mode, ResolvedFfiConfig, Toolchain, ToolchainOpts, ToolchainPref};
use crate::link_prep::first_missing_ffi_lib;
pub use crate::link_prep::build_missing_vendor_ffi_libs;


/// Поиск исполняемого в `PATH` — кросс-платформенный аналог `which` / `Get-Command`.
fn which(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let exe_name = if cfg!(target_os = "windows") && !name.ends_with(".exe") {
        format!("{}.exe", name)
    } else {
        name.to_string()
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(&exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn find_clang_path(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    if let Some(env_path) = std::env::var_os("NOVA_CLANG") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    if cfg!(target_os = "windows") {
        let candidates = [
            PathBuf::from(r"C:\Program Files\LLVM\bin\clang.exe"),
            PathBuf::from(r"C:\Program Files (x86)\LLVM\bin\clang.exe"),
        ];
        for c in &candidates {
            if c.is_file() {
                return Some(c.clone());
            }
        }
    } else {
        let candidates = [
            PathBuf::from("/usr/bin/clang"),
            PathBuf::from("/usr/local/bin/clang"),
            PathBuf::from("/opt/homebrew/bin/clang"),
        ];
        for c in &candidates {
            if c.is_file() {
                return Some(c.clone());
            }
        }
    }
    which("clang")
}

/// Plan 210 Ф.8 (Go-паритет+, 2026-07-17): runtime feature-probe for C23
/// `#embed`. NOT a version-string check — verified empirically that this is
/// necessary: on THIS machine `clang --version` reports 22.1.5 and `#embed`
/// compiles cleanly; a `docker run ubuntu:24.04` matching GitHub's
/// `ubuntu-latest` (the base `nova-gate.yml`'s `apt-get install clang` runs
/// on) gives clang **18.1.3**, where `#embed` is rejected outright
/// (`error: invalid preprocessing directive`, both `-std=c23` and
/// `-std=c2x` — the preprocessor doesn't recognize the token, this isn't a
/// semantic/type error). Different vendors/platforms number clang
/// differently (Apple clang is a well-known example) — a behavior probe is
/// the only portable answer. Cached process-wide (`OnceLock`) — the probe
/// itself is cheap (`-fsyntax-only`, no object file) but there is no reason
/// to repeat it per-blob or per-file within one compiler invocation.
static EMBED_C23_SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Returns true iff the auto-detected clang can compile a minimal `#embed`
/// probe. `false` for every non-clang toolchain (MSVC/GCC — `#embed` sidecar
/// emission is a clang-only fast path; other toolchains keep the existing
/// hex-array rendering unconditionally) and for any clang that rejects the
/// probe (older clang, or the probe's own I/O failing for any reason —
/// fails closed to the always-correct hex fallback, never fails open).
pub(crate) fn embed_c23_supported() -> bool {
    *EMBED_C23_SUPPORTED.get_or_init(|| {
        let Some(clang) = find_clang_path(None) else {
            return false;
        };
        let probe_dir = std::env::temp_dir().join(format!(
            "nova_embed_c23_probe_{}",
            std::process::id()
        ));
        if std::fs::create_dir_all(&probe_dir).is_err() {
            return false;
        }
        let bin_path = probe_dir.join("p.bin");
        let c_path = probe_dir.join("p.c");
        let ok = std::fs::write(&bin_path, [0x2Au8])
            .and_then(|_| {
                std::fs::write(
                    &c_path,
                    "static const unsigned char p[] = {\n#embed \"p.bin\"\n};\nint _use(void){return p[0];}\n",
                )
            })
            .is_ok();
        let supported = ok
            && Command::new(&clang)
                .arg("-std=c23")
                .arg("-fsyntax-only")
                .arg(&c_path)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        let _ = std::fs::remove_dir_all(&probe_dir);
        supported
    })
}

// ---------- build invocation ----------

/// Возвращает command, готовую к запуску. Для Clang/MSVC на Windows
/// инкапсулирует cmd /c "vcvars && actual-cmd" — иначе headers/libs
/// MSVC SDK недоступны.
/// D471: the C++ driver's name for a given C driver's FILE NAME.
///
/// Only the last path component is ever rewritten -- a directory such as
/// `.../clang-15/bin/` must survive untouched, which is why this takes a stem
/// and not a path. An input that is already a C++ driver is returned unchanged,
/// so calling twice is the same as calling once. Anything unrecognised is
/// returned as-is: guessing at a name we do not know would turn a clear
/// "driver not found" into a confusing "no such file".
/// Registry 221.1 #1061: положить ИСХОДНИК в команду C++-драйвера так, чтобы он
/// остался кодом на C.
///
/// `clang++ foo.c` компилирует `.c` КАК C++ — язык выбирается по имени драйвера, а
/// не по расширению. Подмена драйвера при `[ffi] cxx = true` заведена ради ЛИНКОВКИ
/// (статический C++-архив не несёт своей стандартной библиотеки), и смена языка
/// компиляции была её побочным следствием: C++ отвергает составной литерал C99 и
/// неявные преобразования, которые C делает с предупреждением.
///
/// Почему пара флагов у КАЖДОГО файла, а не один `-x c` в начале: `-x` — это режим
/// до конца командной строки. Поставленный один раз, он захватил `libuv.lib`, и
/// clang начал читать архив как текст (замер окна nova-9c на nova-duckdb). Исходники
/// и библиотеки здесь чередуются, поэтому режим возвращается сразу за файлом.
/// `-x none` возвращает выбор по расширению — для архива это и нужно, а следующий
/// исходник получает свою пару.
pub use nova_driver_support::native_build::*;

mod module_cache;

/// Optimization shared by the object compile and final link of a multi-TU build.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MultiTuLto {
    Full,
    Thin,
    None,
}

impl MultiTuLto {
    fn select(mode: Mode, is_gcc: bool, value: Option<&str>) -> Self {
        if matches!(mode, Mode::Dev) {
            return Self::None;
        }
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("none" | "off") => Self::None,
            Some("full") => Self::Full,
            _ if is_gcc => Self::Full,
            _ => Self::Thin,
        }
    }

    fn flag(self) -> Option<&'static str> {
        match self {
            Self::Full => Some("-flto"),
            Self::Thin => Some("-flto=thin"),
            Self::None => None,
        }
    }
}

#[cfg(target_os = "linux")]
fn clang_can_find_lld(compiler: &Path, env: &[(OsString, OsString)], timeout: Duration) -> bool {
    let mut probe = Command::new(compiler);
    if !env.is_empty() {
        probe.env_clear().envs(env.iter().cloned());
    }
    // Ask the driver so its own installation directory and search path count.
    probe.arg("-print-prog-name=ld.lld");
    run_with_timeout(probe, timeout).is_ok_and(|output| {
        output.status.is_some_and(|status| status.success())
            && std::str::from_utf8(&output.stdout)
                .is_ok_and(|path| path.trim() != "ld.lld" && Path::new(path.trim()).is_file())
    })
}

/// Worker count of the multi-TU compile pool: env `NOVA_MULTI_TU_JOBS`
/// (>= 1), else the number of available cores.
fn multi_tu_jobs() -> usize {
    std::env::var("NOVA_MULTI_TU_JOBS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).max(1))
}

pub fn compile_multi_tu_to_exe(
    tc: &Toolchain,
    opts: &BuildOpts,
    common_h: &str,
    parts: &[String],
    timeout: Duration,
) -> anyhow::Result<PathBuf> {
    let stem = opts.c_file.file_stem().and_then(|s| s.to_str()).unwrap_or("cu");
    let sources: Vec<_> = parts.iter().enumerate()
        .map(|(index, source)| (format!("{stem}_part{index}.c"), source.as_str()))
        .collect();
    compile_translation_units(tc, opts, common_h, &sources, None, timeout)
}

/// Object storage belongs to the build driver. The native compiler supplies
/// the effective compile inputs and the discovered dependency fingerprint.
pub type ModuleObjectAccess<'a> =
    dyn Fn(&str, &[OsString], &str, &str, Option<&Path>) -> Option<PathBuf> + 'a;

pub struct ModuleObjectCache<'a> {
    pub source_root: &'a Path,
    pub access: &'a ModuleObjectAccess<'a>,
}

pub fn compile_program_modules_to_exe(
    tc: &Toolchain,
    opts: &BuildOpts,
    output: &crate::codegen::ProgramModules,
    cache: Option<ModuleObjectCache<'_>>,
    timeout: Duration,
) -> anyhow::Result<PathBuf> {
    let sources: Vec<_> = output.modules.iter()
        .map(|(module, source)| (format!("module-{module}.c"), source.as_str()))
        .collect();
    compile_translation_units(tc, opts, &output.common_h, &sources, cache, timeout)
}

fn compile_translation_units(
    tc: &Toolchain,
    opts: &BuildOpts,
    common_h: &str,
    sources: &[(String, &str)],
    cache: Option<ModuleObjectCache<'_>>,
    timeout: Duration,
) -> anyhow::Result<PathBuf> {
    let is_gcc = matches!(tc, Toolchain::Gcc { .. });
    let (compiler, env): (PathBuf, Vec<(OsString, OsString)>) = match tc {
        Toolchain::Clang { clang, env, .. } => (clang.clone(), env.clone()),
        Toolchain::Gcc { gcc } => (gcc.clone(), vec![]),
        Toolchain::Msvc { .. } => {
            return Err(anyhow!(
                "multi-TU compile+link is not implemented for the MSVC \
                 toolchain yet (Plan 209 Ф.2 remainder) — pass \
                 --toolchain=clang, or set NOVA_MULTI_TU=0"
            ));
        }
    };
    let _ = resolve_gc_or_exit(opts.gc_kind, opts.cg_include, opts.rt_dir, tc.vcvars_path());

    let stem = opts
        .c_file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("cu")
        .to_string();
    let obj_dir = opts.obj_dir;
    std::fs::create_dir_all(obj_dir).map_err(|e| anyhow!("mkdir obj_dir: {:#}", e))?;

    let source_state = cache.as_ref().and_then(|cache| module_cache::ModuleSources::open(cache.source_root).ok());
    let source_dir = source_state.as_ref().map_or(obj_dir, |state| &state.source_dir);
    let common_h_path = source_dir.join(format!("{stem}_common.h"));
    module_cache::write_if_changed(&common_h_path, common_h.as_bytes())
        .map_err(|e| anyhow!("write {}: {:#}", common_h_path.display(), e))?;
    let mut part_paths: Vec<PathBuf> = Vec::with_capacity(sources.len());
    for (name, source) in sources {
        let path = source_dir.join(name);
        module_cache::write_if_changed(&path, source.as_bytes())
            .map_err(|e| anyhow!("write {}: {:#}", path.display(), e))?;
        part_paths.push(path);
    }

    // Plan 174.4: effect-registry size, read from common.h's line 1 (recon-
    // notes.md §1 doc: the marker is ALWAYS moved there by `split_tu`).
    let effect_arg = common_h.lines().next().and_then(|l| effect_count_define_arg_from_line(l, "-D"));
    // Task 377: the runtime is linked from the Plan 218 prebuilt archive,
    // exactly as the single-TU path does (`build_command`). The effect-count
    // define is read off `_common.h` line 1 (the `.c` is never written on
    // this path), so the bucket matches the parts' `-DNOVA_MAX_EFFECT_STORAGES`.
    let rt_archive: Option<RtArchiveConfig> = opts
        .rt_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|repo_root| {
            detect_or_build_rt_archive_with_effect(opts.rt_dir, repo_root, tc, opts, effect_arg.clone())
        });
    let lto = MultiTuLto::select(opts.mode, is_gcc, std::env::var("NOVA_MULTI_TU_LTO").ok().as_deref());
    let nthreads = multi_tu_jobs();

    let march = march_flag();
    // #269 Ф.2: same fallback-aware resolution as `build_command`/
    // `detect_or_build_rt_archive` (see those call sites' comments) — this
    // function has its OWN independent `boehm_cfg` derivation (Plan 209
    // Ф.2 multi-TU path), so it needs the same fix.
    let boehm_cfg = if opts.gc_kind == GcKind::Boehm {
        detect_boehm(opts.cg_include).or_else(|| {
            opts.rt_dir.parent().and_then(|p| p.parent())
                .and_then(|repo_root| detect_or_build_boehm_fallback(opts.rt_dir, repo_root, tc.vcvars_path()))
        })
    } else {
        None
    };
    #[cfg(target_os = "windows")]
    let vcpkg_include = boehm_cfg
        .as_ref()
        .and_then(|c| c.include_dir.clone())
        .unwrap_or_else(|| opts.cg_include.join("vcpkg_installed").join("x64-windows-static").join("include"));
    #[cfg(target_os = "windows")]
    let vcpkg_lib = boehm_cfg
        .as_ref()
        .and_then(|c| c.lib_dir.clone())
        .unwrap_or_else(|| opts.cg_include.join("vcpkg_installed").join("x64-windows-static").join("lib"));

    // ---- shared flags: IDENTICAL for every compile (-c) AND the final
    // link — mirrors build_command's Clang/Gcc arms so per-TU codegen
    // assumptions (target triple, -D defines, section-based DCE) stay
    // uniform across parts + runtime objects (see fn doc, ABI-invariant).
    let mut flags: Vec<String> = Vec::new();
    if !is_gcc && cfg!(target_os = "windows") {
        flags.push("--target=x86_64-pc-windows-msvc".to_string());
    }
    match opts.mode {
        Mode::Dev => {
            flags.push("-O0".into());
            flags.push("-g".into());
            flags.push(if is_gcc { "-w".into() } else { "-Wno-everything".into() });
        }
        Mode::Release => {
            flags.push("-O3".into());
            if let Some(flag) = lto.flag() {
                flags.push(flag.into());
            }
            flags.push(format!("-march={}", march));
            flags.push("-DNDEBUG".into());
            flags.push(if is_gcc { "-w".into() } else { "-Wno-everything".into() });
        }
    }
    // `-march=x86-64-v3` (release) exposes the hardware fused multiply-add, and
    // both compilers' default `-ffp-contract` then folds `a * b + c` into ONE
    // rounded FMA. That value differs by an ulp from the two-rounding result
    // of dev mode and of the constant folder, so the same source expression
    // changed its bits with the optimisation mode (7296 of the first 200000
    // `i` in `1.0 + (i as f64) * 1e-6`, clang and gcc alike). One rounding per
    // written operation, in every mode; dev carries the flag too so both modes
    // stay under the same rule.
    flags.push("-ffp-contract=off".into());
    flags.push("-ffunction-sections".into());
    flags.push("-fdata-sections".into());
    #[cfg(target_os = "windows")]
    flags.push("-Wl,/stack:0x1000000".into());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        flags.push("-fstack-clash-protection".into());
        flags.push("-fstack-protector-strong".into());
        flags.push(LINK_DEAD_CODE_FLAG.into());
    }
    if opts.gc_kind == GcKind::Boehm {
        flags.push("-DNOVA_GC_BOEHM".into());
        flags.push("-DGC_THREADS".into());
    }
    for da in runtime_define_args(opts.runtime, "-D") {
        flags.push(da);
    }
    if let Some(ea) = &effect_arg {
        flags.push(ea.clone());
    }

    // ---- includes (compile-only) ----
    let mut includes: Vec<PathBuf> = vec![opts.cg_include.to_path_buf()];
    let libuv_include = opts.libuv.map(|c| c.include_dir.clone());
    if let Some(inc) = &libuv_include {
        flags.push("-DNOVA_USE_LIBUV=1".into());
        includes.push(inc.clone());
    }
    if let Some(ffi) = opts.ffi {
        for inc in &ffi.include_dirs {
            includes.push(inc.clone());
        }
        for def in ffi_have_defines(ffi) {
            flags.push(format!("-D{}=1", def));
        }
    }
    if opts.gc_kind == GcKind::Boehm {
        #[cfg(target_os = "windows")]
        includes.push(vcpkg_include.clone());
        #[cfg(not(target_os = "windows"))]
        if let Some(cfg) = &boehm_cfg {
            if let Some(inc) = &cfg.include_dir {
                let s = inc.to_string_lossy();
                if !s.starts_with("/usr/include") {
                    includes.push(inc.clone());
                }
            }
        }
    }

    // ---- force-include headers (compile-only: FFI .h shims) ----
    let mut force_includes: Vec<PathBuf> = Vec::new();
    if let Some(ffi) = opts.ffi {
        for shim in &ffi.c_shims {
            let ext = shim.extension().and_then(|s| s.to_str()).unwrap_or("");
            if ext.eq_ignore_ascii_case("h") {
                force_includes.push(shim.clone());
            }
        }
    }

    // ---- "compile once" extra sources: runtime .c + libuv eventloop +
    // FFI .c shims. Compiled to `.o` exactly once (not once
    // per part) — no regression vs. the single-TU path, which also only
    // ever compiled these once.
    // Inline runtime objects are the `NOVA_RT_ARCHIVE=0` fallback only
    // (archive disabled or its build failed). They carry the same defines
    // the archive build gives them; without `-D_GNU_SOURCE` glibc hides
    // `dl_iterate_phdr`/`Dl_info` and `runtime.c` does not compile at all.
    let rt_sources: Vec<PathBuf> = vec![
        opts.rt_dir.join(opts.gc_kind.alloc_c_name()),
        opts.rt_dir.join("effects.c"),
        opts.rt_dir.join("fibers.c"),
        opts.rt_dir.join("fiber_arena.c"),
        opts.rt_dir.join("fiber_arena_win.c"),
        opts.rt_dir.join("fiber_stats.c"),
        opts.rt_dir.join("runtime.c"),
        opts.rt_dir.join("driver.c"),
        opts.rt_dir.join("typeid.c"),
        opts.rt_dir.join("segv_diag.c"),
    ];
    let mut extra_sources: Vec<PathBuf> = Vec::new();
    if rt_archive.is_none() {
        extra_sources.extend(rt_sources.iter().cloned());
    }
    if let Some(libuv) = opts.libuv {
        if rt_archive.is_none() {
            extra_sources.push(opts.rt_dir.join("net.c"));
            extra_sources.push(opts.rt_dir.join("fs.c"));
            // Plan 265 Ф.1: process.c — std/os subprocess backend, same libuv gate.
            extra_sources.push(opts.rt_dir.join("process.c"));
            // eventloop.c is inside the archive when the archive is active.
            extra_sources.push(libuv.eventloop_src.clone());
        }
    }
    if let Some(ffi) = opts.ffi {
        for shim in &ffi.c_shims {
            let ext = shim.extension().and_then(|s| s.to_str()).unwrap_or("");
            if ext.eq_ignore_ascii_case("c") {
                extra_sources.push(shim.clone());
            }
        }
    }

    let cache_scan = crate::perf_timer::PerfTimer::new("module-cache-scan");
    let toolchain = source_state.as_ref()
        .and_then(|_| module_cache::compiler_fingerprint(&compiler, &env, timeout));
    let mut dependency_hashes = module_cache::DependencyHashes::default();
    let mut cached_objects = Vec::new();
    let mut pending_dependencies = std::collections::HashMap::new();
    let mut jobs = Vec::with_capacity(part_paths.len() + extra_sources.len());
    let module_count = part_paths.len();
    let mut compile_flags: Vec<OsString> = flags.iter().map(OsString::from).collect();
    for include in &includes {
        compile_flags.extend(["-I".into(), include.as_os_str().to_owned()]);
    }
    for include in &force_includes {
        compile_flags.extend(["-include".into(), include.as_os_str().to_owned()]);
    }
    let dependency_profile = source_state.as_ref().zip(toolchain.as_deref())
        .and_then(|(state, toolchain)| state.dependency_profile(toolchain, &compile_flags).ok());
    for (index, (src, (name, source))) in part_paths.into_iter().zip(sources).enumerate() {
        let obj = obj_dir.join(name).with_extension("o");
        if let (Some(cache), Some(profile), Some(toolchain)) = (&cache, &dependency_profile, &toolchain) {
            let depfile = profile.join(name).with_extension("d");
            let mut effective_flags = compile_flags.clone();
            effective_flags.push(src.as_os_str().to_owned());
            if let Some(cached) = dependency_hashes.fingerprint(&depfile, &src)
                .and_then(|deps| (cache.access)(source, &effective_flags, toolchain, &deps, None))
            {
                cached_objects.push((index, cached));
                continue;
            }
            pending_dependencies.insert(obj.clone(), (depfile, *source, effective_flags));
        }
        jobs.push((index, src, obj, false));
    }
    drop(cache_scan);
    for (index, src) in extra_sources.into_iter().enumerate() {
        let base = src.file_stem().and_then(|s| s.to_str()).unwrap_or("rt");
        let obj = obj_dir.join(format!("{base}_{index}.o"));
        jobs.push((module_count + index, src, obj, true));
    }
    if cache.is_some() {
        eprintln!("nova: reusing {} of {} module objects", cached_objects.len(), module_count);
    }

    // ---- parallel compile: a shared work QUEUE over `nthreads` workers
    // (task 377; was a static contiguous partition, which idled cores
    // whenever chunk costs were uneven — parts differ by whole seconds).
    #[cfg(target_os = "linux")]
    let link_threads = nthreads.min((jobs.len() + cached_objects.len()).max(1));
    let nthreads = nthreads.min(jobs.len());
    let _t_compile = crate::perf_timer::PerfTimer::new("c-compile-parts");
    let mut compile_results;
    {
        let compiler_ref = &compiler;
        let env_ref = &env;
        let flags_ref = &flags;
        let includes_ref = &includes;
        let force_includes_ref = &force_includes;
        let queue = std::sync::Mutex::new(jobs.into_iter().collect::<std::collections::VecDeque<_>>());
        let results = std::sync::Mutex::new(Vec::new());
        let dependencies = &pending_dependencies;
        std::thread::scope(|scope| {
            for _ in 0..nthreads {
                scope.spawn(|| loop {
                    let next = {
                        let mut q = queue.lock().unwrap_or_else(|p| p.into_inner());
                        q.pop_front()
                    };
                    let (index, src, obj, needs_gnu) = match next {
                        Some(j) => j,
                        None => break,
                    };
                    #[cfg(target_os = "windows")]
                    let job_flags = flags_ref.clone();
                    #[cfg(not(target_os = "windows"))]
                    let job_flags = {
                        let mut flags = flags_ref.clone();
                        if needs_gnu {
                            flags.push("-D_GNU_SOURCE".to_string());
                        }
                        flags
                    };
                    #[cfg(target_os = "windows")]
                    let _ = needs_gnu;
                    let mut cmd = if is_gcc {
                        gcc_compile_obj_cmd(compiler_ref, &job_flags, includes_ref, force_includes_ref, &src, &obj)
                    } else {
                        clang_compile_obj_cmd(compiler_ref, env_ref, &job_flags, includes_ref, force_includes_ref, &src, &obj)
                    };
                    if dependencies.contains_key(&obj) {
                        cmd.args(["-MD", "-MT", "nova", "-MF"]).arg(obj.with_extension("d"));
                    }
                    let r = run_with_timeout(cmd, timeout);
                    if let Ok(mut out) = results.lock() {
                        out.push((index, src, obj, r));
                    }
                });
            }
        });
        compile_results = results.into_inner().unwrap_or_default();
    }
    // Stable link order: parts in index order, then the "once" sources.
    compile_results.sort_by_key(|result| result.0);

    // Any compile failure (incl. spawn error / timeout) fails the whole
    // build — report the first one with its captured output.
    for (_, src, _obj, r) in &compile_results {
        match r {
            Ok(out) if out.status.map(|s| s.success()).unwrap_or(false) => {}
            Ok(out) => {
                let stderr = bytes_to_string(&out.stderr);
                let stdout = bytes_to_string(&out.stdout);
                let detail = if stderr.is_empty() { stdout } else { stderr };
                let reason = if out.status.is_none() {
                    format!("compiler timed out after {:.1}s", timeout.as_secs_f64())
                } else {
                    // 975: та же площадка на пути многофайловой сборки.
                    let sig = out.status.map(|st| signal_note(&st)).unwrap_or_default();
                    format!("compiler error ({}){}:\n{}", src.display(), sig, detail.trim())
                };
                return Err(anyhow!("{}", reason));
            }
            Err(e) => return Err(anyhow!("spawn compiler ({}): {:#}", src.display(), e)),
        }
    }

    if let (Some(cache), Some(toolchain)) = (&cache, &toolchain) {
        for (_, src, obj, _) in &compile_results {
            if let Some((saved_depfile, source, flags)) = pending_dependencies.get(obj) {
                let depfile = obj.with_extension("d");
                if let Some(deps) = dependency_hashes.fingerprint(&depfile, src) {
                    if (cache.access)(source, flags, toolchain, &deps, Some(obj)).is_some() {
                        if let Ok(bytes) = std::fs::read(&depfile) {
                            let _ = module_cache::write_if_changed(saved_depfile, &bytes);
                        }
                    }
                }
            }
        }
    }

    // ---- link: same `flags` + every `.o` + libs (mirrors build_command's
    // tail — objects, then GC, then libuv, then FFI) ----
    drop(_t_compile);
    let _t_link = crate::perf_timer::PerfTimer::new("c-link");
    let mut link = Command::new(&compiler);
    if !env.is_empty() {
        link.env_clear().envs(env.iter().cloned());
    }
    for f in &flags {
        if !f.is_empty() {
            link.arg(f);
        }
    }
    #[cfg(target_os = "linux")]
    if lto == MultiTuLto::Thin && clang_can_find_lld(&compiler, &env, timeout) {
        link.arg("-fuse-ld=lld");
        link.arg(format!("-Wl,--threads={link_threads}"));
    }
    // Apple ld uses its native LTO support. Clang targeting MSVC needs
    // lld-link for LLVM bitcode, with its own COFF driver options.
    #[cfg(target_os = "windows")]
    if !is_gcc && lto != MultiTuLto::None {
        link.arg("-fuse-ld=lld");
    }
    link.arg("-o").arg(opts.exe_file);
    // Objects first, THEN the archive (same order as `build_command`): a
    // static archive is scanned once and yields only members that satisfy
    // symbols already undefined at that point — listed first it resolves
    // nothing and every runtime reference is left undefined.
    let mut objects = cached_objects;
    objects.extend(compile_results.into_iter().map(|(index, _, obj, _)| (index, obj)));
    objects.sort_by_key(|(index, _)| *index);
    for (_, obj) in objects {
        link.arg(obj);
    }
    if let Some(cfg) = &rt_archive {
        link.arg(&cfg.lib_file);
    }
    if opts.gc_kind == GcKind::Boehm {
        #[cfg(target_os = "windows")]
        {
            link.arg("-L").arg(&vcpkg_lib);
            link.arg("-lgc");
            // #269 Ф.2: conditional on existing — see build_command's
            // matching comment for the full rationale.
            if vcpkg_lib.join("atomic_ops.lib").is_file() {
                link.arg("-latomic_ops");
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Some(cfg) = &boehm_cfg {
                if let Some(lib) = &cfg.lib_dir {
                    link.arg("-L").arg(lib);
                }
            }
            link.arg("-lgc");
            #[cfg(target_os = "linux")]
            link.arg("-lpthread");
        }
    }
    if let Some(libuv) = opts.libuv {
        #[cfg(target_os = "windows")]
        {
            link.arg(&libuv.lib_file);
            for syslib in LIBUV_WIN_SYSLIBS {
                link.arg(format!("-l{}", syslib.replace(".lib", "")));
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            #[cfg(target_os = "linux")]
            link.arg("-Wl,--start-group");
            link.arg(&libuv.lib_file);
            for syslib in LIBUV_UNIX_SYSLIBS {
                link.arg(syslib);
            }
            #[cfg(target_os = "linux")]
            link.arg("-Wl,--end-group");
        }
    }
    if let Some(ffi) = opts.ffi {
        for dir in &ffi.lib_dirs {
            link.arg("-L").arg(dir);
        }
        for lib in &ffi.libs {
            link.arg(format!("-l{}", lib));
        }
    }
    let link_out = run_with_timeout(link, timeout).map_err(|e| anyhow!("spawn linker: {:#}", e))?;
    drop(_t_link);
    let link_ok = link_out.status.map(|s| s.success()).unwrap_or(false);
    if !link_ok {
        let stderr = bytes_to_string(&link_out.stderr);
        let stdout = bytes_to_string(&link_out.stdout);
        let detail = if stderr.is_empty() { stdout } else { stderr };
        let reason = if link_out.status.is_none() {
            format!("linker timed out after {:.1}s", timeout.as_secs_f64())
        } else {
            // 975: linker killed by a signal (OOM on the two-core CI runner) left
            // `detail` empty and this message silent about the cause -- same shape
            // as the run path fixed earlier.
            let sig = link_out.status.map(|st| signal_note(&st)).unwrap_or_default();
            format!("linker error{}:\n{}", sig, detail.trim())
        };
        return Err(anyhow!("{}", reason));
    }
    Ok(opts.exe_file.to_path_buf())
}

// ---------- Plan 27 Ф.6 / Б.2-Б.7: AllocConstraint + helper parsers ----------

/// Из заголовка теста: `// ALLOC_REQUIRES boehm` / `// ALLOC_EXCLUDES malloc`.
#[derive(Debug, Clone, Copy)]
pub enum AllocConstraint { None, Requires(GcKindTag), Excludes(GcKindTag) }

impl AllocConstraint {
    pub fn allows(self, gc: GcKindTag) -> bool {
        match self {
            AllocConstraint::None => true,
            AllocConstraint::Requires(t) => gc == t,
            AllocConstraint::Excludes(t) => gc != t,
        }
    }
}

/// Причина пропуска теста.
#[derive(Debug, Clone)]
pub enum SkipReason {
    AllocBackend { constraint: AllocConstraint, actual: GcKindTag },
    /// Plan 33 V1: тест требует конкретный SMT backend
    /// (через `// REQUIRES_SMT_BACKEND z3`), но активный backend другой.
    SmtBackend { required: String, actual: String },
    /// [M-runner-testless-units-main-impl]: юнит без единого `test "..."`
    /// блока и без явного `fn main()` — `nova_fn_main_impl` в этом случае
    /// codegen НЕ эмитит (см. emit_main_wrapper/emit_nova_main в
    /// codegen/emit_c.rs), поэтому cc/link упал бы `undefined symbol:
    /// nova_fn_main_impl` несмотря на то что codegen (.nv → .c) прошёл
    /// успешно. Компиляция уже проверена — SKIP вместо CC-FAIL, cc/link/run
    /// не выполняются (дешевле оборвать сразу после codegen).
    NoEntryPoint,
    /// Plan 193 Ф.2 gap-1 (03.1 [ffi] libs detect-and-degrade): a declared
    /// `[ffi] libs` entry has an explicit `lib_dirs` search path, but the
    /// platform lib file was not found in any of them. Degrades to SKIP
    /// instead of a hard CC/link-FAIL — mirrors the retired built-in
    /// MbedtlsConfig/BrotliConfig graceful-degrade contract (missing native
    /// lib → never a hard link error), generalized to generic `[ffi] libs`.
    FfiLibNotFound { lib: String, searched: Vec<PathBuf> },
    /// [M-trap-tests-silent-skip-default-lane]: file was discovered but its
    /// lane (`EXPECT_*` type, or `_slow` suffix) isn't in the active
    /// `TestSelection` — see [`LaneExclusion`]. Synthesized directly by
    /// `run_all` for `walk_nv_selected_ex`'s `excluded` list (no codegen/cc/
    /// run attempted — cheaper than a real SKIP and, unlike the silent drop
    /// this replaces, always shows up as one `SKIP <path> # …` row).
    LaneExcluded { lane: &'static str, hint: &'static str },
}

impl SkipReason {
    fn description(&self) -> String {
        match self {
            SkipReason::AllocBackend { constraint, actual } => match constraint {
                AllocConstraint::Requires(t) => format!(
                    "requires gc={} but running with gc={}", t.as_str(), actual.as_str()
                ),
                AllocConstraint::Excludes(t) => format!(
                    "excluded for gc={} (running with gc={})", t.as_str(), actual.as_str()
                ),
                AllocConstraint::None => "skipped (no constraint — bug)".to_string(),
            },
            SkipReason::SmtBackend { required, actual } => format!(
                "requires NOVA_SMT_BACKEND={} but running with {}",
                required, actual,
            ),
            SkipReason::NoEntryPoint =>
                "no test blocks and no fn main() — nothing to link/run (compiled OK)".to_string(),
            SkipReason::FfiLibNotFound { lib, searched } => format!(
                "[ffi] lib `{}` not found in lib_dirs ({})",
                lib,
                searched.iter().map(|p| p.display().to_string())
                    .collect::<Vec<_>>().join(", "),
            ),
            SkipReason::LaneExcluded { lane, hint } => format!(
                "{} lane — requires {}", lane, hint,
            ),
        }
    }
}

/// Plan 33 V1: `// REQUIRES_SMT_BACKEND <name>`. Тест выполняется
/// только когда активный backend (`NOVA_SMT_BACKEND` env var, default
/// `trivial`) совпадает с указанным именем.
pub fn parse_smt_backend_requirement(src: &str) -> Option<String> {
    for line in src.lines().take(30) {
        let Some(t) = marker_body(line) else { continue };
        if let Some(rest) = t.strip_prefix("REQUIRES_SMT_BACKEND") {
            let name = rest.trim();
            if !name.is_empty() {
                return Some(name.to_ascii_lowercase());
            }
        }
    }
    None
}

/// Активный backend, как его читает `VerificationPipeline::from_env`.
fn active_smt_backend() -> String {
    std::env::var("NOVA_SMT_BACKEND")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "trivial".to_string())
}

/// Читает первые 30 строк файла и ищет `// ALLOC_REQUIRES <tag>` или
/// `// ALLOC_EXCLUDES <tag>`. Возвращает AllocConstraint::None если маркер не найден.
pub fn parse_alloc_constraint(src: &str) -> AllocConstraint {
    for line in src.lines().take(30) {
        let Some(t) = marker_body(line) else { continue };
        if let Some(rest) = t.strip_prefix("ALLOC_REQUIRES") {
            if let Some(tag) = GcKindTag::parse(rest) {
                return AllocConstraint::Requires(tag);
            }
        } else if let Some(rest) = t.strip_prefix("ALLOC_EXCLUDES") {
            if let Some(tag) = GcKindTag::parse(rest) {
                return AllocConstraint::Excludes(tag);
            }
        }
    }
    AllocConstraint::None
}

/// Reads a positive executable timeout from `// EXPECT_TIMEOUT_MS <N>`
/// in the first 30 lines.
pub fn parse_timeout_ms(src: &str) -> Option<Duration> {
    for line in src.lines().take(30) {
        let Some(t) = marker_body(line) else { continue };
        if let Some(rest) = t.strip_prefix("EXPECT_TIMEOUT_MS") {
            if let Ok(ms) = rest.trim().parse::<u64>() {
                if ms > 0 {
                    return Some(Duration::from_millis(ms));
                }
            }
        }
    }
    None
}

/// Plan 194 A2.1 (замена Plan 140 Ф.2 / D24 amend): per-fixture директива
/// `// CONTRACTS checked|optimized|verified` в первых 30 строках. Override
/// codegen build-policy режима **для этого фикстура** — позволяет
/// регрессионным фикстурам проверять конкретный режим в обычном `test-all`
/// прогоне без отдельной CLI-команды. Legacy `off`/`enforce` keywords
/// больше НЕ распознаются (флаг `off` убран атомом A2.1 целиком; `enforce`
/// переименован в `checked` без alias — конвенция «чище убрать»,
/// см. атом-заметку). Возвращает `None`, если директивы нет (используется
/// build-policy из opts) — старые `// CONTRACTS off`/`// CONTRACTS enforce`
/// в непереехавших фикстурах молча игнорируются (fallback на opts default).
pub fn parse_contracts_policy(src: &str) -> Option<ast::ContractsMode> {
    for line in src.lines().take(30) {
        let Some(body) = marker_body(line) else { continue };
        let Some(rest) = body.strip_prefix("CONTRACTS") else {
            continue;
        };
        // Требуем whitespace-разделитель, чтобы не матчить `CONTRACTSX`.
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            continue;
        }
        match rest.trim() {
            "checked" => return Some(ast::ContractsMode::Checked),
            "optimized" => return Some(ast::ContractsMode::Optimized),
            _ => continue,
        }
    }
    None
}

/// Plan 83.1 Ф.2: парсит директивы `// ENV NAME=VALUE` из первых 30
/// строк файла. Каждая выставляет переменную окружения **только** для
/// шага запуска тестового исполняемого файла (не для codegen/компиляции
/// C — те детерминированы по исходнику). Несколько директив допустимы.
///
/// Формат строгий: `// ENV` + whitespace + `NAME=VALUE`. `NAME` не может
/// быть пустым; `VALUE` может (тогда переменная задаётся пустой строкой).
/// Используется для тестов рантайм-конфигурации — например
/// `NOVA_MAXPROCS` (Plan 83.1).
pub fn parse_env(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in src.lines().take(30) {
        let Some(body) = marker_body(line) else { continue };
        let Some(rest) = body.strip_prefix("ENV") else {
            continue;
        };
        // Требуем разделитель после `ENV`, чтобы не матчить `ENVOTHER=...`.
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            continue;
        }
        let rest = rest.trim();
        if let Some(eq) = rest.find('=') {
            let key = rest[..eq].trim();
            let val = rest[eq + 1..].trim();
            if !key.is_empty() {
                out.push((key.to_string(), val.to_string()));
            }
        }
    }
    out
}

// ---------- Plan 26 Ф.6: Outcome — typed test result ----------

/// Результат одного теста. Production-grade: typed stages вместо
/// 12-вариантного enum'а. Один источник правды для label/detail/JSON.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// Тест прошёл. `detail` опционален — обычно «», но для negative-
    /// тестов содержит контекстную метку вроде «(negative)» / «(stdout)».
    /// `captured_stdout/stderr` заполняются только при Verbosity::Verbose.
    /// `retries` — количество повторных попыток до успеха (0 = с первой).
    Pass {
        detail: String,
        elapsed: Duration,
        captured_stdout: Option<String>,
        captured_stderr: Option<String>,
        retries: u32,
    },
    /// Не прошёл. `stage` указывает на этап провала.
    Fail { stage: Stage, elapsed: Duration },
    /// A compiler or test process exceeded its timeout and was killed.
    Timeout { elapsed: Duration, child_elapsed: Duration },
    /// Пропущен из-за AllocConstraint несоответствия (Plan 27 Ф.6).
    Skipped { reason: SkipReason, elapsed: Duration },
}

/// Этап на котором тест упал. Структурно: `Codegen`/`Cc`/`Run` —
/// инфраструктура; `Expectation` — несоответствие D89 EXPECT-маркеру.
#[derive(Debug, Clone)]
pub enum Stage {
    /// Codegen .nv → .c упал (для тестов БЕЗ EXPECT_COMPILE_ERROR).
    Codegen { error: String },
    /// .c сгенерирован, но cc (clang/cl/gcc) упал.
    Cc { error: String },
    /// Exe запустился, но exit != 0 (для тестов БЕЗ EXPECT-маркера).
    Run { error: String },
    /// Codegen эмитнул `.c` но файл отсутствует на диске (codegen bug).
    NoCFile,
    /// EXPECT-маркер не выполнен: codegen прошёл хотя ожидался error,
    /// или runtime не упал/упал не так как ожидалось.
    Expectation { mismatch: ExpectMismatch },
}

/// Конкретный mismatch EXPECT-маркера. Один-к-одному с `ExpectMarker`,
/// плюс «succeeded when fail expected» варианты.
#[derive(Debug, Clone)]
pub enum ExpectMismatch {
    /// `EXPECT_COMPILE_ERROR <pat>`, но codegen succeeded.
    NoCompileError { expected_pat: String },
    /// `EXPECT_COMPILE_ERROR <pat>`, codegen упал но без pat.
    WrongCompileMsg { expected_pat: String, got: String },
    /// Plan 262 Part Б (owner decision 2026-08-09): `// nova:expect E_CODE
    /// -- reason` found and `E_CODE` DID occur in the compile error, but on
    /// a DIFFERENT line than `entry.line + 1` (the line right after the
    /// comment) — the precise failure mode the pin exists to catch (see
    /// `m510_vec_generic_bracket_sugar_turbofish_neg` postmortem in
    /// `lints::parse_nova_expect_comments` doc comment).
    WrongCompileLine { expected_pat: String, expected_line: usize, got_line: Option<usize>, got: String },
    /// `EXPECT_CC_ERROR <pat>`, но CC succeeded.
    NoCcError { expected_pat: String },
    /// `EXPECT_CC_ERROR <pat>`, CC упал но без pat.
    WrongCcMsg { expected_pat: String, got: String },
    /// `EXPECT_RUNTIME_PANIC <pat>`, но exit=0.
    NoPanic { expected_pat: String },
    /// `EXPECT_RUNTIME_PANIC <pat>`, exit!=0 но без pat.
    WrongPanic { expected_pat: String, got: String },
    /// `EXPECT_EXIT_CODE <N>`, но exit != N.
    WrongExit { expected: i32, got: i32 },
    /// `EXPECT_STDOUT <pat>` не найден.
    WrongStdout { expected_pat: String, got: String },
    /// `EXPECT_STDERR <pat>` не найден.
    WrongStderr { expected_pat: String, got: String },
    /// Plan 52 Ф.9: `EXPECT_COMPILE_WARNING <pat>` не найден среди lints.
    WrongCompileWarning { expected_pat: String, got: String },
    /// №463: `EXPECT_LINT_WARNING <rule_id>` не найден среди находок
    /// `nova lint` CONV_RULES-реестра (`lints::run_conv_rules`).
    WrongLintWarning { expected_pat: String, got: String },
}

impl Outcome {
    pub fn is_pass(&self) -> bool {
        matches!(self, Outcome::Pass { .. })
    }

    pub fn is_skipped(&self) -> bool {
        matches!(self, Outcome::Skipped { .. })
    }

    /// Plan 26 Ф.17 #1: override elapsed для retry cumulative-time.
    /// Per-attempt run_one() имеет свой start; в JSON/JUnit summary
    /// нужно показать **общее** время от первого attempt до последнего.
    pub fn with_elapsed(self, elapsed: Duration) -> Self {
        match self {
            Outcome::Pass { detail, captured_stdout, captured_stderr, retries, .. } =>
                Outcome::Pass { detail, elapsed, captured_stdout, captured_stderr, retries },
            Outcome::Fail { stage, .. } => Outcome::Fail { stage, elapsed },
            Outcome::Timeout { child_elapsed, .. } => Outcome::Timeout { elapsed, child_elapsed },
            Outcome::Skipped { reason, .. } => Outcome::Skipped { reason, elapsed },
        }
    }

    /// Записывает retry count в Pass. На не-Pass вариантах — no-op.
    pub fn with_retries(self, retries: u32) -> Self {
        match self {
            Outcome::Pass { detail, elapsed, captured_stdout, captured_stderr, .. } =>
                Outcome::Pass { detail, elapsed, captured_stdout, captured_stderr, retries },
            other => other,
        }
    }

    /// Короткий лейбл для табличного output'а.
    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Pass { .. } => "PASS",
            Outcome::Timeout { .. } => "TIMEOUT",
            Outcome::Skipped { .. } => "SKIP",
            Outcome::Fail { stage, .. } => match stage {
                Stage::Codegen { .. } => "CODEGEN-FAIL",
                Stage::Cc { .. } => "CC-FAIL",
                Stage::Run { .. } => "RUN-FAIL",
                Stage::NoCFile => "NO-C-FILE",
                Stage::Expectation { mismatch } => match mismatch {
                    ExpectMismatch::NoCompileError { .. } => "NEG-NO-ERROR",
                    ExpectMismatch::WrongCompileMsg { .. } => "NEG-WRONG-MSG",
                    ExpectMismatch::WrongCompileLine { .. } => "NEG-WRONG-LINE",
                    ExpectMismatch::NoCcError { .. } => "NEG-NO-CC-ERROR",
                    ExpectMismatch::WrongCcMsg { .. } => "NEG-WRONG-CC-MSG",
                    ExpectMismatch::NoPanic { .. } => "NEG-NO-PANIC",
                    ExpectMismatch::WrongPanic { .. } => "NEG-WRONG-PANIC",
                    ExpectMismatch::WrongExit { .. } => "NEG-WRONG-EXIT",
                    ExpectMismatch::WrongStdout { .. } => "NEG-WRONG-STDOUT",
                    ExpectMismatch::WrongStderr { .. } => "NEG-WRONG-STDERR",
                    ExpectMismatch::WrongCompileWarning { .. } => "NEG-WRONG-WARN",
                    ExpectMismatch::WrongLintWarning { .. } => "NEG-WRONG-LINT-WARN",
                },
            },
        }
    }

    /// Детальная human-readable строка (для table output + FAIL summary).
    pub fn detail(&self) -> String {
        match self {
            Outcome::Pass { detail, .. } => detail.clone(),
            Outcome::Timeout { child_elapsed, .. } => format!("killed after {}ms", child_elapsed.as_millis()),
            Outcome::Skipped { reason, .. } => reason.description(),
            Outcome::Fail { stage, .. } => match stage {
                Stage::Codegen { error } | Stage::Cc { error } | Stage::Run { error } => {
                    // §1: не обрезать диагностику так агрессивно, чтобы скрыть суть — длинные
                    // обёртки (folder-module 'import resolution: in entry-folder peer (<длинный path>):
                    // <file>:<line>: <inner>') съедали 400 симв на path, пряча сам <inner>. 1500 даёт
                    // path×2 + реальную ошибку.
                    error.chars().take(1500).collect()
                }
                Stage::NoCFile => String::new(),
                Stage::Expectation { mismatch } => mismatch.detail(),
            },
        }
    }

    pub fn elapsed(&self) -> Duration {
        match self {
            Outcome::Pass { elapsed, .. }
            | Outcome::Fail { elapsed, .. }
            | Outcome::Timeout { elapsed, .. }
            | Outcome::Skipped { elapsed, .. } => *elapsed,
        }
    }
}

impl ExpectMismatch {
    fn detail(&self) -> String {
        match self {
            ExpectMismatch::NoCompileError { expected_pat } => format!(
                "expected `// EXPECT_COMPILE_ERROR {}` but codegen succeeded",
                expected_pat
            ),
            ExpectMismatch::WrongCompileMsg { expected_pat, got } => {
                let snippet: String = got.chars().take(120).collect();
                format!("expected pattern '{}' not found in: {}", expected_pat, snippet)
            }
            ExpectMismatch::WrongCompileLine { expected_pat, expected_line, got_line, got } => {
                match got_line {
                    Some(line) => format!(
                        "`nova:expect {expected_pat}` pinned to line {expected_line}, but an unmatched diagnostic has that pattern on line {line}"
                    ),
                    None => {
                        let snippet: String = got.chars().take(120).collect();
                        format!(
                            "missing pinned diagnostic `{expected_pat}` at line {expected_line}; compiler output starts with: {snippet}"
                        )
                    }
                }
            }
            ExpectMismatch::NoPanic { expected_pat } => format!(
                "expected `// EXPECT_RUNTIME_PANIC {}` but exe succeeded (exit=0)",
                expected_pat
            ),
            ExpectMismatch::WrongPanic { expected_pat, got } => {
                let snippet: String = got.chars().take(120).collect();
                format!("expected panic pattern '{}' not found in: {}", expected_pat, snippet)
            }
            ExpectMismatch::WrongExit { expected, got } => {
                format!("expected exit code {}, got {}", expected, got)
            }
            ExpectMismatch::WrongStdout { expected_pat, got } => {
                let snippet: String = got.chars().take(120).collect();
                format!("expected stdout pattern '{}' not found in: {}", expected_pat, snippet)
            }
            ExpectMismatch::WrongStderr { expected_pat, got } => {
                let snippet: String = got.chars().take(120).collect();
                format!("expected stderr pattern '{}' not found in: {}", expected_pat, snippet)
            }
            ExpectMismatch::NoCcError { expected_pat } => format!(
                "expected `// EXPECT_CC_ERROR {}` but CC succeeded",
                expected_pat
            ),
            ExpectMismatch::WrongCcMsg { expected_pat, got } => {
                let snippet: String = got.chars().take(120).collect();
                format!("expected CC error pattern '{}' not found in: {}", expected_pat, snippet)
            }
            ExpectMismatch::WrongCompileWarning { expected_pat, got } => {
                let snippet: String = got.chars().take(120).collect();
                format!("expected compile warning pattern '{}' not found in lint output: {}",
                    expected_pat, snippet)
            }
            ExpectMismatch::WrongLintWarning { expected_pat, got } => {
                let snippet: String = got.chars().take(200).collect();
                format!("expected `nova lint` rule '{}' not found among CONV_RULES findings: {}",
                    expected_pat, snippet)
            }
        }
    }
}

/// Backward-compat alias чтобы старые call-sites внутри тестов работали.
/// Постепенно убрать; на момент Plan 26 main.rs использует `Outcome` напрямую.
pub type Status = Outcome;

pub struct TestBuildOpts<'a> {
    pub nv_file: &'a Path,
    pub toolchain: &'a Toolchain,
    pub mode: Mode,
    pub cg_include: &'a Path,
    pub rt_dir: &'a Path,
    pub tmp_dir: &'a Path,
    pub display: &'a str,
    pub keep_artifacts: bool,
    /// Plan 22 F2: libuv config. После detect_or_build_libuv всегда Some(_)
    /// в normal flow — failure → process exit. Option сохранён для
    /// API gradual transition / test mocks.
    pub libuv: Option<&'a LibuvConfig>,
    /// Timeout for each native compiler or linker invocation, and the default
    /// for the test executable. `EXPECT_TIMEOUT_MS` overrides only the executable.
    pub timeout: Duration,
    /// Plan 27 Ф.1: GC backend. Propagates to BuildOpts → build_command.
    pub gc_kind: GcKind,
    /// Plan 27 Б.3: verbosity — при Verbose захватываем stdout/stderr PASS.
    pub verbosity: Verbosity,
    /// Plan 48 Ф.7.6: optional monomorphization-depth override (`--mono-depth=N`).
    /// `None` = use codegen default (env var NOVA_MONO_DEPTH or 500).
    pub mono_depth: Option<usize>,
    /// Plan 83.1 Ф.5: бюджет NOVA_MAXPROCS для тестового subprocess'а.
    /// `nova test` гоняет тест-файлы как `workers` параллельных
    /// процессов; без бюджета каждый M:N-тест с auto-detect (`init(0)`)
    /// поднял бы NumCPU worker'ов → NumCPU² потоков суммарно. Бюджет =
    /// max(1, NumCPU/workers) держит общее число worker-потоков ≈ NumCPU.
    /// Применяется к шагу запуска exe; `// ENV NOVA_MAXPROCS=...` его
    /// переопределяет (для тестов, проверяющих сам NOVA_MAXPROCS).
    /// Explicit `runtime.init(n>0)` тоже бьёт env (D136). `None` — не
    /// выставлять.
    pub maxprocs_budget: Option<u32>,
    /// Plan 194 A2.1 (замена Plan 140 Ф.2 / D24 amend `contracts_off: bool`):
    /// build-policy режим (`checked`/`optimized`/`verified`). Legacy `off`
    /// убран — недоказанные контракты проверяются в debug И release под
    /// всеми тремя значениями. Default `Checked`.
    pub contracts_mode: ast::ContractsMode,
    /// [M-standalone-out-of-tree-interp-sb-typedef]: the project root and
    /// resolved std-source-root for THIS `nova test`/`nova test-build`
    /// invocation — already resolved once by the caller (CWD-based
    /// `find_repo_root()` + `resolve_std_path`, see `nova-cli::resolve_paths`),
    /// mirroring what `nova build` (`cmd_build`) already threads through to
    /// `resolve_imports_inline`/`resolve_embeds`. `codegen_to_c` uses these
    /// directly instead of re-deriving a repo root from `nv_file`'s own
    /// filesystem location (`find_repo_root_from`) — that per-file walk
    /// returns `None` for any `.nv` file living outside the project tree
    /// (e.g. a `%TEMP%` probe file), which silently skipped ALL cross-file
    /// import resolution including the implicit `std.prelude` auto-import —
    /// so prelude-only types like `StringBuilder` (interpolation lowering's
    /// hand-synthesized `Nova_StringBuilder_*` calls, Plan 109/D179) never
    /// entered the module and their C typedef/bodies were never emitted.
    pub repo: &'a Path,
    pub stdlib_dir: &'a Path,
}

/// Plan 26 Ф.2: unique tmp subdir per test. Хеш от display даёт
/// воспроизводимый, но collision-resistant id. Решает:
/// 1. State leakage между тестами (AV-handle hold, leftover .obj).
/// 2. Возможность parallel execution (Ф.3) — каждый worker в своей
///    директории, no races.
fn test_subdir(global_tmp: &Path, display: &str) -> PathBuf {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hasher;
    let mut h = DefaultHasher::new();
    h.write(display.as_bytes());
    // 64-bit hash в hex; collision probability ~2^-32 для 130 тестов.
    global_tmp.join(format!("t-{:016x}", h.finish()))
}

/// Plan 26 Ф.16 #1: RAII guard для tmp subdirectory. Cleanup
/// гарантирован на любом return-path (включая panic), не только
/// на single happy-path в конце `run_one`. Mimics `tempfile::TempDir`
/// design без extra dep.
///
/// `keep` field — escape hatch для `--keep-artifacts`: при true
/// cleanup пропускается.
struct TempSubdir {
    path: PathBuf,
    keep: bool,
}

impl TempSubdir {
    fn new(path: PathBuf, keep: bool) -> std::io::Result<Self> {
        std::fs::create_dir_all(&path)?;
        Ok(TempSubdir { path, keep })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempSubdir {
    fn drop(&mut self) {
        if !self.keep {
            // best-effort cleanup; ошибки игнорируем (AV-handle leaks
            // одиночно безопасны — next run re-create'ит через hash).
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// Запустить codegen + cc + run + check для одного .nv.
/// Production-grade: per-test isolation + timeout. Возвращает `Outcome`.
/// Plan 169.1 Ф.1: `split_out` receives (compile_ms, run_ms) split timing
/// when the native build or executable stage finishes, including timeouts.
pub fn run_one(opts: &TestBuildOpts, split_out: &mut (u128, u128)) -> Outcome {
    *split_out = (0, 0);
    let start = Instant::now();
    let src = match std::fs::read_to_string(opts.nv_file) {
        Ok(s) => s,
        Err(e) => {
            return Outcome::Fail {
                stage: Stage::Codegen { error: format!("read: {:#}", e) },
                elapsed: start.elapsed(),
            }
        }
    };

    // [A-S1 mutclock-regress]: folder-module CUs (Plan 169.1 Ф.8) pick the
    // ALPHABETICALLY-FIRST peer as `opts.nv_file` (walk_nv_filtered_ex above:
    // "Первый файл (по алфавиту) — entry") — for `core.nv` + `core_test.nv`
    // that's `core.nv` (`.` < `_` in ASCII), which typically carries NO
    // header directives (the directives live on the peer that actually
    // declares the `test "..."` blocks, e.g. `core_test.nv`'s
    // `// ENV NOVA_MAXPROCS=1` / `// ENV NOVA_AUTOARM=0`). Every marker
    // parse below (`parse_env`/`parse_alloc_constraint`/
    // `parse_smt_backend_requirement`/`parse_timeout_ms`/`parse_expect`)
    // scans only `src` (the entry file) — a directive living on a
    // non-entry peer was silently dropped, never applied to the run step.
    // Concretely: `std/src/testing/handlers` (core.nv/core_test.nv)'s
    // `NOVA_AUTOARM=0` escape hatch never reached the test exe's env, so
    // the mut_clock auto-idle-advance concurrent-sleep test ran under the
    // default-armed M:N runtime instead of the cooperative bootstrap path
    // its ordering guarantee depends on (nova_vclock_alive_count/
    // nova_vclock_park_until, fibers.h) — non-deterministic spawn-order
    // firing instead of deadline-order (core_test.nv "конкурентные sleep
    // будятся в порядке дедлайна" / "часы после конкурентных sleep").
    // Fix: gather header directives from same-module peer files (sharing
    // `opts.nv_file`'s directory + `module X` declaration, same predicate
    // `is_folder_module_dir` already uses) as SEPARATE marker-scan sources
    // — codegen/compile still use `src`/`path` unchanged (peer merge for
    // compilation already happens correctly via
    // `resolve_imports_inline_ex(..., include_test_peers=true)` further
    // below); this only widens what the CHEAP pre-compile marker scan sees.
    // Kept as a `Vec` of whole per-file sources (NOT concatenated into one
    // string) — every `parse_*` below does its own `.lines().take(30)` on
    // its input, so concatenating first would let the entry file's own 30
    // lines crowd out a peer's directives past that combined offset;
    // calling each `parse_*` once per source and merging RESULTS avoids
    // that entirely.
    let marker_srcs = collect_marker_sources(&src, opts.nv_file);

    // Plan 27 Ф.6: AllocConstraint — check before any build work.
    let alloc_constraint = marker_srcs
        .iter()
        .map(|s| parse_alloc_constraint(s))
        .find(|c| !matches!(c, AllocConstraint::None))
        .unwrap_or(AllocConstraint::None);
    if !alloc_constraint.allows(opts.gc_kind.tag()) {
        return Outcome::Skipped {
            reason: SkipReason::AllocBackend {
                constraint: alloc_constraint,
                actual: opts.gc_kind.tag(),
            },
            elapsed: start.elapsed(),
        };
    }

    // Plan 33 V1: REQUIRES_SMT_BACKEND — skip если активный backend
    // не совпадает с тем, который тест ожидает (Z3-only / trivial-only).
    if let Some(required) = marker_srcs.iter().find_map(|s| parse_smt_backend_requirement(s)) {
        let actual = active_smt_backend();
        if actual != required {
            return Outcome::Skipped {
                reason: SkipReason::SmtBackend { required, actual },
                elapsed: start.elapsed(),
            };
        }
    }

    // A header marker overrides only the test executable timeout.
    let run_timeout = marker_srcs
        .iter()
        .find_map(|s| parse_timeout_ms(s))
        .unwrap_or(opts.timeout);

    // Plan 83.1 Ф.2: per-test env vars (// ENV NAME=VALUE) — applied to
    // the run step only. Merged across every marker source (entry + same-
    // module peers); later sources win on key collision (peer directives
    // are expected to be the specific/authoritative ones — see fn doc on
    // `collect_marker_sources`).
    let env_vars: Vec<(String, String)> = {
        let mut merged: Vec<(String, String)> = Vec::new();
        for s in &marker_srcs {
            for (k, v) in parse_env(s) {
                if let Some(existing) = merged.iter_mut().find(|(ek, _)| *ek == k) {
                    existing.1 = v;
                } else {
                    merged.push((k, v));
                }
            }
        }
        merged
    };

    // Plan 27 Б.3: capture stdout/stderr на PASS при --verbose.
    let verbose = matches!(opts.verbosity, Verbosity::Verbose);

    // Реестр №942(а): МАРКЕРЫ СОДЕРЖИМОГО (`EXPECT_STDOUT`/`EXPECT_STDERR`) берутся
    // ТОЛЬКО с entry-файла, все остальные — со всех пиров модуля, как и раньше.
    //
    // Расширение сбора на пиров (`collect_marker_sources`) сделано ради директив
    // вроде `// ENV ...`, живущих на том пире, который объявляет тесты
    // ([A-S1 mutclock-regress]), и это верно. Но вместе с ними поехали и маркеры
    // содержимого — а они не директива, они ВЕРДИКТ: по D89 у теста с таким
    // маркером «любой exit code OK», проверяется только вывод. Приехав с пира,
    // такой маркер объявлял этим тестом ВЕСЬ compile unit, и провал любого
    // `test`-блока переставал что-либо значить: харнесс печатал `FAIL:` и выходил
    // ненулевым кодом, а прогон записывался PASS.
    //
    // ЗАМЕР 2026-09-05: в `spec_tests/conformance` шесть таких пиров, и они
    // обесценивали 6207 `assert` в 1168 файлах. Носители: заведомо ложное
    // утверждение в `append_as_slice.nv` и в фикстуре, написанной под это
    // специально, — мега-CU в обоих случаях давал `PASS: 901 FAIL: 0`.
    //
    // ПОЧЕМУ НЕ «СУДИТЬ ПО КОДУ ВОЗВРАТА» — это была первая редакция фикса, и она
    // ПРОТИВОРЕЧИЛА D89. Корпус ответил носителем сразу:
    // `standalone/stderr_panic` паникует намеренно и пинит stderr — под тем
    // правилом он стал RUN-FAIL. Правило D89 не про снисходительность: тест на
    // ВЫВОД не обязан ничего знать про код возврата. Чинить надо было не строгость
    // вердикта, а то, ЧЕЙ маркер его задаёт.
    //
    // Entry-файл — тот, чьё имя раннер печатает и чей маркер задаёт ЯРУС теста
    // (`detect_test_type` читает ровно его). Маркер содержимого на пире не имеет
    // смысла и до этой правки: stdout у CU с `test`-блоками — вывод харнесса, а не
    // вывод пира.
    let expect: Vec<ExpectMarker> = {
        let entry_expect = parse_expect(&src);
        let mut v: Vec<ExpectMarker> = Vec::new();
        for (k, s_i) in marker_srcs.iter().enumerate() {
            for m in parse_expect(s_i) {
                let is_content = matches!(m, ExpectMarker::Stdout(_) | ExpectMarker::Stderr(_));
                // k == 0 — entry (`collect_marker_sources` кладёт его первым);
                // сверка по содержимому, а не только по индексу, чтобы правка
                // порядка в том хелпере не сняла проверку молча.
                if is_content && !(k == 0 || entry_expect.contains(&m)) {
                    continue;
                }
                v.push(m);
            }
        }
        v
    };
    // Plan 262 Part Б (owner decision 2026-08-09): `// nova:expect E_CODE --
    // reason` line-pins compile-error matching (see full rationale on
    // `lints::parse_nova_expect_comments`). Scanned from the ENTRY file
    // only (`src`, not every `marker_srcs` peer) — negative fixtures using
    // this form are single-file in every case the plan specifies; a
    // `nova:expect` on a peer file is simply not pinned (falls back to
    // legacy "anywhere" behaviour for that file's own EXPECT_COMPILE_ERROR,
    // if any).
    let nova_expect: Vec<crate::lints::NovaExpectEntry> = crate::lints::parse_nova_expect_comments(&src);
    let find_compile_error = || expect.iter().find_map(|m| if let ExpectMarker::CompileError(p) = m { Some(p) } else { None });
    let find_cc_error      = || expect.iter().find_map(|m| if let ExpectMarker::CcError(p)      = m { Some(p) } else { None });
    let find_runtime_panic = || expect.iter().find_map(|m| if let ExpectMarker::RuntimePanic(p) = m { Some(p) } else { None });
    let find_exit_code     = || expect.iter().find_map(|m| if let ExpectMarker::ExitCode(n)     = m { Some(*n) } else { None });
    let find_stdout        = || expect.iter().filter_map(|m| if let ExpectMarker::Stdout(p)     = m { Some(p.as_str()) } else { None }).collect::<Vec<_>>();
    let find_stderr        = || expect.iter().filter_map(|m| if let ExpectMarker::Stderr(p)     = m { Some(p.as_str()) } else { None }).collect::<Vec<_>>();
    // Plan 52 Ф.9: multi-pattern EXPECT_COMPILE_WARNING для NaN/dup-key
    // и других lint-warning сверок.
    let find_compile_warnings = || expect.iter().filter_map(|m| if let ExpectMarker::CompileWarning(p) = m { Some(p.as_str()) } else { None }).collect::<Vec<_>>();
    // №463: multi-pattern EXPECT_LINT_WARNING (`nova lint` CONV_RULES rule id).
    let find_lint_warnings = || expect.iter().filter_map(|m| if let ExpectMarker::LintWarning(p) = m { Some(p.as_str()) } else { None }).collect::<Vec<_>>();

    // Helper: build a Pass outcome with optional verbose capture.
    // codegen_warnings_str is prepended to err (if non-empty) so warnings appear
    // in captured_stderr and in EXPECT_STDERR matching without leaking to terminal.
    let make_pass_with_cg_warn = |detail: String, elapsed: Duration, out: Option<&str>, err: Option<&str>, cg_warn: &str| {
        let merged_err = if cg_warn.is_empty() {
            err.map(|s| s.to_string())
        } else {
            Some(match err {
                Some(s) if !s.is_empty() => format!("{}\n{}", cg_warn, s),
                _ => cg_warn.to_string(),
            })
        };
        Outcome::Pass {
            detail,
            elapsed,
            captured_stdout: if verbose { out.map(|s| s.to_string()) } else { None },
            captured_stderr: if verbose { merged_err } else { None },
            retries: 0,
        }
    };
    let make_pass = |detail: String, elapsed: Duration, out: Option<&str>, err: Option<&str>| Outcome::Pass {
        detail,
        elapsed,
        captured_stdout: if verbose { out.map(|s| s.to_string()) } else { None },
        captured_stderr: if verbose { err.map(|s| s.to_string()) } else { None },
        retries: 0,
    };

    // Plan 169.1 Ф.1: split timing — compile phase starts here (codegen + cc).
    let compile_start = Instant::now();

    // Step 1: codegen.
    // codegen_to_c returns Ok((codegen_warns, lint_warns, entry, artifact))
    // on success, Err(msg) on compile error. codegen_warnings — lints от
    // CEmitter (anonymous-embed override etc); lint_warnings — от
    // lints::lint_module (Plan 52 Ф.9: NaN-key, duplicate-map-key, и др. для
    // EXPECT_COMPILE_WARNING сверки). TestEntry::Missing means neither
    // tests nor main were found, so skip before linking
    // [M-runner-testless-units-main-impl].
    // Plan 48 Ф.7.6: mono_depth прокинут через opts (None = default 500).
    // Plan 194 A2.1 (замена Plan 140 Ф.2): contracts_mode прокинут через opts
    // (build-policy режим). Per-fixture `// CONTRACTS checked|optimized|verified`
    // директива переопределяет build-policy для этого фикстура.
    let contracts_mode = marker_srcs
        .iter()
        .find_map(|s| parse_contracts_policy(s))
        .unwrap_or(opts.contracts_mode);
    // Окно p401b-p67-class: per-unit panic net — a codegen internal-error
    // panic (`[P67-LEGACY]` and any other) is caught HERE and reported
    // through the same `Err(String)` channel as an ordinary compile error,
    // instead of killing the whole batch (see `catch_unit_panic` doc above).
    let codegen_result = catch_unit_panic(std::panic::AssertUnwindSafe(|| {
        crate::strict_effects::with_test_strict_effects(requests_strict_effects(&src), || {
            codegen_to_c(
                opts.nv_file, &src, opts.mono_depth, contracts_mode, opts.repo, opts.stdlib_dir,
                opts.tmp_dir, multi_tu_capable(opts.toolchain),
            )
        })
    }));
    let codegen_warnings: Vec<String> = match &codegen_result {
        Ok((ws, _, _, _)) => ws.clone(),
        Err(_) => vec![],
    };
    let lint_warnings: Vec<String> = match &codegen_result {
        Ok((_, ls, _, _)) => ls.clone(),
        Err(_) => vec![],
    };
    // [M-runner-testless-units-main-impl]: classify the merged module.
    // A codegen error is reported before the entry is used.
    let entry = match &codegen_result {
        Ok((_, _, entry, _)) => *entry,
        Err(_) => TestEntry::Missing,
    };
    // Plan 209 Ф.2: which shape codegen produced (Single = default/pre-209
    // path, Split = multi-TU). Extracted here (borrow) — `codegen_result` is
    // MOVED/consumed a few lines below by `if let Err(msg) = codegen_result`.
    let codegen_artifact: CodegenArtifact = match &codegen_result {
        Ok((_, _, _, art)) => art.clone(),
        Err(_) => CodegenArtifact::Single, // unused on the Err early-return path below
    };
    let cg_warn_str: String = codegen_warnings.join("\n");

    // Reasoned pins cover exactly one diagnostic each in the entry file.
    // Every error must be covered. Bare file markers keep the legacy match.
    let file_pat = find_compile_error();
    let expected_warnings = find_compile_warnings();
    // A warning pin on an EXPECT_COMPILE_WARNING program requires a
    // successful compilation. W_* explicitly promoted to a compile error
    // (EXPECT_COMPILE_ERROR) still goes through the exact error check.
    let pins: Vec<_> = nova_expect.iter().filter(|e| e.has_reason).collect();
    let warning_fixture = file_pat.is_none() && !expected_warnings.is_empty()
        && pins.iter().all(|e| e.rule_ids.iter().all(|id| id.starts_with("W_")));
    let (warning_pins, pinned_expect) = pins.split_at(if warning_fixture { pins.len() } else { 0 });
    if file_pat.is_some() || !pinned_expect.is_empty() {
        let display_pat = || -> String {
            if let Some(p) = file_pat { return p.clone(); }
            pinned_expect
                .iter()
                .flat_map(|e| e.rule_ids.iter().cloned())
                .collect::<Vec<_>>()
                .join(",")
        };
        return match &codegen_result {
            Ok(_) => Outcome::Fail {
                stage: Stage::Expectation {
                    mismatch: ExpectMismatch::NoCompileError { expected_pat: display_pat() },
                },
                elapsed: start.elapsed(),
            },
            Err(msg) => {
                if !pinned_expect.is_empty() {
                    match check_pinned_diagnostics(opts.nv_file, pinned_expect, msg, PinKind::Error) {
                        Ok(()) => make_pass("(negative)".to_string(), start.elapsed(), None, None),
                        Err(mismatch) => Outcome::Fail {
                            stage: Stage::Expectation { mismatch },
                            elapsed: start.elapsed(),
                        },
                    }
                } else {
                    // Legacy path, unchanged: file marker matches ANYWHERE
                    // in the compile error (Б.3 backward compat).
                    let pat = file_pat.expect("gated: pinned_expect empty implies file_pat.is_some()");
                    if msg.contains(pat) {
                        make_pass("(negative)".to_string(), start.elapsed(), None, None)
                    } else {
                        Outcome::Fail {
                            stage: Stage::Expectation {
                                mismatch: ExpectMismatch::WrongCompileMsg {
                                    expected_pat: pat.clone(),
                                    got: msg.clone(),
                                },
                            },
                            elapsed: start.elapsed(),
                        }
                    }
                }
            }
        };
    }

    if let Err(msg) = codegen_result {
        return Outcome::Fail {
            stage: Stage::Codegen { error: msg },
            elapsed: start.elapsed(),
        };
    }

    // Plan 52 Ф.9: EXPECT_COMPILE_WARNING — все ожидаемые pattern'ы должны
    // присутствовать среди lint-warnings (lints::lint_module). Проверяется
    // ПОСЛЕ codegen succeed (т.е. compile errors не было) и ДО CC/run.
    // Если ВСЕ warning'и найдены — early return Pass (lint-only тест, без
    // запуска runtime). Если есть хоть один pending warning — продолжаем
    // обычный flow (тест может комбинировать WARNING + RUNTIME_PANIC).
    if !expected_warnings.is_empty() {
        // Plan 59 Ф.7.3: codegen_warnings (e.g. sizeof warning для big
        // mono'd tuples из register_mono_tuple) тоже учитываются для
        // EXPECT_COMPILE_WARNING match'а — раньше только lint_warnings
        // (lints::lint_module AST-based pass) были видны.
        let mut combined = lint_warnings.clone();
        combined.extend(codegen_warnings.iter().cloned());
        let all_lints_str = combined.join("\n");
        if !warning_pins.is_empty() {
            if let Err(mismatch) = check_pinned_diagnostics(
                opts.nv_file, warning_pins, &all_lints_str, PinKind::Warning,
            ) {
                return Outcome::Fail {
                    stage: Stage::Expectation { mismatch },
                    elapsed: start.elapsed(),
                };
            }
        }
        for pat in &expected_warnings {
            if !all_lints_str.contains(*pat) {
                return Outcome::Fail {
                    stage: Stage::Expectation {
                        mismatch: ExpectMismatch::WrongCompileWarning {
                            expected_pat: pat.to_string(),
                            got: all_lints_str.clone(),
                        },
                    },
                    elapsed: start.elapsed(),
                };
            }
        }
        // Если других expectation'ов нет (CC/PANIC/STDOUT/EXIT) — это
        // pure lint-test, можно early-return Pass без CC+run.
        let has_other_expectations = expect.iter().any(|m| matches!(m,
            ExpectMarker::CcError(_) | ExpectMarker::RuntimePanic(_)
            | ExpectMarker::ExitCode(_) | ExpectMarker::Stdout(_)
            | ExpectMarker::Stderr(_)));
        if !has_other_expectations {
            return make_pass_with_cg_warn(
                format!("(warning: {})", expected_warnings.len()),
                start.elapsed(),
                None, None, &cg_warn_str);
        }
    }

    // №463: EXPECT_LINT_WARNING — все ожидаемые CONV_RULES rule id'ы
    // (`nova lint`-реестр, `lints::run_conv_rules`) должны присутствовать
    // среди находок. ОТДЕЛЬНЫЙ канал от EXPECT_COMPILE_WARNING выше: та
    // сверяется только с `lints::lint_module` (unconditional AST-lint pass,
    // часть build/check pipeline) — CONV_RULES туда не попадает вообще
    // (`nova lint`-only опциональный реестр конвенций, nova-cli::cmd_lint).
    // Без ЭТОГО блока `EXPECT_LINT_WARNING` парсился (`parse_expect` уже
    // [INV-GUARD: check-expect-markers.sh] — описание УСТРАНЁННОГО дефекта,
    // а не живого инварианта: сегодня неизвестный маркер ловит страж.
    // знает про него), но НИКОГДА не проверялся — фикстура на CONV_RULES- [INV-GUARD: check-expect-markers.sh]
    // правило (напр. W_REDUNDANT_PAREN, реестр 221.1 №463) не ассертила
    // ничего и оставалась зелёной, даже если правило сломано целиком
    // (обнаружено ревью владельца, страж `check-expect-markers.sh`).
    // Точное совпадение rule id (`w.rule`), НЕ substring текста сообщения —
    // устойчивее к правкам формулировки, симметрично `--deny=RULE_ID` в
    // `nova lint`.
    let expected_lint_warnings = find_lint_warnings();
    if !expected_lint_warnings.is_empty() {
        let conv_module = crate::parser::parse(&src).ok();
        let conv_warnings = crate::lints::run_conv_rules(
            conv_module.as_ref(), &src, &crate::lints::ConvLintOptions::default(), None,
        );
        let found_rules: Vec<&str> = conv_warnings.iter().map(|w| w.rule).collect();
        for pat in &expected_lint_warnings {
            if !found_rules.contains(pat) {
                let got = if found_rules.is_empty() {
                    "0 findings".to_string()
                } else {
                    found_rules.join(", ")
                };
                return Outcome::Fail {
                    stage: Stage::Expectation {
                        mismatch: ExpectMismatch::WrongLintWarning {
                            expected_pat: pat.to_string(),
                            got,
                        },
                    },
                    elapsed: start.elapsed(),
                };
            }
        }
        // Как EXPECT_COMPILE_WARNING выше: если других expectation'ов нет —
        // pure lint-test, early-return Pass без CC+run.
        let has_other_lint_expectations = expect.iter().any(|m| matches!(m,
            ExpectMarker::CcError(_) | ExpectMarker::RuntimePanic(_)
            | ExpectMarker::ExitCode(_) | ExpectMarker::Stdout(_)
            | ExpectMarker::Stderr(_) | ExpectMarker::CompileWarning(_)));
        if !has_other_lint_expectations {
            return make_pass_with_cg_warn(
                format!("(lint-warning: {})", expected_lint_warnings.len()),
                start.elapsed(),
                None, None, &cg_warn_str);
        }
    }

    // ТОТ ЖЕ путь, что у писателя выше (`codegen_to_c`): каталог сборки, а не
    // соседство с исходником. Две конструкции обязаны ехать ВМЕСТЕ — разъедутся,
    // и проверка существования начнёт искать файл там, где его больше не пишут.
    let c_file = opts.tmp_dir.join(format!("{}.c", unique_c_base(opts.nv_file)));
    // Plan 209 Ф.2: multi-TU (`CodegenArtifact::Split`) never writes a
    // single `.c` into the build dir (codegen_to_c doc) — `common_h`/
    // `parts` are compiled from the per-test `obj_dir` further below
    // instead. The `NoCFile` sanity-check only applies to the Single shape.
    if matches!(codegen_artifact, CodegenArtifact::Single) && !c_file.is_file() {
        return Outcome::Fail { stage: Stage::NoCFile, elapsed: start.elapsed() };
    }

    // [M-runner-testless-units-main-impl]: codegen прошёл, .c записан
    // (compile-check уже подтверждён) — но модуль без test-блоков и без
    // `fn main()` не эмитит `nova_fn_main_impl`, поэтому cc/link неизбежно
    // упадёт `undefined symbol: nova_fn_main_impl` (см. emit_main_wrapper).
    // SKIP здесь — самая дешёвая точка обрыва: НЕ создаём tmp subdir, НЕ
    // компилируем/линкуем C, НЕ запускаем exe.
    if entry == TestEntry::Missing {
        return Outcome::Skipped {
            reason: SkipReason::NoEntryPoint,
            elapsed: start.elapsed(),
        };
    }

    // Step 2 — isolated tmp subdir per test (Plan 26 Ф.2).
    // RAII guard: cleanup гарантирован на любом return-path (Plan 26 Ф.16 #1).
    let subdir_path = test_subdir(opts.tmp_dir, opts.display);
    let subdir_guard = match TempSubdir::new(subdir_path, opts.keep_artifacts) {
        Ok(g) => g,
        Err(e) => {
            return Outcome::Fail {
                stage: Stage::Cc { error: format!("mkdir subdir: {:#}", e) },
                elapsed: start.elapsed(),
            };
        }
    };
    let subdir = subdir_guard.path();

    let basename = opts.nv_file.file_stem().and_then(|s| s.to_str()).unwrap_or("test");
    let exe_name = if cfg!(target_os = "windows") {
        format!("{}.exe", basename)
    } else {
        basename.to_string()
    };
    let exe_file = subdir.join(&exe_name);
    // Windows: lld-link cannot overwrite a locked exe (AV / previous run handle).
    let _ = std::fs::remove_file(&exe_file);
    let obj_dir = subdir.join("obj");
    if let Err(e) = std::fs::create_dir_all(&obj_dir) {
        return Outcome::Fail {
            stage: Stage::Cc { error: format!("mkdir obj_dir: {:#}", e) },
            elapsed: start.elapsed(),
        };
    }

    // Plan 115 D214 [M-115-ffi-build-pipeline]: resolve [ffi] section в
    // package nova.toml для test_file. Paths становятся абсолютными
    // относительно директории nova.toml. None — нет manifest или нет
    // [ffi] section; пустой Some(...) — секция есть.
    let own_ffi: Option<ResolvedFfiConfig> =
        crate::manifest::find_manifest(opts.nv_file)
            .as_ref()
            .and_then(ResolvedFfiConfig::from_manifest);
    // Plan 03.1 (ext-dep native/FFI propagation): собрать [ffi] ВСЕХ
    // объявленных path/git-зависимостей своего пакета — native-артефакты
    // зависимости (её .c-шимы) должны линковаться в бинарь импортёра
    // симметрично тому, как её .nv-модули резолвятся в компиляцию (§3.2
    // explicit dependency graph). Own package's [ffi] идёт первым
    // (см. ResolvedFfiConfig::merge).
    //
    // [M-vendor-ffi-build-race-in-git-dep-cache] (backlog #152): каждый
    // провайдер собирается в СВОЁМ, ЕЩЁ НЕ смёрженном `ResolvedFfiConfig`
    // (`all_ffi`, ниже) — merge() в ОДИН `resolved_ffi` происходит ТОЛЬКО
    // после того, как `build_missing_vendor_ffi_libs` уже прошла по
    // каждому провайдеру ПООДИНОЧКЕ (см. цикл ниже). До этого фикса merge
    // происходил ПЕРЕД сборкой — `build_missing_vendor_ffi_libs` получала
    // ОДИН `ResolvedFfiConfig` с `vendor_src_dirs`/`libs` уже смешанными
    // из ВСЕХ провайдеров пакета (напр. tls's mbedTLS + compress's brotli
    // одновременно для polaris) и компилировала/архивировала их ВМЕСТЕ —
    // молча ломая сборку при коллизии basename между РАЗНЫМИ провайдерами
    // (mbedTLS's `library/platform.c` vs brotli's `common/platform.c`),
    // не только под гонкой потоков. Итоговый `resolved_ffi` (merged) ниже
    // используется КАК ПРЕЖДЕ — только для линковки (lib_dirs/libs
    // search-путей), где объединение всех провайдеров корректно и нужно.
    let mut all_ffi: Vec<ResolvedFfiConfig> = Vec::new();
    if let Some(f) = own_ffi {
        all_ffi.push(f);
    }
    if let Some(pkg_dir) = crate::imports::package_root_of(opts.nv_file) {
        for dep_root in crate::imports::resolved_dependency_roots(&pkg_dir) {
            let dep_toml = dep_root.join("nova.toml");
            let Some(dep_manifest) = crate::manifest::parse_manifest(&dep_toml, &dep_root) else {
                continue;
            };
            if let Some(dep_ffi) = ResolvedFfiConfig::from_manifest(&dep_manifest) {
                all_ffi.push(dep_ffi);
            }
        }
    }

    // Plan 193 Ф.2 gate-3: если [ffi] declares `vendor_src_dirs`, try to
    // build-and-cache the missing lib(s) from vendored source FIRST — this
    // can turn what would've been a SKIP into a real build. No-op (and
    // never fatal here) when vendor_src_dirs is empty/absent, or when the
    // libs are already cached from a previous test in this run — see
    // `build_missing_vendor_ffi_libs` doc-comment. Called ONCE PER
    // PROVIDER (own package's `[ffi]` + each dependency's, still
    // UNMERGED) — see #152 comment above for why merging first was wrong.
    for ffi in &all_ffi {
        build_missing_vendor_ffi_libs(ffi, opts.toolchain.vcvars_path());
    }
    let mut resolved_ffi: Option<ResolvedFfiConfig> = None;
    for ffi in all_ffi {
        match &mut resolved_ffi {
            Some(base) => base.merge(ffi),
            None => resolved_ffi = Some(ffi),
        }
    }

    // Plan 193 Ф.2 gap-1: detect-and-degrade — если merged [ffi] объявляет
    // явный lib_dirs search path, но declared libs-файл не найден ни в
    // одной из директорий, деградируем к SKIP вместо hard CC/link-FAIL
    // (см. first_missing_ffi_lib doc-comment). Проверяется ПОСЛЕ merge
    // (own + ext-dep [ffi]), ДО build_command/CC — самая дешёвая точка
    // обрыва для этого случая (subdir/obj_dir уже созданы выше, но CC ещё
    // не запущен).
    if let Some(ffi) = &resolved_ffi {
        if let Some((lib, searched)) = first_missing_ffi_lib(ffi) {
            return Outcome::Skipped {
                reason: SkipReason::FfiLibNotFound { lib, searched },
                elapsed: start.elapsed(),
            };
        }
    }

    // Plan 149 D233: resolve [runtime] section в package nova.toml для
    // test_file. Plain strings (no path resolution) — baked as -D...DEFAULT.
    let resolved_runtime: Option<crate::manifest::RuntimeConfig> =
        crate::manifest::find_manifest(opts.nv_file).and_then(|m| m.runtime);

    let build_opts = BuildOpts {
        c_file: &c_file,
        exe_file: &exe_file,
        obj_dir: &obj_dir,
        cg_include: opts.cg_include,
        rt_dir: opts.rt_dir,
        mode: opts.mode,
        libuv: opts.libuv,
        gc_kind: opts.gc_kind,
        ffi: resolved_ffi.as_ref(),
        runtime: resolved_runtime.as_ref(),
    };

    // Windows file-lock retry (lld-link "cannot open output file *.exe").
    const CC_LOCK_RETRIES: u32 = 3;
    const CC_LOCK_DELAY_MS: u64 = 250;

    // Plan 255 Ф.0: `nova test`'s cc invocation (single-TU clang compile+
    // link, OR multi-TU compile_multi_tu_to_exe) had NO PerfTimer wrap —
    // `cmd_build`'s "c-compile" marker (nova-cli/src/main.rs) only fires for
    // `nova build`, never for `nova test` (which is what the mega-CU gate
    // step actually runs). Same name ("c-compile") so both commands land in
    // the same NOVA_PERF_TIMER_AGGREGATE=1 bucket. Zero overhead when the
    // env switch is unset (see perf_timer.rs doc).
    let _t_cc = crate::perf_timer::PerfTimer::new("c-compile");
    let (cc_captured, cc_status) = 'cc: {
        // Plan 209 Ф.2: multi-TU path — parallel per-part compile + link
        // (`compile_multi_tu_to_exe`), folded into the SAME
        // `(CapturedOutput, ExitStatus)` shape the single-TU retry loop
        // below produces, so every downstream branch (EXPECT_CC_ERROR
        // matching, run-the-exe, …) is reused UNCHANGED for both paths.
        if let CodegenArtifact::Split { common_h, parts } = &codegen_artifact {
            let result = compile_multi_tu_to_exe(
                opts.toolchain, &build_opts, common_h, parts, opts.timeout);
            let success = result.is_ok();
            let stderr = match &result {
                Ok(_) => Vec::new(),
                Err(e) => format!("{:#}", e).into_bytes(),
            };
            let status = synth_exit_status(success);
            break 'cc (
                CapturedOutput {
                    status: Some(status),
                    stdout: Vec::new(),
                    stderr,
                    elapsed: Duration::default(),
                },
                status,
            );
        }
        let mut last_captured;
        let mut last_status;
        let mut attempt = 0u32;
        loop {
            let cmd = build_command(opts.toolchain, &build_opts);
            last_captured = match run_with_timeout(cmd, opts.timeout) {
                Ok(o) => o,
                Err(e) => {
                    return Outcome::Fail {
                        stage: Stage::Cc { error: format!("spawn cc: {:#}", e) },
                        elapsed: start.elapsed(),
                    }
                }
            };
            last_status = match last_captured.status {
                Some(s) => s,
                None => {
                    split_out.0 = compile_start.elapsed().as_millis();
                    return Outcome::Timeout {
                        elapsed: start.elapsed(),
                        child_elapsed: last_captured.elapsed,
                    };
                }
            };
            if last_status.success() { break 'cc (last_captured, last_status); }
            let combined_peek = format!(
                "{}{}",
                bytes_to_string(&last_captured.stdout),
                bytes_to_string(&last_captured.stderr)
            );
            let is_file_lock = combined_peek.contains("cannot open output file")
                && combined_peek.contains(".exe");
            if is_file_lock && attempt < CC_LOCK_RETRIES {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(CC_LOCK_DELAY_MS * attempt as u64));
                continue;
            }
            break 'cc (last_captured, last_status);
        }
    };
    split_out.0 = compile_start.elapsed().as_millis();
    _t_cc.stop();

    if !cc_status.success() {
        let combined = format!(
            "{}{}",
            bytes_to_string(&cc_captured.stdout),
            bytes_to_string(&cc_captured.stderr)
        );
        // [M-linux-mn-conformance-red] (2026-07-20): opt-in full dump — the
        // 3-line "error"-substring filter below misses linker diagnostics
        // that don't literally contain the word "error" (GNU ld's
        // `undefined reference to` lines don't), truncating the visible
        // detail down to just clang's generic "linker command failed"
        // wrapper line. Zero overhead when unset (mirrors
        // NOVA_DEBUG_TIMEOUT_DUMP above).
        if std::env::var("NOVA_DEBUG_CC_DUMP").as_deref() == Ok("1") {
            eprintln!(
                "=== CC-FAIL STDOUT ===\n{}\n=== CC-FAIL STDERR ===\n{}\n=== END ===",
                bytes_to_string(&cc_captured.stdout),
                bytes_to_string(&cc_captured.stderr)
            );
        }
        // [M-linux-mn-conformance-red]: GNU `ld`'s own diagnostic lines
        // (`undefined reference to ...`, `cannot find -l...`) don't contain
        // the literal substring "error" — only the front-end's wrapper line
        // does (e.g. clang's "linker command failed with exit code 1"). Widen
        // the filter so a link failure's detail shows the ACTUAL undefined
        // symbol instead of just the uninformative wrapper line.
        let errs: Vec<&str> = combined
            .lines()
            .filter(|l| {
                let lc = l.to_lowercase();
                lc.contains("error")
                    || lc.contains("undefined reference")
                    || lc.contains("cannot find -l")
            })
            .take(3)
            .collect();
        let detail = if errs.is_empty() {
            combined.chars().take(200).collect::<String>().replace('\n', " | ")
        } else {
            errs.join(" | ")
        };
        if let Some(pat) = find_cc_error() {
            return if pat.is_empty() || combined.contains(pat.as_str()) {
                make_pass("(negative-cc)".to_string(), start.elapsed(), None, None)
            } else {
                Outcome::Fail {
                    stage: Stage::Expectation {
                        mismatch: ExpectMismatch::WrongCcMsg {
                            expected_pat: pat.clone(),
                            got: detail,
                        },
                    },
                    elapsed: start.elapsed(),
                }
            };
        }
        return Outcome::Fail {
            stage: Stage::Cc { error: detail },
            elapsed: start.elapsed(),
        };
    }
    if let Some(pat) = find_cc_error() {
        return Outcome::Fail {
            stage: Stage::Expectation {
                mismatch: ExpectMismatch::NoCcError { expected_pat: pat.clone() },
            },
            elapsed: start.elapsed(),
        };
    }

    // Step 3 — run с timeout.
    let run_start = Instant::now();
    // Plan 255 Ф.0: execution stage — was entirely absent from the
    // PerfTimer picture (compile_ms/run_ms JSON split existed since Plan
    // 169.1, but not in the same NOVA_PERF_TIMER_AGGREGATE=1 table as the
    // codegen/cc passes). Stopped explicitly at the same point `run_ms` is
    // captured below — NOT at fn-scope drop, which would also swallow the
    // post-run stdout/stderr/expectation-matching work.
    let _t_run = crate::perf_timer::PerfTimer::new("run");
    // Plan 221.1 №158: peer set for this CU (entry + any same-module
    // folder-peers, same predicate `walk_nv_filtered_ex`/`collect_marker_sources`
    // use) — needed for two things below: (a) force `NOVA_DIAG_SEGV=1` for
    // this run when it's a folder-module (peer_paths.len() > 1), so a
    // genuine crash leaves a stack trace to attribute against; (b) turn
    // that trace into an honest culprit-or-"не определён" RUN-FAIL detail
    // (`attribute_merged_cu_crash` below) instead of silently blaming
    // whichever file `walk_nv_filtered_ex` collapsed the folder-module
    // discovery down to (alphabetically first — the exact bug that let
    // `d62_raw_effect_op_pos`'s NULL-handler segfault masquerade as
    // `a_q3_println_debug_record`/`d61_effect_handler_direct_call` for
    // weeks). Single-file CUs (the overwhelming majority) get
    // `peer_paths.len() == 1` — zero added env, zero behavior change.
    let peer_paths = collect_peer_paths(opts.nv_file);
    // [M-test-runner-tempdir-race-jobs] fix: retry a TRANSIENT exec-lock on
    // spawning the just-linked `exe_file` — under `--jobs N` a freshly
    // written .exe can momentarily fail to open for execution (Windows
    // Defender/AV scanning it on first launch: `ERROR_ACCESS_DENIED`/raw OS
    // error 5, or `ERROR_SHARING_VIOLATION`/raw OS error 32 — a DIFFERENT
    // process briefly holds the handle). This is the SAME class of transient
    // Windows file-lock the CC/link step already retries above
    // (`CC_LOCK_RETRIES`, "cannot open output file") — but that retry only
    // covers the compiler/linker's OWN diagnostic text; `Command::spawn()`
    // failing outright on the RUN step (this fn's `exe_file`, already
    // successfully linked moments earlier) had ZERO retry, so a transient
    // exec-lock surfaced as a hard `RUN-FAIL` (`spawn exe: ...`) instead of
    // the harness quietly waiting it out — observed spuriously on the
    // longest-running job in the suite (the `spec_tests/conformance`
    // folder-module mega-CU), which is simply "in flight" the longest and
    // therefore statistically most likely to overlap a burst of OTHER
    // workers' concurrent exec/link activity under `--jobs 16`. `Command`
    // is single-shot (consumed by `spawn`), so each attempt rebuilds it.
    const RUN_LOCK_RETRIES: u32 = 5;
    const RUN_LOCK_DELAY_MS: u64 = 200;
    // #2627: tests own the first process. A standalone fixture with explicit
    // program expectations still exercises main, in a fresh process. A failed
    // test is reported separately from the expected program panic or exit code.
    let also_program = entry == TestEntry::Mixed
        && expect.iter().any(|m| {
            matches!(
                m,
                ExpectMarker::RuntimePanic(_)
                    | ExpectMarker::ExitCode(_)
                    | ExpectMarker::Stdout(_)
                    | ExpectMarker::Stderr(_)
            )
        });
    let mut running_program = false;
    let mut run_attempt = 0u32;
    let run_captured = loop {
        let mut run_cmd = Command::new(&exe_file);
        #[cfg(not(target_os = "windows"))]
        {
            run_cmd.env("LC_ALL", "C.UTF-8");
            run_cmd.env("LANG", "C.UTF-8");
        }
        // Plan 83.1 Ф.5: thread-budget — NOVA_MAXPROCS для тестового exe.
        // Ставится ДО `// ENV`-директив, чтобы тест, проверяющий сам
        // NOVA_MAXPROCS, мог переопределить бюджет своей директивой.
        if let Some(budget) = opts.maxprocs_budget {
            run_cmd.env("NOVA_MAXPROCS", budget.to_string());
        }
        // Plan 221.1 №158: folder-module (merged) CU — force the in-process
        // SEGV stack-trace diagnostic on so a genuine crash can be honestly
        // attributed below, instead of guessed. Ставится ДО `// ENV`-
        // директив, как и NOVA_MAXPROCS выше, чтобы тест мог явно
        // переопределить (`// ENV NOVA_DIAG_SEGV=0`) при желании.
        if peer_paths.len() > 1 {
            run_cmd.env("NOVA_DIAG_SEGV", "1");
        }
        // Plan 83.1 Ф.2: apply `// ENV NAME=VALUE` directives to the test exe.
        for (key, val) in &env_vars {
            run_cmd.env(key, val);
        }
        if entry == TestEntry::Mixed {
            let selector = crate::codegen::CEmitter::TEST_PROGRAM_ENTRY;
            if running_program {
                run_cmd.env(selector, "1");
            } else {
                run_cmd.env_remove(selector);
            }
        }
        match run_with_timeout(run_cmd, run_timeout) {
            Ok(o) if also_program && !running_program => {
                let Some(status) = o.status else {
                    split_out.1 = run_start.elapsed().as_millis();
                    return Outcome::Timeout {
                        elapsed: start.elapsed(),
                        child_elapsed: o.elapsed,
                    };
                };
                if !status.success() {
                    let detail = format!("{}\n{}", bytes_to_string(&o.stdout), bytes_to_string(&o.stderr));
                    return Outcome::Fail {
                        stage: Stage::Run { error: format!("test blocks ({status}): {}", detail.trim()) },
                        elapsed: start.elapsed(),
                    };
                }
                running_program = true;
                run_attempt = 0;
                continue;
            }
            Ok(o) => break o,
            Err(e) => {
                if is_transient_exec_lock_error(&e) && run_attempt < RUN_LOCK_RETRIES {
                    run_attempt += 1;
                    std::thread::sleep(Duration::from_millis(RUN_LOCK_DELAY_MS * run_attempt as u64));
                    continue;
                }
                return Outcome::Fail {
                    stage: Stage::Run { error: format!("spawn exe: {:#}", e) },
                    elapsed: start.elapsed(),
                };
            }
        }
    };
    // Plan 169.1 Ф.1: capture run_ms immediately after execution completes.
    split_out.1 = run_start.elapsed().as_millis();
    _t_run.stop();
    let stdout = bytes_to_string(&run_captured.stdout);
    let stderr = bytes_to_string(&run_captured.stderr);
    let run_status = match run_captured.status {
        Some(s) => s,
        None => {
            if std::env::var("NOVA_DEBUG_TIMEOUT_DUMP").as_deref() == Ok("1") {
                eprintln!("=== TIMEOUT STDOUT ===\n{}\n=== TIMEOUT STDERR ===\n{}\n=== END ===", stdout, stderr);
            }
            return Outcome::Timeout {
                elapsed: start.elapsed(),
                child_elapsed: run_captured.elapsed,
            };
        }
    };
    let exit = run_status.code().unwrap_or(-1);

    // Step 4: check EXPECT-маркеры (multi-marker: все должны выполниться).
    let outcome = {
        if let Some(pat) = find_runtime_panic() {
            if exit == 0 {
                Outcome::Fail {
                    stage: Stage::Expectation {
                        mismatch: ExpectMismatch::NoPanic { expected_pat: pat.clone() },
                    },
                    elapsed: start.elapsed(),
                }
            } else if !stderr.contains(pat) && !stdout.contains(pat) {
                Outcome::Fail {
                    stage: Stage::Expectation {
                        mismatch: ExpectMismatch::WrongPanic {
                            expected_pat: pat.clone(),
                            got: format!("{} {}", stdout, stderr),
                        },
                    },
                    elapsed: start.elapsed(),
                }
            } else {
                let stdout_pats = find_stdout();
                let stderr_pats = find_stderr();
                let mut fail: Option<Outcome> = None;
                for spat in &stdout_pats {
                    if !stdout.contains(spat) {
                        fail = Some(Outcome::Fail {
                            stage: Stage::Expectation {
                                mismatch: ExpectMismatch::WrongStdout {
                                    expected_pat: spat.to_string(),
                                    got: stdout.clone(),
                                },
                            },
                            elapsed: start.elapsed(),
                        });
                        break;
                    }
                }
                if fail.is_none() {
                    for spat in &stderr_pats {
                        if !stderr.contains(spat) {
                            fail = Some(Outcome::Fail {
                                stage: Stage::Expectation {
                                    mismatch: ExpectMismatch::WrongStderr {
                                        expected_pat: spat.to_string(),
                                        got: stderr.clone(),
                                    },
                                },
                                elapsed: start.elapsed(),
                            });
                            break;
                        }
                    }
                }
                fail.unwrap_or_else(|| {
                    make_pass_with_cg_warn("(runtime-panic)".to_string(), start.elapsed(), Some(&stdout), Some(&stderr), &cg_warn_str)
                })
            }
        } else if let Some(n) = find_exit_code() {
            if exit != n {
                Outcome::Fail {
                    stage: Stage::Expectation {
                        mismatch: ExpectMismatch::WrongExit { expected: n, got: exit },
                    },
                    elapsed: start.elapsed(),
                }
            } else {
                make_pass_with_cg_warn(format!("(exit-code {})", n), start.elapsed(), Some(&stdout), Some(&stderr), &cg_warn_str)
            }
        } else {
            let stdout_pats = find_stdout();
            let stderr_pats = find_stderr();
            let has_content_marker = !stdout_pats.is_empty() || !stderr_pats.is_empty();

            // Реестр №942(а). Здесь НЕЛЬЗЯ судить по коду возврата, и это не
            // осторожность, а норма: D89 (`docs/dev/test-conventions.md`, §4-5,
            // «Exe запускается (любой exit code OK — тест на вывод, не на код)»)
            // говорит это про ОБА content-маркера. Я попробовал `if exit != 0` и
            // корпус ответил носителем: `standalone/stderr_panic` — программа,
            // которая паникует НАМЕРЕННО и пинит свой stderr, — стала RUN-FAIL.
            // Правка снята; настоящая причина №942 не здесь, а в том, ЧЕЙ маркер
            // попадает в `expect` (см. `entry_expect` выше).
            if !has_content_marker && exit != 0 {
                // Prefer lines that actually name the failure (a genuine "  FAIL: …"
                // harness line, or a runtime panic banner); the in-binary harness
                // prints many PASS lines then a summary, so a blind "last 3 lines"
                // only shows the trailing PASS + count and hides WHICH test failed.
                //
                // [M-run-fail-detail-substring-false-positive] (2026-07-13): the prior
                // filter matched ANY line containing the substring "fail" case-
                // insensitively (also "assert"/"panic") and took the FIRST 4 matches.
                // Test PROSE routinely contains "Fail" as English text (the Fail
                // EFFECT feature: `with Fail = …`, `"with Fail: recoverable USER throw
                // …"` test descriptions) — those are ordinary "  PASS: …" lines, not
                // failure reports. On a mid-stream crash (segfault — no "FAIL:" line
                // is EVER printed for the killed test) this filter still matched the
                // first few *unrelated* "Fail"-mentioning PASS lines near the top of
                // the corpus and reported them as the "detail", which is always the
                // SAME misleading text regardless of where the process actually died
                // (confirmed: direct re-runs of the identical exe crashed at wildly
                // different points in the output, but `nova test`'s summary always
                // named the same 4 early D13/D158 lines). Fix: match the harness's
                // OWN failure-line prefix (`FAIL:` after trim) or a genuine panic
                // marker, not bare prose containing "fail"; take the LAST such
                // markers (nearest the crash) — and when none exist (pure crash, no
                // FAIL: line ever printed), fall back to the true last 3 lines, which
                // (since every PASS/FAIL print is followed by `fflush(stdout)`) are
                // the last test that actually completed before the process died.
                // [race-state-dump 2026-07-13]: `contains("panic")` case-
                // insensitively is the SAME false-positive class the 2026-07-13
                // fix above already fixed for "fail" — ordinary "  PASS: …" test
                // descriptions routinely mention "panic" in prose (the Fail/
                // panic effect feature: "compile to Panic-class outcome",
                // "runs without panic", "panic-категория не съедена"). On a
                // pure segfault (no line ever printed for the killed test) this
                // still matched the first/last few *unrelated* panic-mentioning
                // PASS lines and reported them as "detail" — confirmed: the
                // merged spec_tests/conformance CU's `app_effect_basic_t8_1`
                // RUN-FAIL always showed the SAME 4 early PASS lines (Plan
                // 140.3 / "@field contract" / "interpolated-message contract" /
                // D325 A1/R0) regardless of where the process actually died.
                // Match the GENUINE panic banner (`nv_panic` writes literal
                // lowercase "panic: " — effects.h) instead of any-case
                // substring "panic" anywhere in the line.
                let is_real_failure_line = |l: &&str| {
                    let t = l.trim_start();
                    t.starts_with("FAIL:") || t.starts_with("panic: ")
                };
                let fail_lines: Vec<&str> = stdout.lines().chain(stderr.lines())
                    .filter(is_real_failure_line)
                    .rev()
                    .take(4)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                let raw_detail = if !fail_lines.is_empty() {
                    fail_lines.join(" | ")
                } else {
                    // Реестр №953, вторая половина той же болезни. Когда харнесс не
                    // напечатал НИ ОДНОЙ строки отказа, процесс умер сам — и вот тут
                    // единственное, что о нём достоверно известно, это КОД ВОЗВРАТА.
                    // Прежний запасной путь брал три последние строки вывода, а у
                    // теста, умершего на старте, это «Running 1 tests...» — вывод,
                    // который не говорит ничего. Именно так выглядит на CI
                    // `presume_446_stress` (реестр №862/№855): отказ виден, причина
                    // нет, и разбор упирается в необходимость воспроизвести у себя.
                    //
                    // Код возврата сам по себе диагностичен и часто достаточен:
                    // 0xC0000005 — обращение к недоступной памяти, 0xC00000FD —
                    // переполнение стека, 124/137 — снят по времени/сигналу. Печатаем
                    // его ВСЕГДА в этой ветке, в обоих видах (десятичном и шестнадцати-
                    // ричном: NT-статусы читаются только во втором), и берём шесть
                    // последних строк вместо трёх — «Running N tests...» съедает первую
                    // же, и три строки регулярно не долетают до содержательного вывода.
                    // №990, способ 1: ОКНО БРАЛОСЬ С НЕ ТОГО КОНЦА.
                    // Шесть ПОСЛЕДНИХ строк — разумный выбор для обычного вывода и
                    // худший из возможных для БЭКТРЕЙСА: там внизу стартовый код
                    // Windows, одинаковый у ЛЮБОГО падения, а вся различающая
                    // информация — вверху. Рантайм ГОВОРИТ это прямо: `segv_diag.c`
                    // печатает шапку стека со словами «frame[1] = caller of crash
                    // site = KEYSTONE». Замер 2026-09-06 (реестр №986/№990): из тридцати
                    // кадров до человека доехали #03..#07 — `main`,
                    // `__scrt_common_main_seh`, `BaseThreadInitThunk`, `RtlUserThreadStart`,
                    // то есть ничего.
                    //
                    // ПОЭТОМУ: если в выводе есть диагностика рантайма, берётся ЕЁ
                    // ВЕРШИНА, и не целиком: только строки, различающие ПРИЧИНУ
                    // (код исключения, адрес обращения, RVA) и первые кадры. Дамп
                    // регистров сюда НЕ идёт — он занял бы весь бюджет строки и
                    // вытеснил кадры, а читают его только после воспроизведения, из полного
                    // лога. Если диагностики нет — поведение прежнее, шесть последних.
                    let all_lines: Vec<&str> =
                        stdout.lines().chain(stderr.lines()).collect();
                    let tail = match diag_head_window(&all_lines) {
                        Some(head) => head,
                        None => {
                            let last_lines: Vec<&str> = all_lines
                                .iter().rev().take(6).copied().collect();
                            last_lines.into_iter().rev().collect::<Vec<_>>().join(" | ")
                        }
                    };
                    let sig = signal_note(&run_status);
                    if tail.trim().is_empty() {
                        format!("процесс умер молча, exit={} (0x{:X}){}, вывода нет", exit, exit, sig)
                    } else {
                        format!("exit={} (0x{:X}){} | {}", exit, exit, sig, tail)
                    }
                };
                // Plan 221.1 №158: merged (folder-module) CU — a genuine crash
                // (`fail_lines` empty: no harness "FAIL:"/"panic: " line was
                // EVER printed, i.e. the process died mid-run with no clue of
                // its own) used to be silently reported under whichever peer
                // file `walk_nv_filtered_ex` collapsed the folder-module
                // discovery down to (alphabetically first) — nothing in the
                // detail hinted this was a multi-file merge, so `RUN-FAIL
                // a_q3_...` read as "a_q3 is broken" for WEEKS while the real
                // culprit (`d62_raw_effect_op_pos`'s NULL-handler segfault)
                // was three files away. Prefix an honest merged-CU marker:
                // the REAL culprit when the SEGV-DIAG stack trace (forced on
                // via `NOVA_DIAG_SEGV=1` above for exactly this case) lets us
                // pin it down through its keystone frame's Nova-mangled fn
                // name (`attribute_merged_cu_crash`), or an EXPLICIT "не
                // определён" + the full candidate list otherwise — never
                // silence, never a guess dressed up as a fact.
                // Реестр №953: ПРИЧИНА ИДЁТ ПЕРВОЙ, СПИСОК КАНДИДАТОВ — ПОСЛЕ НЕЁ И С
                // ПОТОЛКОМ. Маркер merged-CU заведён по №158 и заведён верно: без него
                // `RUN-FAIL a_q3_...` НЕДЕЛЯМИ читался как «сломан a_q3», пока настоящий
                // виновник лежал тремя файлами дальше. Но он побеждал сам себя на
                // большом модуле: `spec_tests/conformance` — это 1178 пиров, их имена
                // съедали ВЕСЬ бюджет обрезки (1500 символов, поднятый как раз затем,
                // чтобы обёртка перестала прятать суть), и `raw_detail` не доходил до
                // вывода вовсе. Замер 2026-09-05: строка отказа оборвалась на 667
                // символах, причина не видна ни в логе гейта, ни в файле прогона.
                //
                // Порядок теперь такой: маркер и виновник → ПРИЧИНА → кандидаты.
                // Список урезан до MERGED_CU_NAMES_SHOWN имён плюс «и ещё N»; целиком
                // он печатается по `NOVA_DEBUG_RUN_DUMP=1` — том же ключе, которым уже
                // включается полный дамп прогона, чтобы не заводить второго.
                const MERGED_CU_NAMES_SHOWN: usize = 12;
                let detail = if peer_paths.len() > 1 && fail_lines.is_empty() {
                    let names: Vec<String> = peer_paths.iter()
                        .map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default())
                        .collect();
                    let full_list =
                        std::env::var("NOVA_DEBUG_RUN_DUMP").as_deref() == Ok("1");
                    let shown = if full_list || names.len() <= MERGED_CU_NAMES_SHOWN {
                        names.join(", ")
                    } else {
                        format!(
                            "{}, … и ещё {} (полный список: NOVA_DEBUG_RUN_DUMP=1)",
                            names[..MERGED_CU_NAMES_SHOWN].join(", "),
                            names.len() - MERGED_CU_NAMES_SHOWN
                        )
                    };
                    // №990, способ 2: ВЕРДИКТ АТРИБУЦИИ СТОИТ ПЕРВЫМ.
                    // Раньше он приписывался ПОСЛЕ `raw_detail`, а печать режется по
                    // фиксированной длине — то есть единственная строка, ради которой
                    // `attribute_merged_cu_crash` и существует, срезалась ПЕРВОЙ.
                    // Замер 2026-09-06: в чужом логе строка длиной 677 символов
                    // обрывалась посреди слова `ntdll!RtlUs`, а вердикт стоял за ним.
                    // Порядок слов при фиксированном бюджете решает, что выживет.
                    let culprit_name = attribute_merged_cu_crash(&stderr, &peer_paths)
                        .and_then(|c| c.file_name()
                            .map(|n| n.to_string_lossy().into_owned()));
                    merged_cu_detail(
                        peer_paths.len(), culprit_name.as_deref(), &raw_detail, &shown)
                } else {
                    raw_detail
                };
                // [M-test-runner-tempdir-race-jobs] investigation aid: opt-in
                // full dump (exit code + last 50 lines) for a genuine
                // RUN-FAIL — mirrors NOVA_DEBUG_CC_DUMP/NOVA_DEBUG_TIMEOUT_DUMP
                // above. Needed because a mid-stream crash with no "FAIL:"/
                // "panic: " line ever printed (fail_lines empty — the exact
                // case this investigation hit on the `spec_tests/conformance`
                // mega-CU) only shows 3 trailing PASS lines by default, which
                // don't say WHY the process died (exit code invisible).
                if std::env::var("NOVA_DEBUG_RUN_DUMP").as_deref() == Ok("1") {
                    let tail = |s: &str| -> String {
                        s.lines().rev().take(50).collect::<Vec<_>>().into_iter().rev()
                            .collect::<Vec<_>>().join("\n")
                    };
                    eprintln!(
                        "=== RUN-FAIL exit={} ===\n--- stdout (tail) ---\n{}\n--- stderr (tail) ---\n{}\n=== END ===",
                        exit, tail(&stdout), tail(&stderr)
                    );
                }
                Outcome::Fail {
                    stage: Stage::Run { error: detail },
                    elapsed: start.elapsed(),
                }
            } else {
                let mut fail: Option<Outcome> = None;
                for spat in &stdout_pats {
                    if !stdout.contains(spat) {
                        fail = Some(Outcome::Fail {
                            stage: Stage::Expectation {
                                mismatch: ExpectMismatch::WrongStdout {
                                    expected_pat: spat.to_string(),
                                    got: stdout.clone(),
                                },
                            },
                            elapsed: start.elapsed(),
                        });
                        break;
                    }
                }
                if fail.is_none() {
                    for spat in &stderr_pats {
                        if !stderr.contains(spat) {
                            fail = Some(Outcome::Fail {
                                stage: Stage::Expectation {
                                    mismatch: ExpectMismatch::WrongStderr {
                                        expected_pat: spat.to_string(),
                                        got: stderr.clone(),
                                    },
                                },
                                elapsed: start.elapsed(),
                            });
                            break;
                        }
                    }
                }
                fail.unwrap_or_else(|| {
                    let label = if has_content_marker { "(stdout/stderr)".to_string() } else { String::new() };
                    make_pass_with_cg_warn(label, start.elapsed(), Some(&stdout), Some(&stderr), &cg_warn_str)
                })
            }
        }
    };

    // Report the captured process that was judged by the runtime markers.
    // Compile expectations, timeouts and spawn errors return before this point.
    if matches!(&outcome, Outcome::Fail { stage: Stage::Expectation { .. }, .. })
        && std::env::var("NOVA_DEBUG_RUN_DUMP").as_deref() == Ok("1")
    {
        #[cfg(windows)]
        let exit_hex = format!(" exit_hex=0x{:08X}", exit as u32);
        #[cfg(not(windows))]
        let exit_hex = "";
        let _ = writeln!(
            std::io::stderr().lock(),
            "=== RUNTIME-MARKER-FAIL test={:?} attempt={} status={run_status}{} elapsed_ms={} stderr={stderr:?} ===",
            opts.display,
            run_attempt + 1,
            exit_hex,
            run_captured.elapsed.as_millis(),
        );
    }

    // Cleanup через subdir_guard Drop (RAII).
    if marker_srcs.iter().any(|src| expects_detached_finish(src)) {
        judge_exit_grace(outcome, &stderr, exit)
    } else {
        outcome
    }
}

/// Registry 221.1 #2191: main's exit code can be zero even when detached
/// children did not finish within the exit grace. Preserve earlier failures.
fn judge_exit_grace(outcome: Outcome, stderr: &str, exit: i32) -> Outcome {
    let Outcome::Pass { elapsed, .. } = &outcome else {
        return outcome;
    };
    let report = stderr.lines().find(|line| {
        let Some((count, message)) = line
            .strip_prefix("nova: exit: ")
            .and_then(|report| report.split_once(' '))
        else {
            return false;
        };
        message.starts_with("detached fiber(s) did not finish within the exit grace of ")
            && count.parse::<usize>().is_ok_and(|count| count > 0)
    });
    let Some(report) = report else {
        return outcome;
    };
    Outcome::Fail {
        stage: Stage::Run {
            error: format!("detached fibers did not finish (exit grace), exit code {exit}: {report}"),
        },
        elapsed: *elapsed,
    }
}

/// Codegen .nv → .c. Возвращает Ok(warnings) на успех, Err(rendered-error-string) на ошибку.
/// Warnings (напр. anonymous-embed lint) возвращаются caller'у для routing в captured_stderr,
/// вместо прямого eprintln! который утекал бы в терминал при параллельном запуске тестов.
/// Plan 35 R31: find **workspace** root от given path. Walks parents
/// looking for nova.toml с `[workspace]` секцией. Если не найден —
/// возвращает самый верхний nova.toml directory (на случай если
/// workspace declaration отсутствует).
///
/// AD6 (Plan 35 v2): unified ManifestResolver — package roots ≠
/// workspace root. Этот helper находит **workspace** для resolve
/// std/* imports.
///
/// Plan 35 sub-plan 35.B (sync): сделан `pub` для использования из
/// nova-cli — раньше nova-cli имел отдельный, legacy lookup (первый
/// nova.toml), который мог найти nova_tests/nova.toml вместо
/// repo/nova.toml в repos с nested manifest'ами.
pub fn find_repo_root_from(start: &Path) -> Option<PathBuf> {
    let abs = start.canonicalize().ok()?;
    let mut dir = abs.parent()?.to_path_buf();
    let mut last_toml_dir: Option<PathBuf> = None;
    loop {
        let toml = dir.join("nova.toml");
        if toml.exists() {
            // Check для `[workspace]` маркер.
            if let Ok(content) = std::fs::read_to_string(&toml) {
                if content.contains("[workspace]") {
                    return Some(dir);
                }
            }
            last_toml_dir = Some(dir.clone());
        }
        // Plan 193 Ф.1 continuation (2026-07-12): `dir.parent()?` used to
        // `?`-propagate `None` out of the WHOLE function the moment the walk
        // reached the filesystem root (`Path::parent()` returns `None` at
        // the root — it never returns `Some(dir)`, so the `parent == dir`
        // check below was dead code, unreachable). That discarded an
        // already-found `last_toml_dir` (a leaf/external package's own
        // non-`[workspace]` `nova.toml`, e.g. `nova-tls/nova.toml`) and
        // returned `None` — silently skipping `resolve_imports_inline_ex` +
        // `collect_all_signatures` in `codegen_to_c` for ANY standalone
        // package with no `[workspace]`-marked ancestor (module stayed at
        // its raw single-file item count; sibling `.nv` peers in the same
        // folder never got folded in), causing false `[D133-not-consumed]`
        // (and other cross-module-blind) diagnostics. Fix: match instead of
        // `?`, mirroring the already-correct fallback loop in
        // `nova-cli::find_repo_root`.
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => return last_toml_dir,
        }
    }
}

/// Plan 42 D29 rev-3: heuristic — is this file a peer of folder-module?
/// Plan 81 Ф.10: delegates to the canonical
/// `crate::imports::is_folder_module_peer` — single source of truth
/// (Plan 42.17 Ф.3 scanner-consolidation), now also consumed by
/// `manifest::check_module_path` for folder-module entry validation.
fn is_folder_module_peer(path: &Path) -> bool {
    crate::imports::is_folder_module_peer(path)
}

/// [A-S1 mutclock-regress] fix: `run_one`'s cheap pre-compile header-marker
/// scan (`parse_env`/`parse_alloc_constraint`/`parse_smt_backend_requirement`/
/// `parse_timeout_ms`/`parse_expect`/`parse_contracts_policy`) only ever saw
/// `entry_src` (`opts.nv_file`'s own content) — for a folder-module CU
/// (Plan 169.1 Ф.8), `opts.nv_file` is the ALPHABETICALLY-FIRST peer
/// (`walk_nv_filtered_ex`: "Первый файл (по алфавиту) — entry"), which is
/// frequently a non-test library file (`core.nv` before `core_test.nv`) that
/// carries none of the directives — those live on the peer that actually
/// declares the `test "..."` blocks. Directives placed there (e.g.
/// `std/src/testing/handlers/core_test.nv`'s `// ENV NOVA_AUTOARM=0`) were
/// silently dropped, never applied to the run step (root cause of the
/// mut_clock auto-idle-advance ordering flake — the escape hatch never
/// reached the test exe's env, so `spawn` took the default-armed M:N path
/// instead of the cooperative bootstrap path the deadline-order guarantee
/// depends on).
///
/// Returns one entry per file: `entry_src` itself, followed by each
/// same-module sibling peer's own full source (peers found via the same
/// `module X` declaration match `is_folder_module_dir` uses — NOT full
/// import resolution, this runs before that and must stay cheap). Kept as
/// SEPARATE strings (not concatenated) — every `parse_*` marker function
/// does its own `.lines().take(30)` on whatever it's given, so a single
/// combined string would let the entry file's own first 30 lines crowd a
/// peer's directives out of every scanner's window (a peer positioned past
/// line 30 of a naive concatenation would never be seen). Callers must
/// invoke each `parse_*` once per returned source and merge the results
/// (`find_map`/`flat_map`/explicit merge — see call sites in `run_one`).
/// Single-file CUs (the common case) get back a one-element vec — no
/// peers found, callers observe byte-identical behavior to before this fix.
/// Codegen/compilation still use the original `entry_src`/`path` directly —
/// this helper's output is ONLY fed to the marker scan.
/// Снимок каталога: `(путь, исходник, объявление модуля)` по каждому `.nv`.
///
/// ЗАЧЕМ (реестр 221.1 №521). `collect_marker_sources` и `collect_peer_paths`
/// спрашивают у каталога одно и то же и делали это заново на КАЖДОЙ работе:
/// для `neg/` — 2×561 чтение на работу × 551 работа ≈ 618 000 чтений файлов,
/// 21 % работы шага мега-CU (замер окна `p259-gate-speed`, 2026-08-09). Та же
/// фикстура стоила 6,53 с среди 561 соседа и 0,83 с в своём каталоге — то есть
/// корпус штрафовал сам себя за рост.
///
/// Снимок берётся ОДИН РАЗ за процесс, по тому же доводу, что и индекс модулей
/// в плане 252: дерево не меняется во время прогона, а если бы менялось —
/// результат прогона был бы бессмыслен независимо от кэша.
struct NvDirEntry {
    path: PathBuf,
    src: String,
    decl: Option<Vec<String>>,
}

fn nv_dir_index(dir: &Path) -> std::sync::Arc<Vec<NvDirEntry>> {
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<PathBuf, Arc<Vec<NvDirEntry>>>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));

    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(dir) {
            return Arc::clone(hit);
        }
    }

    let mut entries: Vec<NvDirEntry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut paths: Vec<PathBuf> = rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("nv"))
            .collect();
        paths.sort();
        for p in paths {
            let Ok(src) = std::fs::read_to_string(&p) else { continue };
            let decl = crate::imports::scan_module_decl(&src);
            entries.push(NvDirEntry { path: p, src, decl });
        }
    }
    let arc = Arc::new(entries);
    if let Ok(mut guard) = cache.lock() {
        // Гонка двух потоков на один каталог безвредна: снимок один и тот же,
        // побеждает любой — важно лишь, что читаем мы его после этого из кэша.
        guard.insert(dir.to_path_buf(), Arc::clone(&arc));
    }
    arc
}

/// Parse only diagnostic headers, not source snippets or notes. Split the
/// location from the right so Windows drive letters are handled.
fn diagnostic_header(line: &str, kind: PinKind) -> Option<(&Path, usize, &str)> {
    if line.starts_with(char::is_whitespace) {
        return None;
    }
    let (location, message) = match kind {
        PinKind::Error => line.split_once(": error: ")?,
        // The lint stream also uses Diagnostic::render_with_map, whose
        // location format is fixed to `: error: ` even for lint warnings.
        PinKind::Warning => line.split_once(": warning: ")
            .or_else(|| line.split_once(": error: "))?,
    };
    let mut parts = location.rsplitn(3, ':');
    parts.next()?.parse::<usize>().ok()?;
    let line_no = parts.next()?.parse().ok()?;
    Some((Path::new(parts.next()?), line_no, message))
}

fn diagnostic_matches(message: &str, pattern: &str) -> bool {
    if pattern.starts_with("E_") || pattern.starts_with("W_") || pattern.strip_prefix('E').is_some_and(|s| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
    }) {
        message
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|token| token == pattern)
    } else {
        message.contains(pattern)
    }
}

#[derive(Clone, Copy)]
enum PinKind {
    Error,
    Warning,
}

fn check_pinned_diagnostics(
    entry: &Path,
    pins: &[&crate::lints::NovaExpectEntry],
    rendered: &str,
    kind: PinKind,
) -> Result<(), ExpectMismatch> {
    let entry_path = entry.canonicalize().ok();
    let errors: Vec<_> = rendered.lines().filter_map(|line| diagnostic_header(line, kind)).collect();
    let mut matched = vec![false; errors.len()];
    let is_entry = |file: &Path| file == entry || entry_path.as_ref().is_some_and(|entry| {
        file.canonicalize().is_ok_and(|p| p == *entry)
    });
    // Contiguous pins describe distinct diagnostics on the same source line.
    let mut expected_line = 0;
    for (i, pin) in pins.iter().enumerate() {
        if pin.line >= expected_line {
            expected_line = pin.line + 1;
            for next in &pins[i + 1..] {
                if next.line != expected_line { break; }
                expected_line += 1;
            }
        }
        let code_matches = |message: &str| pin.rule_ids.iter()
            .any(|id| diagnostic_matches(message, id));
        if let Some(i) = errors.iter().enumerate().position(|(i, (file, line, msg))| {
            !matched[i] && *line == expected_line && is_entry(file) && code_matches(msg)
        }) {
            matched[i] = true;
            continue;
        }
        let mut patterns: Vec<_> = pin.rule_ids.iter().map(String::as_str).collect();
        patterns.sort_unstable();
        let expected_pat = patterns.join(", ");
        let elsewhere = errors.iter().enumerate().find(|(i, (file, _, msg))| {
            !matched[*i] && is_entry(file) && code_matches(msg)
        });
        return Err(ExpectMismatch::WrongCompileLine {
            expected_pat,
            expected_line,
            got_line: elsewhere.map(|(_, (_, line, _))| *line),
            got: rendered.to_owned(),
        });
    }
    // Error fixtures specify the entire error set. Warnings use the
    // existing additive contract, so other warnings are independent.
    if matches!(kind, PinKind::Warning) { return Ok(()); }
    if let Some((i, _)) = matched.iter().enumerate().find(|(_, used)| !**used) {
        let (file, line, message) = errors[i];
        return Err(ExpectMismatch::WrongCompileMsg {
            expected_pat: "only the pinned compile errors".into(),
            got: format!("unexpected error at {}:{line}: {message}", file.display()),
        });
    }
    Ok(())
}

fn collect_marker_sources(entry_src: &str, entry_path: &Path) -> Vec<String> {
    let mut sources = vec![entry_src.to_string()];
    let Some(dir) = entry_path.parent() else {
        return sources;
    };
    let Some(my_decl) = crate::imports::scan_module_decl(entry_src) else {
        return sources;
    };
    for e in nv_dir_index(dir).iter() {
        if e.path.as_path() == entry_path {
            continue;
        }
        if e.decl.as_ref() != Some(&my_decl) {
            continue;
        }
        sources.push(e.src.clone());
    }
    sources
}

/// Plan 221.1 №158: same peer-discovery predicate as `collect_marker_sources`
/// (entry + same-`module X`-declaring `.nv` siblings in its directory), but
/// returns the PATHS (entry first, then peers sorted) instead of source
/// text. Used by `run_one` to (a) decide whether to force
/// `NOVA_DIAG_SEGV=1` for the run step (only worth the extra stderr for an
/// actual folder-module/merged CU — `len() > 1`), and (b) list honest
/// RUN-FAIL candidates / feed `attribute_merged_cu_crash` when the run
/// crashes outright. Single-file CUs (the overwhelming majority) get back
/// a one-element vec, `len() == 1` — every caller must gate on that, not on
/// `is_folder_module_peer`/`is_folder_module_dir` (which additionally
/// require ≥2 files AND — for the latter — a "has tests" check irrelevant
/// here: we want the peer SET whether or not `opts.nv_file` itself is the
/// walk's collapsed entry).
fn collect_peer_paths(entry_path: &Path) -> Vec<PathBuf> {
    let mut out = vec![entry_path.to_path_buf()];
    let Some(dir) = entry_path.parent() else { return out; };
    let index = nv_dir_index(dir);
    let Some(my_decl) = index
        .iter()
        .find(|e| e.path.as_path() == entry_path)
        .and_then(|e| e.decl.clone())
    else {
        return out;
    };
    for e in index.iter() {
        if e.path.as_path() == entry_path {
            continue;
        }
        if e.decl.as_ref() != Some(&my_decl) {
            continue;
        }
        out.push(e.path.clone());
    }
    out
}

/// Plan 221.1 №158: demangle a Nova codegen fn C-symbol
/// (`nova_fn_<len><seg><len><seg>…`, Itanium-style length-prefixed segments
/// — see `emit_c.rs`'s `mangle_fn`/generic `nova_fn_<modpath>_<name>`
/// scheme) into `(module_path_segments, short_fn_name)`. Returns `None` for
/// anything that doesn't fit the scheme — synthetic names like
/// `nova_fn_main_impl`, `nova_test_<description>_<idx>`, `Nova_<Effect>_<op>`
/// dispatch shims, or the collision-disambiguated `nova_fn_<mod>_f<id>_<name>`
/// variant (Plan 209/emit_c.rs `mangle_fn` file-id fallback) — callers must
/// treat `None` as "this frame isn't attributable", not as an error, and
/// keep looking at the NEXT stack frame.
fn demangle_nova_fn(sym: &str) -> Option<(Vec<String>, String)> {
    let rest = sym.strip_prefix("nova_fn_")?;
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    let mut segs: Vec<String> = Vec::new();
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None; // no length prefix here — not this mangling scheme
        }
        let len: usize = rest[start..i].parse().ok()?;
        if len == 0 || i + len > rest.len() {
            return None;
        }
        segs.push(rest[i..i + len].to_string());
        i += len;
    }
    if segs.len() < 2 {
        // need at least one module segment + the fn's own short name
        return None;
    }
    let short_name = segs.pop().unwrap();
    Some((segs, short_name))
}

/// Plan 221.1 №158: parse `segv_diag.c`'s `_nova_segv_veh` stack-trace block
/// (`  #NN <addr>  <module>!<name>+0x<disp>  (<file>:<line>)`, printed to
/// stderr only when `NOVA_DIAG_SEGV=1` — forced on above for merged CUs)
/// into an ordered list of raw symbol names (frame 0 = crash site first).
/// `name == "?"` (SymFromAddr failed to resolve, e.g. runtime/libc frames
/// past the fiber entry) is skipped — never fed to `demangle_nova_fn` as a
/// spurious "match".
fn parse_segv_stack_frames(stderr: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in stderr.lines() {
        let t = line.trim_start();
        if !t.starts_with('#') {
            continue;
        }
        let Some(bang) = t.find('!') else { continue; };
        let after = &t[bang + 1..];
        let Some(plus) = after.find("+0x") else { continue; };
        let name = &after[..plus];
        if name.is_empty() || name == "?" {
            continue;
        }
        out.push(name.to_string());
    }
    out
}

/// Plan 221.1 №158: best-effort honest attribution for a merged
/// (folder-module) CU's genuine RUN-FAIL crash. Walks the SEGV-DIAG stack
/// trace (`parse_segv_stack_frames`, present in `stderr` only because the
/// run step forced `NOVA_DIAG_SEGV=1` for this CU — see the `run_cmd.env`
/// call above) top-down (frame 0 = crash site), demangling each frame's
/// symbol (`demangle_nova_fn`) until one succeeds, then checks which
/// peer SOURCE FILE actually declares a top-level `fn <short_name>(` /
/// `fn <short_name> (` matching it (peer files all share the SAME `module
/// X` — the short name alone, no module-path disambiguation needed).
///
/// Returns `Some(path)` ONLY on an unambiguous single-file match for SOME
/// frame; `None` when there's no SEGV-DIAG block at all (e.g. an `abort()`/
/// non-access-violation crash — `nv_panic`'s own last-resort path, or a
/// stack-overflow that never reaches the VEH), no frame demangles, or a
/// demangled name matches zero or MORE THAN ONE peer file (ambiguous —
/// honesty requires refusing to guess, not picking the first alphabetically
/// the way the OLD bug did one level up). Callers must render `None` as an
/// explicit "не определён" + full candidate list, never silently fall back
/// to naming a file.
fn attribute_merged_cu_crash(stderr: &str, peer_paths: &[PathBuf]) -> Option<PathBuf> {
    for sym in parse_segv_stack_frames(stderr) {
        let Some((_, short_name)) = demangle_nova_fn(&sym) else { continue; };
        let needle_a = format!("fn {}(", short_name);
        let needle_b = format!("fn {} (", short_name);
        let matches: Vec<&PathBuf> = peer_paths.iter()
            .filter(|p| {
                std::fs::read_to_string(p)
                    .map(|src| src.contains(&needle_a) || src.contains(&needle_b))
                    .unwrap_or(false)
            })
            .collect();
        if matches.len() == 1 {
            return Some(matches[0].clone());
        }
        // Zero or ambiguous match for THIS frame — try the next one instead
        // of guessing.
    }
    None
}

/// Plan 52 Ф.9: возвращает `(codegen_warnings, lint_warnings)` — последние
/// используются для `EXPECT_COMPILE_WARNING` сверки. Lints вызываются
/// после type-check, ДО desugar — иначе MapLit/RecordLit-узлы уже
/// заменены на Block'и, и lint check_map_literal_lints не сработает.
///
/// Plan 260 measure 8: can `tc` compile several translation units? The
/// multi-TU compile path has arms for clang and gcc only. THIS is what keeps
/// an MSVC run on the single-`.c` path now that multi-TU is on by default.
pub fn multi_tu_capable(tc: &Toolchain) -> bool {
    !matches!(tc, Toolchain::Msvc { .. })
}

/// Entries in the resolved module, including test-only sibling files.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TestEntry {
    Missing,
    Single,
    Mixed,
}

type TestCodegenOutput = (Vec<String>, Vec<String>, TestEntry, CodegenArtifact);

/// Plan 209 Ф.2: which shape `codegen_to_c` produced.
///
/// `Single` — the existing/default behavior, UNCHANGED: a single `.c`
/// already written to `<out_dir>/<stem>.c`, byte-identical to
/// pre-209 (`NOVA_MULTI_TU` unset, or the CU is under the split threshold).
///
/// `Split` — multi-TU (env `NOVA_MULTI_TU=1` AND the CU exceeds the Ф.1
/// threshold, `CEmitter::emit_module_multi_tu` / `EmitOutput::Split`):
/// `common_h`/`parts` are held IN MEMORY here — NOT written next to `path`
/// (there is no single "`the` `.c`" for this CU anymore). `run_one` hands
/// them to `compile_multi_tu_to_exe`, which writes them under the test's
/// own per-test `obj_dir` instead.
#[derive(Clone)]
enum CodegenArtifact {
    Single,
    Split { common_h: String, parts: Vec<String> },
}

/// Plan 48 Ф.7.6: `mono_depth` — optional CLI override для
/// CEmitter.mono_depth_limit (None = default из env var или 500).
///
/// [M-standalone-out-of-tree-interp-sb-typedef]: `repo`/`stdlib_dir` are the
/// CALLER's already-resolved project root + std-source-root (CWD-based
/// `find_repo_root()`, see `TestBuildOpts::repo` doc-comment) — NOT
/// re-derived here from `path`'s own filesystem location. A `.nv` file
/// living outside the project tree (e.g. a `%TEMP%` probe file) has no
/// `nova.toml` ancestor of its OWN, but it still belongs to the project that
/// invoked `nova test` — exactly like `nova build` (`cmd_build`) already
/// treats it, threading its own CWD-resolved `repo`/`stdlib_dir` through to
/// `resolve_imports_inline`/`resolve_embeds` unconditionally.
fn codegen_to_c(
    path: &Path,
    src: &str,
    mono_depth: Option<usize>,
    contracts_mode: ast::ContractsMode,
    repo: &Path,
    stdlib_dir: &Path,
    // WHERE THE `.c` GOES. Until 2026-09-08 it went NEXT TO THE SOURCE
    // (`path.with_extension("c")`), so a `nova test-build` left an artefact
    // inside someone's source tree -- the owner reported exactly that, a
    // `.c` sitting beside its `.nv`. `nova build` had long written its `.c`
    // into a temp dir with automatic cleanup; only this path had not caught up.
    out_dir: &Path,
    // Plan 260 measure 8: can the selected C toolchain compile several
    // units? `false` keeps this CU as one `.c` even with multi-TU on.
    multi_tu_capable: bool,
) -> Result<TestCodegenOutput, String> {
    // Plan 57.D.1: PerfTimer wraps вокруг каждого pass. Markers эмитятся
    // если NOVA_PERF_TIMER=1, accumulated если NOVA_PERF_TIMER_AGGREGATE=1.
    let (mut module, parser_warnings) = {
        let _t = crate::perf_timer::PerfTimer::new("parse");
        parser::parse_collecting_warnings(src).map_err(|d| d.render(src, &path.to_string_lossy()))?
    };
    // Plan 42 D29 rev-3: detect — is this file a peer of folder-module?
    // Folder-module = parent dir содержит >1 .nv files, и все они
    // объявляют тот же `module X`. Если да — manifest check использует
    // is_folder_module=true (parent.X rule).
    let is_folder_module = is_folder_module_peer(path);
    // `[M-oot-dash-module-name-e78]` (2026-07-21): a file outside `repo`
    // (the SAME CWD-resolved project root already threaded below into
    // `resolve_imports_inline*`, per `[M-standalone-out-of-tree-interp-sb-typedef]`)
    // is exempt from D78 — `find_manifest` inside `check_module_path_with_kind`
    // walks to the nearest ancestor `nova.toml` regardless of which project
    // invoked `nova`, so a file living e.g. under a shared `%TEMP%` scratch
    // tree can land under a wholly UNRELATED leftover manifest several
    // directories up and get its `parent.target` rule wrongly enforced.
    // In-tree files (the overwhelming case) are untouched (δ0).
    let skip_d78_oot = manifest::is_outside_repo(path, repo);
    // Bug fix 2026-06-01: emit W_D78_REV1_DEPRECATED warning instead of
    // silent acceptance для rev-1 legacy declarations.
    let d78_result = if skip_d78_oot {
        Ok(manifest::ModulePathCheck::Rev3)
    } else {
        manifest::check_module_path_with_kind(path, &module.name, is_folder_module)
    };
    match d78_result {
        Ok(manifest::ModulePathCheck::Rev3) => {}
        Ok(manifest::ModulePathCheck::Rev1Deprecated(msg)) => {
            eprintln!("warning: {}", msg);
        }
        Err(s) => return Err(s.to_string()),
    }

    // Plan 35 R31 (unified pipeline): cross-file resolve через inline
    // expansion. Тот же codepath что в `nova-cli::cmd_build`. Без этого
    // `nova test foo.nv` с `import std.X.Y` падает «cannot resolve
    // iterator type 'nova_int'».
    // Plan 35 sub-plan 35.A R27: prelude auto-import работает даже когда
    // user не делает explicit import — поэтому вызываем resolve_imports_inline
    // безусловно (resolver сам auto-добавит prelude если файл существует).
    // Plan 162.2 Ф.2: collect cross-module signatures before type-check so
    // that is_known_type / is_known_fn can answer cross-module questions during
    // check_module_with_sig_table (suppresses false E_UNKNOWN_PROTOCOL /
    // E_BOUND_UNKNOWN / E7401 for symbols from transitively imported modules).
    // [M-standalone-out-of-tree-interp-sb-typedef]: `repo`/`stdlib_dir` are
    // the caller's CWD-resolved project root (see fn doc-comment above) —
    // used unconditionally, same as `nova build`. Previously this branched
    // on `find_repo_root_from(path)` (a walk from `path`'s OWN directory),
    // which returned `None` — silently skipping this entire block, INCLUDING
    // the implicit `std.prelude` auto-import — for any `.nv` file living
    // outside a `nova.toml` tree.
    // Plan 35 R31 / Plan 262 Ф.А.1-bis (registry №531, unified pipeline):
    // cross-file resolve + sig-table + embed-resolve + serde-derive
    // injection + alpha_rename + number_exprs, all via
    // `crate::check_pipeline::prepare_module_for_check_with` — the same
    // shared function `nova check`/`nova build`/the doc-test runner/
    // nova-lsp use (see that module's doc comment for the full rationale).
    // `include_test_peers=true` — Plan 42 правило F: test mode includes
    // `*_test.nv` peers.
    // [M-standalone-out-of-tree-interp-sb-typedef]: `repo`/`stdlib_dir` are
    // the caller's CWD-resolved project root (see fn doc-comment above) —
    // used unconditionally, same as `nova build`.
    let (embed_dir_warnings, sig_table_opt, resolved_types) = {
        let _t = crate::perf_timer::PerfTimer::new("imports-resolve");
        let prepared = crate::check_pipeline::prepare_module_for_check_with(
            path, &mut module, repo, stdlib_dir, /* include_test_peers */ true,
            |m| {
                // Plan 180: inject SERDE synthesized methods
                // (`#impl(Serialize/Deserialize)`) BEFORE numbering +
                // type-check so their bodies are type-checked + annotated
                // (codegen's annotation-free infer cannot resolve serde's
                // cross-method return types). Non-serde protocols
                // (Equal/…/Display/Debug) inject AFTER check (below) —
                // some of their bodies are intentionally not
                // type-checkable. Must run between embed-resolve and
                // alpha-rename (synthesized bodies share the uniquify
                // invariant) — `prepare_module_for_check_with`'s extension
                // point exists for exactly this, same as `nova build`'s use.
                crate::protocols::auto_derive::inject_synthesized_methods_filtered(
                    m, |p| p == "Serialize" || p == "Deserialize");
            },
        )
        .map_err(|e| match e {
            crate::check_pipeline::PrepareError::Import(e) => format!("import resolution: {:#}", e),
            crate::check_pipeline::PrepareError::FromItems(diags) |
            crate::check_pipeline::PrepareError::StaticPacks(diags) |
            crate::check_pipeline::PrepareError::Embed(diags) => {
                // module.peer_files is already populated (import-resolve —
                // step 1 of `prepare_module_for_check_with` — succeeded
                // before embed-resolve failed), so a SourceMap built from
                // it here still attributes each diagnostic's span to the
                // right peer file, same as the success path below.
                let source_map = crate::diag::SourceMap::from_peer_files(&module.peer_files, path, src);
                diags
                    .iter()
                    .map(|d| d.render_with_map(&source_map))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        })?;
        (prepared.embed_warnings, prepared.sig_table, prepared.resolved_types_seed)
    };

    // [M-vec-access-e7320-as-bytes-str] variant D (span-misrender fix,
    // 2026-07-07): every diagnostic rendered below this point runs on the
    // FULLY-MERGED module — spans may carry a `file_id` pointing at an
    // imported peer file, not `path`/`src` (Plan 35 Ф.0 wired `file_id` into
    // `Span`, but `codegen_to_c` still rendered every diagnostic through
    // `SrcResolver::Single { source: src, file: path }`, which ignores
    // `span.file_id` entirely — cross-file errors printed at the ENTRY
    // file's line/col instead of the true one). `render_with_map` (diag.rs)
    // resolves per-span via a `SourceMap`.
    //
    // [M-crossmerge-diagnostic-sourcemap-file-id-misattribution] (№132,
    // 2026-07-26): this used to build the map by pushing `module.peer_files`
    // in vector order and letting `SourceMap::register`'s auto-increment
    // assign ids POSITIONALLY — on the false assumption that insertion
    // order into `peer_files` always matches ascending `file_id` order.
    // That assumption breaks already for a single multi-peer folder module
    // (the resolver allocates every peer's id up front in PASS 1, then
    // pushes peers one at a time in PASS 2, recursing into each peer's own
    // imports — which pushes THAT peer's transitively-reached peer_files
    // with HIGHER ids — before pushing the NEXT (alphabetically later)
    // sibling peer of the SAME folder, whose id is LOWER than what was
    // just pushed). Diamond dependency graphs (e.g. `std` reachable both
    // directly and transitively through `http`) just made the resulting
    // id/position drift observable at scale (integrator repro:
    // `nova-polaris test src --strict-effects` → 38 of 39 diagnostics with
    // correct MESSAGE but garbage `file:line`, e.g. landing on
    // `http/src/mime.nv` for a `std`-side effect diagnostic). Fixed by
    // `SourceMap::from_peer_files`, which looks up each `file_id` EXPLICITLY
    // (`HashMap<FileId, &PeerFile>`) rather than trusting push order — same
    // robust pattern `nova-cli::build_source_map` already used. Peer source
    // text isn't kept post-parse, so non-entry files are re-read from disk
    // (diagnostic path only — no perf concern).
    let source_map = crate::diag::SourceMap::from_peer_files(&module.peer_files, path, src);

    // Plan 140 Ф.3 (D24 amend): capture ModuleEnv. `check_module` runs the
    // VerificationPipeline (types/mod.rs `env.proven_contracts = report.proven`)
    // on THIS build path — proven contracts must be fed to codegen below for
    // zero-cost elision. Previously the env was discarded → proven set empty
    // on the test-build path → proven contracts were NOT elided (R4: pipeline
    // ran but proven was never wired to the emitter).
    // Plan 162.2 Ф.2: use check_module_with_sig_table when sig_table available.
    let mut module_env = {
        let _t = crate::perf_timer::PerfTimer::new("type-check");
        match sig_table_opt {
            Some(sig_table) => types::check_module_with_sig_table(&module, sig_table),
            None => types::check_module(&module),
        }
        .map_err(|errs| {
            errs.iter()
                .map(|d| d.render_with_map(&source_map))
                .collect::<Vec<_>>()
                .join("\n")
        })?
    };
    // Plan 172.1 U.4.1: hand the literal resolved-type seed to ModuleEnv.
    // Plan 172.1 U.4.4(b): merge the checker's semantic Ident annotations OVER the seed.
    let checker_annotations = std::mem::take(&mut module_env.resolved_types);
    module_env.resolved_types = resolved_types;
    module_env.resolved_types.extend(checker_annotations);
    let value_sum_plan = crate::codegen::CEmitter::plan_value_sums(&module, &module_env.resolved_types);
    // Plan 174 (D409): auto-return lowering для `-> @` тел. check_module выше
    // уже отгейтил E_EXPLICIT_SELF_RETURN на as-written AST; эта мутация
    // синтезирует `@` на implicit exit'ах, переиспользуя существующую
    // emission manual pre-D409 формы (self_return_lower.rs doc).
    crate::self_return_lower::lower_module(&mut module);
    // Plan 52 Ф.9: lints — ПОСЛЕ check_module (типы validated), ДО
    // desugar (lints видят MapLit-узлы). Возвращаются caller'у для
    // EXPECT_COMPILE_WARNING сверки.
    let mut lint_warnings: Vec<String> = {
        let _t = crate::perf_timer::PerfTimer::new("lints");
        crate::lints::lint_module(&module)
            .iter()
            .map(|w| w.diag.render_with_map(&source_map))
            .collect()
    };
    // Plan 210: embed_dir's W_EMBED_DIR_* (captured earlier, before this
    // pipeline point) join the same lint_warnings stream — this is what
    // `EXPECT_COMPILE_WARNING` matches against (§9.1 warning-канал fix).
    // Preserve the entry location for reasoned warning pins. Include
    // only the header, so marker text in source snippets cannot match.
    lint_warnings.extend(parser_warnings.into_iter().map(|w| {
        let (line, col) = crate::diag::byte_to_line_col(src, w.span.start);
        format!("{}:{line}:{col}: warning: {}", path.display(), w.message)
    }));
    for w in &embed_dir_warnings {
        lint_warnings.push(w.diag.render_with_map(&source_map));
    }
    // Registry 221.1 #1055: manifest warnings of the package under test
    // (e.g. `W_FFI_ARRAY_UNTERMINATED` -- an `[ffi]` array that never
    // closes) join the same stream, so `EXPECT_COMPILE_WARNING` can pin
    // them and the runner is not silent about a manifest it read wrong.
    if let Some(pkg_dir) = crate::manifest::find_package_dir(path) {
        let toml_path = pkg_dir.join("nova.toml");
        if let Some(m) = crate::manifest::parse_manifest(&toml_path, &pkg_dir) {
            for w in crate::manifest::manifest_warnings(&m, &toml_path) {
                lint_warnings.push(format!("{} [{}]", w.message, w.code));
            }
        }
    }
    // Ф.7.4 (Plan 33.6): verify-warnings (W2401/W2402) тоже dispatch'им в lint stream.
    // Plan 140 Ф.3: proven contracts уже получены через `module_env` выше
    // (check_module → VerificationPipeline). Этот вызов остаётся ТОЛЬКО ради
    // verify-warnings, которые check_module глушит (types/mod.rs: `report.warnings`
    // intentionally silent). Proven set здесь намеренно НЕ используется.
    {
        let _t = crate::perf_timer::PerfTimer::new("verify");
        let verify_report = crate::verify::verify_module(&module);
        for w in &verify_report.warnings {
            lint_warnings.push(w.render_with_map(&source_map));
        }
    }
    {
        // Plan 114.4.2 (D199) Ф.3: const fn AST rewrite + codegen drop.
        // Runs ПЕРЕД annotate-maps/desugar чтобы они уже видели literals.
        let _t = crate::perf_timer::PerfTimer::new("const-fn-rewrite");
        let cfn_errs = crate::const_fn_eval::rewrite_const_fn_calls_with_layout(&mut module, &value_sum_plan);
        if !cfn_errs.is_empty() {
            return Err(cfn_errs.iter()
                .map(|d| d.render_with_map(&source_map))
                .collect::<Vec<_>>()
                .join("\n"));
        }
    }
    {
        // Plan 114.4.4.5 V4.1: monomorphize mixed const fns.
        let _t = crate::perf_timer::PerfTimer::new("const-fn-mono");
        let mono_errs = crate::const_fn_mono::specialize_mixed_const_fns(&mut module);
        if !mono_errs.is_empty() {
            return Err(mono_errs.iter()
                .map(|d| d.render_with_map(&source_map))
                .collect::<Vec<_>>()
                .join("\n"));
        }
    }
    {
        // Plan 126.2 Ф.2: inject the NON-serde synthesized built-in protocol
        // methods (Equal/Hash/Clone/Compare/Display/Debug) into module.items so
        // codegen emits C bodies and operator dispatch (`==`/`<`/`.clone()`/…)
        // resolves them. After check_module; serde was already injected pre-check
        // (this pass skips it — already provided). User-explicit methods win.
        let _t = crate::perf_timer::PerfTimer::new("auto-derive-inject");
        crate::protocols::auto_derive::inject_synthesized_methods(&mut module);
    }
    {
        let _t = crate::perf_timer::PerfTimer::new("annotate-maps");
        types::annotate_map_literals(&mut module, &module_env);
    }
    {
        let _t = crate::perf_timer::PerfTimer::new("desugar");
        crate::desugar::desugar_module(&mut module);
    }
    {
        let _t = crate::perf_timer::PerfTimer::new("effects-infer");
        types::infer_effects(&mut module);
    }
    {
        let _t = crate::perf_timer::PerfTimer::new("callnorm");
        crate::callnorm::normalize_module(&mut module, &module_env.resolved_callees);
    crate::chain_norm::normalize_checked_chains_module(&mut module, &module_env);
    }
    // Plan 123.1 (D217): method-local receiver field caching. AST-pass
    // вставляет prefix-let `let _at_<F> = @<F>` для ro-fields accessed
    // ≥ threshold times — устраняет redundant `self->X` derefs в .c
    // output. Pass — pure AST→AST трансформация, semantic equivalence
    // guaranteed (D217 §1). Escape hatch — env var NOVA_FIELD_CACHE=0
    // или CLI flag (см. cmd_test_all). Threshold default 2, max 8
    // per fn.
    {
        let _t = crate::perf_timer::PerfTimer::new("field-cache");
        let cfg = crate::field_cache::FieldCacheConfig::from_env_or_default();
        crate::field_cache::cache_module(&mut module, &cfg);
    }
    // 172.1.2 post-normalize канал (2026-07-04): нормализации/field_cache
    // создают синтетические узлы (UNSET id) — канал чекера для них недостижим
    // по построению. Нумеруем ТОЛЬКО их (оффсет 2^30, существующие id
    // стабильны) и ПЕРЕ-ЧЕКАЕМ нормализованное дерево (annotate-only: ошибки
    // подавляются — семантика сохранена нормализациями, повторные диагностики
    // не нужны); канал заменяется полным (чек на ТОМ ЖЕ дереве, что эмитится —
    // §0-целевая форма). Err пере-чека → остаёмся на старом канале (degrade).
    let module_env = {
        let _t = crate::perf_timer::PerfTimer::new("post-normalize-annotate");
        let extra_lits = crate::number_exprs::number_unset_exprs(&mut module);
        match types::check_module(&module) {
            Ok(mut env2) => {
                for (k, v) in extra_lits { env2.resolved_types.entry(k).or_insert(v); }
                for (k, v) in module_env.resolved_types.iter() {
                    env2.resolved_types.entry(*k).or_insert_with(|| v.clone());
                }
                // proven-наборы/callees из ПЕРВОГО чека сохраняем при пустых.
                if env2.proven_contracts.is_empty() {
                    env2.proven_contracts = module_env.proven_contracts.clone();
                }
                env2
            }
            Err(_) => module_env,
        }
    };

    // [M-runner-testless-units-main-impl]: does this compilation unit have
    // a runnable entry point? `nova_fn_main_impl` is only emitted (see
    // emit_main_wrapper/emit_nova_main in codegen/emit_c.rs) when the FINAL
    // merged module (post folder-module peer-merge/imports above) has ≥1
    // `test "..."` block or an explicit top-level `fn main()`. `bench`-only
    // modules don't count — bench_mode is off on the `nova test` path, so
    // the bench branch of emit_main_wrapper never fires here (bench items
    // ignored под nova test/nova build per D57 doc-comment on Item::Bench).
    // Checked on `module` (not raw `src`) so folder-module CUs whose tests
    // live in a peer file (not the alphabetically-first entry) are still
    // detected correctly.
    let tests = module.items.iter().any(|it| matches!(it, ast::Item::Test(_)));
    let main = module.items.iter().any(|it| matches!(it, ast::Item::Fn(f) if f.name == "main"));
    let entry = match (tests, main) {
        (true, true) => TestEntry::Mixed,
        (false, false) => TestEntry::Missing,
        _ => TestEntry::Single,
    };

    let (emit_output, warnings) = {
        let _t = crate::perf_timer::PerfTimer::new("codegen");
        let mut emitter = CEmitter::new();
        if entry == TestEntry::Mixed {
            emitter.set_mixed_test_entry();
        }
        emitter.set_multi_tu_enabled(crate::codegen::multi_tu_requested(
            multi_tu_capable,
            std::env::var("NOVA_MULTI_TU").ok().as_deref(),
        ));
        emitter.set_source_for_annotations(src.to_string());
        // Plan 140.1 Ф.2 (D24/D13 amend): source file name for the
        // location-first contract/assert diagnostic prefix.
        {
            let fname = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            emitter.set_source_file_name(fname);
        }
        if let Some(n) = mono_depth {
            emitter.set_mono_depth_limit(n);
        }
        // Plan 194 A2.1 (замена Plan 140 Ф.2): build-policy режим. Legacy
        // `off` retired — недоказанные проверяются под всеми тремя значениями.
        emitter.set_contracts_mode(contracts_mode);
        // Plan 140 Ф.3 (D24 amend): feed Z3/Trivial-proven contracts from the
        // VerificationPipeline (run inside check_module above) so proven
        // requires/ensures are elided at codegen (zero-cost). Without this the
        // proven set is empty → every contract is runtime-checked even when
        // statically proven. Безопасный degrade без Z3 (TrivialBackend proves
        // a smaller class → больше runtime-checked, не unsafe).
        emitter.set_proven_contracts(&module_env.proven_contracts);
        // Plan 140.2 Part B (D257 / B.4): proven index-сайты для элизии bounds-check.
        emitter.set_proven_index_sites(&module_env.proven_index_sites);
        emitter.set_proven_index_sites_contract(&module_env.proven_index_sites_contract);
        // Plan 172.1 U.4.1: feed per-Expr resolved-type annotations to the emitter.
        emitter.set_resolved_types(&module_env.resolved_types);
        emitter.set_newtype_projections(&module_env.newtype_projections);
        emitter.set_select_endpoints(&module_env.select_endpoints);
        emitter.set_trailing_results(&module_env.trailing_results);
        emitter.set_value_sum_plan(value_sum_plan);
        // №279: feed the per-pattern resolved-sum-name channel to the emitter.
        emitter.set_pattern_variant_types(&module_env.pattern_variant_types);
        // №658: feed the bare-variant-ctor channel (call-site ExprId → (sum
        // simple name, variant decl index)) — consulted before the name-based
        // debt_find_variant_ctx heuristics.
        emitter.set_resolved_variant_ctors(&module_env.resolved_variant_ctors);
        // №2593: feed the proven-constant channel the checker populated.
        emitter.set_proven_const_values(&module_env.proven_const_values);
        // Plan 172.1 U.4.3: feed the resolved-callee channel (ExprId → chosen callee
        // FnDecl.span) so codegen reads its OWN view of the chosen callee instead of
        // re-resolving the overload (§0). Stage (a): equivalence-assert (debug).
        emitter.set_resolved_callees(&module_env.resolved_callees);
        emitter.set_static_bound_facts(&module_env);
        emitter.fixed_views.clone_from(&module_env.fixed_views);
        emitter.array_clones.clone_from(&module_env.array_clones);
        emitter.set_lock_codegen_facts(&module_env.lock_transfer_calls, &module_env.lock_synchronous_callbacks);
        // Plan 196.5 Stage-A: feed the per-call subst-value channel (mirrors
        // set_resolved_callees above).
        emitter.set_node_substs(&module_env.node_substs);
        emitter.set_tuple_call_choices(&module_env.tuple_call_choices);
        // Plan 209 Ф.2: `emit_module_multi_tu` back-compat wrapper — runs the
        // IDENTICAL emission `emit_module` always ran, then only if
        // `NOVA_MULTI_TU=1` AND the CU exceeds the Ф.1 threshold does it hand
        // off to `split_tu`. Under any other condition it returns
        // `EmitOutput::Single` wrapping the EXACT SAME string `emit_module`
        // would have produced (Ф.1 A4 doc) — the `Single` arm below is
        // therefore byte-identical to the pre-209 write.
        let cu_name = unique_c_base(path);
        emitter.emit_module_multi_tu(&module, &cu_name)
            .map_err(|error| error.render_with_map(&source_map))?
    };
    let artifact = match emit_output {
        crate::codegen::EmitOutput::Single(c_code) => {
            // Имя прежнее, каталог другой: `<out_dir>/<stem>.c` вместо
            // соседства с исходником. Имя не трогаем намеренно — по нему
            // ориентируются снимки корпуса и человек в отладке.
            let out_path = out_dir.join(format!("{}.c", unique_c_base(path)));
            std::fs::write(&out_path, &c_code).map_err(|e| {
                format!(
                    "failed to write {}: {:#}",
                    out_path.display(),
                    e
                )
            })?;
            CodegenArtifact::Single
        }
        crate::codegen::EmitOutput::Split { common_h, parts } => {
            CodegenArtifact::Split { common_h, parts }
        }
    };
    Ok((warnings, lint_warnings, entry, artifact))
}

// ---------- test-all: walk + summary ----------

pub struct TestAllOpts<'a> {
    /// [36.D.1] One or more directories/files to scan. Replaces single tests_dir
    /// + include_stdlib. Display names are built relative to cwd.
    pub input_dirs: &'a [PathBuf],
    /// Kept for fallback when input_dirs is empty.
    pub tests_dir: &'a Path,
    pub filter: Option<&'a str>,
    pub mode: Mode,
    pub toolchain: Toolchain,
    pub cg_include: &'a Path,
    pub rt_dir: &'a Path,
    pub tmp_dir: &'a Path,
    pub keep_artifacts: bool,
    /// Plan 22: libuv path (None = auto-detect через rt_dir/libuv).
    pub libuv: Option<LibuvConfig>,
    /// Native compiler and linker timeout, and default executable timeout (60 s).
    pub timeout: Duration,
    /// Plan 26 Ф.3: количество worker-threads для параллельного прогона.
    /// 1 = sequential (legacy mode). Default `num_cpus()`.
    pub jobs: usize,
    /// Plan 26 Ф.4: формат output. `Text` (default) — human-friendly,
    /// `Json` (one event per line) — для CI parser'ов, `Tap` — TAP-13.
    pub format: OutputFormat,
    /// Plan 26 Ф.9: verbose/quiet mode.
    pub verbosity: Verbosity,
    /// Plan 26 Ф.5: путь к test-cache (None = cache disabled).
    pub cache_dir: Option<&'a Path>,
    /// Plan 26 Ф.10: путь к last-results.json — для --rerun-failed.
    /// None = не писать results на диск.
    pub results_file: Option<&'a Path>,
    /// Если true: фильтровать только тесты которые были fail/timeout
    /// в `results_file`. Если results_file нет или unreadable — error.
    pub rerun_failed: bool,
    /// Plan 26 Ф.12: количество retry для **transient** fail'ов
    /// (AV-race `cannot open output file`, etc.). 0 = no retry.
    /// Default 0 в CLI, типичное значение для CI = 2.
    pub retries: u32,
    /// Plan 27 Ф.1: GC backend. Propagated to every TestBuildOpts → BuildOpts.
    pub gc_kind: GcKind,
    /// Plan 27 Б.5: перечислить тесты без запуска (--list).
    pub list_only: bool,
    /// Plan 27 Б.5: фильтровать тесты из файла (--filter-from <path>).
    /// Exact-match по display name, один тест на строку.
    pub filter_from: Option<&'a Path>,
    /// Plan 27 Б.7: seed для Fisher-Yates shuffle (--shuffle [SEED]).
    /// None = не перемешивать. 0 = случайный seed из system time.
    pub shuffle_seed: Option<u64>,
    /// Plan 36.D: skip patterns — substring match по display name.
    /// Example: `--skip std/runtime/` исключает все runtime тесты.
    /// Repeatable: `--skip A --skip B` исключает оба.
    pub skip: &'a [String],
    /// Plan 48 Ф.7.6: optional monomorphization-depth override.
    /// Propagated to every per-test TestBuildOpts so polymorphic-recursion
    /// guard уходит из hardcoded 500 в configurable CLI knob.
    pub mono_depth: Option<usize>,
    /// Plan 194 A2.1 (замена Plan 140 Ф.2 / D24 amend `contracts_off: bool`):
    /// build-policy режим для всего прогона. Propagated to every per-test
    /// TestBuildOpts. Default `Checked`. Legacy `off` убран.
    pub contracts_mode: ast::ContractsMode,
    /// Plan 169.1.1: test type + slow selection. Default = {Positive}, no slow.
    pub selection: TestSelection,
    /// [M-169-timing-report-regression-gate]: if > 0, after run_all report
    /// tests whose total elapsed_ms exceeds this threshold and exit with
    /// code 3. Default 0 (disabled).
    pub max_test_ms: u128,
    /// Plan 172.1 U.7.1: after the run, emit the CC-FAIL audit report
    /// (un-expected type-class CC-FAIL leaks on the corpus + a classification
    /// of every existing EXPECT_CC_ERROR fixture). Tooling-only, no codegen
    /// change. Default `false`. See [`print_cc_leak_report`].
    pub report_cc_leaks: bool,
    /// [M-standalone-out-of-tree-interp-sb-typedef]: propagated to every
    /// per-job `TestBuildOpts` — see its doc-comment.
    pub repo: &'a Path,
    pub stdlib_dir: &'a Path,
}

// ---------- Plan 26 Ф.13: graceful Ctrl+C ----------

use std::sync::atomic::{AtomicBool, Ordering};

/// Global cancellation flag. Set'ится из signal-handler'а при Ctrl+C
/// (SIGINT) и проверяется worker thread'ами перед каждым тестом.
/// Если true — worker'ы возвращают сразу, run_all возвращает partial
/// summary.
static CANCELLED: AtomicBool = AtomicBool::new(false);

/// Установить SIGINT/Ctrl+C handler. Idempotent — повторные вызовы
/// корректно ждут завершения первого install'а.
/// Внутри handler'а: atomic flag, **никаких** allocations (signal-safety
/// rules).
///
/// Plan 26 Ф.17 #3: 3-state machine для thread-safe idempotency.
/// Состояния: 0 = not started, 1 = installing, 2 = installed.
/// Без этого 2 одновременных вызова `swap(true)` могли вернуться **до**
/// того как первый закончил unsafe-блок.
pub fn install_cancel_handler() {
    use std::sync::atomic::AtomicU8;
    const STATE_NEW: u8 = 0;
    const STATE_INSTALLING: u8 = 1;
    const STATE_DONE: u8 = 2;
    static STATE: AtomicU8 = AtomicU8::new(STATE_NEW);

    // Пытаемся claim install slot: NEW → INSTALLING.
    match STATE.compare_exchange(
        STATE_NEW,
        STATE_INSTALLING,
        Ordering::SeqCst,
        Ordering::SeqCst,
    ) {
        Ok(_) => {
            // Мы owner — продолжаем install.
        }
        Err(STATE_DONE) => {
            // Уже установлен — return.
            return;
        }
        Err(_) => {
            // STATE_INSTALLING — другой thread в процессе. Spin до DONE
            // (install сам должен закончиться за микросекунды).
            while STATE.load(Ordering::SeqCst) != STATE_DONE {
                std::hint::spin_loop();
            }
            return;
        }
    }
    #[cfg(target_os = "windows")]
    {
        // SetConsoleCtrlHandler via raw Win32. Signature:
        //   BOOL WINAPI HandlerRoutine(DWORD dwCtrlType);
        // Возвращает TRUE = handled, FALSE = next handler.
        type PhandlerRoutine = unsafe extern "system" fn(u32) -> i32;
        extern "system" {
            fn SetConsoleCtrlHandler(handler: PhandlerRoutine, add: i32) -> i32;
        }
        unsafe extern "system" fn handler(_ctrl_type: u32) -> i32 {
            CANCELLED.store(true, Ordering::SeqCst);
            1 // TRUE — handled, не пускаем дефолтному terminate'у завершить
              // процесс мгновенно, дадим workers cleanup.
        }
        unsafe {
            SetConsoleCtrlHandler(handler, 1);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        // POSIX signal через `libc::signal`. Минимальный handler —
        // только atomic store.
        extern "C" {
            fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
        }
        const SIGINT: i32 = 2;
        const SIGTERM: i32 = 15;
        extern "C" fn handler(_sig: i32) {
            CANCELLED.store(true, Ordering::SeqCst);
        }
        unsafe {
            signal(SIGINT, handler);
            signal(SIGTERM, handler);
        }
    }
    // Plan 26 Ф.17 #3: mark install complete — concurrent callers spinning
    // на STATE_INSTALLING выйдут.
    STATE.store(STATE_DONE, Ordering::SeqCst);
}

/// Проверить установлен ли cancel-флаг. Worker thread'ы вызывают перед
/// каждым тестом — если true, прекращают забирать новые jobs.
pub fn is_cancelled() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}

/// Plan 26 Ф.12: classify whether outcome looks like transient AV/race
/// failure которую стоит retry'нуть. Real test fails (expectation mismatch,
/// codegen error) — НЕ retry'им, это были бы false-PASS.
pub fn is_transient_fail(outcome: &Outcome) -> bool {
    match outcome {
        Outcome::Fail { stage, .. } => match stage {
            // Linker race: lld-link / cl.exe не может открыть .exe потому
            // что AV держит handle от свежей сборки соседнего worker'а.
            // Также: `cannot open input file` (.obj locked).
            Stage::Cc { error } => {
                let e = error.to_lowercase();
                e.contains("cannot open output file")
                    || e.contains("cannot open input file")
                    || e.contains("being used by another process")
                    || e.contains("permission denied")
                    || e.contains("access is denied")
                    || e.contains("os error 5")
                    || e.contains("os error 32")  // ERROR_SHARING_VIOLATION
            }
            // Run-fail: AV может также блокировать запуск exe.
            Stage::Run { error } => {
                let e = error.to_lowercase();
                e.contains("being used by another process")
                    || e.contains("access is denied")
                    || e.contains("os error 5")
                    || e.contains("os error 32")
            }
            // Codegen errors, expectation mismatches, NoCFile — real fails.
            _ => false,
        },
        // Timeout — потенциально transient (heavy load), но обычно реальный hang.
        // Не retry'им по умолчанию — пользователь явно увидит и решит.
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Json,
    Tap,
    /// Plan 26 Ф.14: JUnit XML — стандарт CI (GitHub Actions, GitLab,
    /// Jenkins, Azure DevOps, TeamCity). Emit'ится только в summary
    /// (per-test events не stream'ятся; XML требует cumulative aggregate).
    Junit,
}

impl OutputFormat {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "text" => Ok(OutputFormat::Text),
            "json" => Ok(OutputFormat::Json),
            "tap" => Ok(OutputFormat::Tap),
            "junit" => Ok(OutputFormat::Junit),
            _ => Err(anyhow!("unknown format `{}` (expected text|json|tap|junit)", s)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verbosity {
    /// `--quiet` — print только FAIL lines + summary.
    Quiet,
    /// Default — print per-test PASS/FAIL + summary.
    Normal,
    /// `--verbose` — то же + stdout/stderr child процессов на PASS.
    /// (TODO: реальная capture-stdout, сейчас только маркер.)
    Verbose,
}

impl Verbosity {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "quiet" => Ok(Verbosity::Quiet),
            "normal" => Ok(Verbosity::Normal),
            "verbose" => Ok(Verbosity::Verbose),
            _ => Err(anyhow!("unknown verbosity `{}` (quiet|normal|verbose)", s)),
        }
    }
}

/// Plan 26 Ф.10: serializable record для last-results.json. Структура
/// stable, чтобы старые results-files оставались читаемы при minor-bumps.
/// Plan 169.1 Ф.1: split timing — compile_ms (codegen→C→cc), run_ms (exe execution).
/// Missing fields in old files decode as 0 (backward-compat).
#[derive(Debug, Clone)]
pub struct ResultRecord {
    pub name: String,
    pub passed: bool,
    pub elapsed_ms: u128,
    /// Time spent in codegen and native build, including a build timeout.
    pub compile_ms: u128,
    /// Time spent in test execution, including a runtime timeout.
    pub run_ms: u128,
}

/// Helper: best-effort `num_cpus()` без extra-deps. Stable API в std 1.59+.
pub fn default_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

/// Plan 22 F2: libuv MANDATORY. Auto-detect libuv submodule в rt_dir/libuv.
/// Если submodule initialized И libuv.lib built — возвращает LibuvConfig.
/// Если submodule нет либо build fails — eprintln + std::process::exit(1).
/// Plan 22 R7 «no busy-loops anywhere» absolute: no fallback path.
pub use nova_driver_support::native_runtime::*;

/// Сводный результат для `test-all`.
pub struct Summary {
    pub pass: usize,
    pub fail: usize,
    /// Plan 27 Ф.6: тесты пропущенные из-за AllocConstraint.
    /// Не входят в pass/fail — отдельная категория.
    pub skip: usize,
    pub results: Vec<(String, Status)>,
}

// ---------- Plan 27 Б.7: xorshift64 PRNG + Fisher-Yates shuffle ----------

/// xorshift64 — минимальный PRNG без extra deps.
/// Период 2^64-1. Достаточно для shuffling тест-листа.
struct Xorshift64(u64);

impl Xorshift64 {
    fn new(seed: u64) -> Self {
        // Seed 0 запрещён в xorshift; используем любое non-zero fallback.
        Xorshift64(if seed == 0 { 0xDEAD_BEEF_CAFE_1337 } else { seed })
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Случайное число в [0, n).
    fn next_usize(&mut self, n: usize) -> usize {
        if n <= 1 { return 0; }
        (self.next() % n as u64) as usize
    }
}

/// Fisher-Yates shuffle slice на месте.
fn shuffle<T>(slice: &mut [T], rng: &mut Xorshift64) {
    let n = slice.len();
    for i in (1..n).rev() {
        let j = rng.next_usize(i + 1);
        slice.swap(i, j);
    }
}

/// Seed из system time для --shuffle без аргумента.
fn random_seed() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
}

/// Plan 55 Ф.8: detect fixture directory — should be **excluded** from
/// test discovery. Fixtures = .nv files used as **input** для tooling
/// (e.g. `nova doc` ingestion samples in `nova_tests/doc/fixtures/`), не
/// настоящие tests (часто без `main`, без `test "..."` блоков).
///
/// Convention (production-grade, parity Rust `tests/data/`, Python `fixtures/`):
/// 1. Directory имя literally `"fixtures"` → skip recursively.
/// 2. Sentinel file `_fixture.toml` в каталоге → skip (explicit override).
///
/// Эти tests доступны через explicit `nova check <path>` или Plan 45
/// `nova doc` pipeline.
pub fn is_fixture_dir(dir: &Path) -> bool {
    // Convention: directory имя == "fixtures".
    if dir.file_name().and_then(|s| s.to_str()) == Some("fixtures") {
        return true;
    }
    // Explicit sentinel.
    if dir.join("_fixture.toml").is_file() {
        return true;
    }
    false
}

/// Plan 156: slow-lane selection mode for test discovery.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlowLane {
    /// Default `nova test`: skip `*_slow.nv` entirely (large/slow tests).
    Exclude,
    /// `--slow`: run normal tests AND `*_slow.nv`.
    Include,
    /// Internal discovery mode: run ONLY `*_slow.nv`.
    Only,
}

/// Test type determined by EXPECT_* header marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TestType {
    Positive,
    CompileError,
    Panic,
    Timeout,
    Exit,
}

/// Additive selection model: types = OR of enabled types, slow flag controls slow files.
/// Default = {Positive}, include_slow=false.
#[derive(Debug, Clone)]
pub struct TestSelection {
    pub types: std::collections::HashSet<TestType>,
    pub include_slow: bool,
}

impl Default for TestSelection {
    fn default() -> Self {
        let mut types = std::collections::HashSet::new();
        types.insert(TestType::Positive);
        TestSelection { types, include_slow: false }
    }
}

impl TestSelection {
    /// All types + slow (--full flag).
    pub fn full() -> Self {
        let mut types = std::collections::HashSet::new();
        types.insert(TestType::Positive);
        types.insert(TestType::CompileError);
        types.insert(TestType::Panic);
        types.insert(TestType::Timeout);
        types.insert(TestType::Exit);
        TestSelection { types, include_slow: true }
    }
}

/// [M-trap-tests-silent-skip-default-lane]: reason a file/folder-module entry
/// was excluded from `walk_nv_selected_ex`'s `out` (the file exists, was
/// discovered, but the active `TestSelection` doesn't run its lane). Before
/// this, `walk_nv_selected` just dropped these silently — `nova test
/// std/src/time/rt` (a dir holding only 3 legit `EXPECT_RUNTIME_PANIC` trap
/// tests) reported a bare "PASS: 0  FAIL: 0", indistinguishable from an
/// empty/typo'd directory. Every variant here becomes one visible SKIP row
/// (`SKIP <path> # <lane> lane — requires <hint>`) in the SAME `SKIP:` tally
/// as other `Outcome::Skipped` reasons (AllocBackend/SmtBackend/…) — a lane
/// exclusion is not a bug, but it must never look like zero tests exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneExclusion {
    /// File's `EXPECT_*` marker maps to a `TestType` not in `sel.types`
    /// (default run = `{Positive}` only — `EXPECT_RUNTIME_PANIC`/
    /// `EXPECT_COMPILE_ERROR`/`EXPECT_TIMEOUT`/`EXPECT_EXIT` all excluded).
    Type(TestType),
    /// `*_slow.nv` stem and `sel.include_slow == false` (D376). Distinct from
    /// `Type` because slow-ness is an orthogonal per-file suffix, not an
    /// `EXPECT_*` marker — a slow file can be any `TestType`.
    Slow,
    /// №453(а): confirmed folder-module (2+ peers, same `module X` decl —
    /// `is_folder_module_dir`) where NO peer contains a local `test "..."`
    /// block (`folder_module_has_tests` == false) — nothing to run
    /// standalone. Before this arm, the `is_folder_module` branch had no
    /// `else`: the directory was silently dropped, unlike the sibling
    /// checks for single files (`Type`, below at `:6507`-era) and `_slow`
    /// (`Slow`, above) which both honestly land in `excluded`. Measured
    /// fallout: 31 directories vanished with zero SKIP row (26
    /// `nova_tests.old`, 3 `spec_tests/conformance`, 2 `std/src` —
    /// `runtime/string`/`unicode`, by-design testless but still owed a
    /// visible SKIP per `test-conventions.md:670-680`). Distinct from
    /// `Type`/`Slow`: there is no `TestSelection` flag that unlocks this —
    /// the fix is adding a test to the module, not passing `--full` or
    /// `--slow`.
    NoLocalTests,
}

impl LaneExclusion {
    /// Human-facing lane name for the SKIP detail string.
    pub fn lane_name(self) -> &'static str {
        match self {
            LaneExclusion::Type(TestType::Positive) => "positive",
            LaneExclusion::Type(TestType::CompileError) => "compile-error",
            LaneExclusion::Type(TestType::Panic) => "runtime-panic",
            LaneExclusion::Type(TestType::Timeout) => "timeout",
            LaneExclusion::Type(TestType::Exit) => "exit",
            LaneExclusion::Slow => "slow",
            LaneExclusion::NoLocalTests => "no-tests",
        }
    }

    /// Flag that unlocks the lane — the fix for "this SKIP" the row names.
    /// `NoLocalTests` has no unlocking flag (nothing is selectable — there's
    /// no test to run); the text still slots into the same "requires <hint>"
    /// sentence as the flag-shaped hints.
    pub fn hint(self) -> &'static str {
        match self {
            LaneExclusion::Slow => "--slow",
            LaneExclusion::Type(_) => "--full",
            LaneExclusion::NoLocalTests => "a local `test \"...\"` block (nothing to run standalone)",
        }
    }
}

/// [M-d376-slow-suffix-folder-module-peer-merge]: process-wide "this `nova
/// test` invocation was asked to include `_slow` tests" flag, set ONCE by
/// `run_all` from `opts.selection.include_slow` before any entry is
/// compiled, read by `imports.rs`'s entry-sibling peer-merge.
///
/// Why this exists (in addition to inferring "is the entry itself `_slow`"
/// from its filename, which alone handles the SlowLane-based walker's
/// `SlowLane::Only` grouping — see `walk_nv_filtered_ex` — used only by
/// `nova check`/internal tests): `nova test`'s actual walker,
/// `walk_nv_selected`, groups a folder-module's peers (co-equal `.nv` files
/// declaring the same `module X`, e.g. nova-tls's `src/` root-peers) into
/// ONE compile-unit represented by a SINGLE alphabetically-first file —
/// `_slow`/non-`_slow` status of individual peers never changes WHICH file
/// is picked as that representative, only whether `_slow` peers are even
/// eligible to join the group's candidate pool. So for a folder-module, the
/// picked representative is (almost) never itself `_slow`, and a
/// per-entry-filename check alone would mean `--slow` can
/// never actually pull a folder-module's `_slow` peers into its CU. This
/// flag is the run-level signal that closes that gap: when the whole test
/// run opted into slow tests, ANY folder-module's peer-merge — not just one
/// whose representative happens to be `_slow` — includes its `_slow`
/// siblings too.
static TEST_RUN_INCLUDE_SLOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set once by `run_all` before test compilation starts. Thread-safe process
/// global — `nova test` compiles every selected entry within ONE process
/// (worker threads, not subprocesses), and `include_slow` is a single
/// run-wide decision from CLI flags, so a plain `AtomicBool` (no per-file
/// variance) is the correct, minimal mechanism — no need to thread a new
/// parameter through `codegen_to_c` and its many non-test callers (`nova
/// build`/`nova check`/IDE tooling), none of which have any notion of
/// "slow" at all.
pub fn set_test_run_include_slow(v: bool) {
    TEST_RUN_INCLUDE_SLOW.store(v, std::sync::atomic::Ordering::Relaxed);
}

/// Read by `imports.rs`'s entry-sibling peer-merge predicate.
pub fn test_run_include_slow() -> bool {
    TEST_RUN_INCLUDE_SLOW.load(std::sync::atomic::Ordering::Relaxed)
}

/// Plan 156: per-file slow-test suffix. A test file whose stem ends in
/// `_slow` (e.g. `collation_conformance_slow.nv`) is a large/slow test,
/// excluded from the default run, included via --slow or --full.
/// Peeled BEFORE `_test` and the OS-suffix (canonical `<core>[_<os>][_test][_slow]`)
/// so it composes with them. Zero per-file I/O: matched on the dirent name in
/// `walk_nv_filtered` — the file body is never read at default discovery.
pub fn is_slow_file_stem(stem: &str) -> bool { stem.ends_with("_slow") }

/// Peel the outermost `_slow` suffix (see [`is_slow_file_stem`] doc-comment
/// for the canonical suffix order). Shared by every `_slow`-aware peer/entry
/// scan in this crate ([M-d376-slow-suffix-folder-module-peer-merge]) —
/// `imports.rs`'s peer-merge predicate calls this instead of re-deriving its
/// own `strip_suffix("_slow")`.
pub fn strip_slow_suffix(stem: &str) -> &str {
    stem.strip_suffix("_slow").unwrap_or(stem)
}

/// Read the EXPECT_* marker from the first 30 lines of a .nv file.
/// Returns TestType based on the first matching marker found.
///
/// №1494: a marker is a MARKER LINE -- a `//` comment whose body STARTS with
/// `EXPECT_...`, the same reading `parse_expect` gives the expectations. Until
/// 2026-10-01 this lane door matched the substring anywhere in the line, so prose
/// that merely NAMED a marker chose the lane: `std/src/time/overflow_safe_test.nv`
/// says "Trap-поведение … (EXPECT_RUNTIME_PANIC)" in its header, landed in the
/// `--full`-only runtime-panic lane, and every CI std run (`nova test std/src`,
/// no `--full`) skipped it -- a test CI never ran, red the whole time (№1489).
/// Two readers of one marker disagreed; now there is one reading.
pub fn detect_test_type(path: &Path) -> TestType {
    use std::io::{BufRead, BufReader};
    let Ok(f) = std::fs::File::open(path) else { return TestType::Positive };
    let reader = BufReader::new(f);
    for raw in reader.lines().take(30) {
        let Ok(raw) = raw else { break };
        let Some(line) = marker_body(&raw) else { continue };
        if line.starts_with("EXPECT_COMPILE_ERROR") { return TestType::CompileError; }
        if line.starts_with("EXPECT_RUNTIME_PANIC") { return TestType::Panic; }
        // №453: `EXPECT_TIMEOUT_MS` — это БЮДЖЕТ ВРЕМЕНИ ИСПОЛНЯЕМОГО ТЕСТА
        // (`parse_timeout_ms`), а НЕ дорожка «ожидается зависание». Подстрочный
        // матч ниже уносил такие фикстуры в timeout-лейн, которого авторитетный
        // гейт (`--positive --compile-error`) не берёт, — и они молча выпадали из
        // проверки. Так выпало СЕМЬ фикстур, все про конкурентность и сеть, среди
        // них регресс на use-after-free, успевший перестать компилироваться
        // незамеченным. Гейт этого поймать не мог: уехавшая фикстура не даёт ни
        // PASS, ни FAIL, а число SKIP не ассертится (см. №453).
        if line.starts_with("EXPECT_TIMEOUT_MS")    { continue; }
        if line.starts_with("EXPECT_TIMEOUT")       { return TestType::Timeout; }
        if line.starts_with("EXPECT_EXIT")           { return TestType::Exit; }
        // №463: `EXPECT_LINT_WARNING` (CONV_RULES rule id) — как
        // `EXPECT_COMPILE_WARNING`, не заводит отдельную TestType-дорожку
        // (файл остаётся Positive: компилируется/запускается штатно, лишь
        // ДОПОЛНИТЕЛЬНО ассертит находку `nova lint`-реестра в run_one).
        // Explicit `continue`, а не молчаливый fallthrough — тот же приём,
        // что EXPECT_TIMEOUT_MS выше (№453): защищает от случайного
        // будущего substring-перехвата другой веткой этого цикла.
        if line.starts_with("EXPECT_LINT_WARNING")   { continue; }
    }
    TestType::Positive
}

/// Рекурсивный обход директории, возвращает все .nv файлы.
/// Plan 36: pub — используется в `nova check <dir>` flow.
/// Plan 55 Ф.8: skip fixture directories per `is_fixture_dir` convention.
pub fn walk_nv(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    // Explicit-path / `nova check <dir>` must see slow files too.
    walk_nv_filtered(root, out, SlowLane::Include)
}

/// Plan 156: slow-lane-aware variant of [`walk_nv`]. The default test run
/// (`nova test`) passes [`SlowLane::Exclude`] to skip `*_slow.nv` files
/// without ever reading their bodies; internal callers can select files
/// through [`SlowLane::Include`] / [`SlowLane::Only`].
pub fn walk_nv_filtered(root: &Path, out: &mut Vec<PathBuf>, lane: SlowLane) -> Result<()> {
    walk_nv_filtered_ex(root, out, lane, false)
}

/// [M-check-folder-enumerator-skips-no-prelude] (2026-07-17): like [`walk_nv`],
/// but does NOT drop a folder-module purely because none of its peers contain a
/// local `test "..."` block. `walk_nv`'s "skip untested folder-modules" gate
/// (below) is correct for `nova test`'s TEST-DISCOVERY purpose — a folder-module
/// with no local test has nothing to run standalone. `nova check <dir>` wants
/// the opposite guarantee: verify every REAL module compiles, tested or not.
/// Repro before this fix: `nova check std/src/runtime/string` silently reported
/// "no .nv files to check" — the folder-module (`chars.nv`/`core.nv`/`parse.nv`/
/// `search.nv`/`slice.nv`/`transform.nv`, all `module runtime.string`) has zero
/// local `_test.nv` peers (its coverage lives in `spec_tests/conformance`), so
/// the untested-folder-module gate dropped it to a silent empty walk.
pub fn walk_nv_for_check(root: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    walk_nv_filtered_ex(root, out, SlowLane::Include, true)
}

/// Shared implementation behind [`walk_nv_filtered`] / [`walk_nv_for_check`].
/// `include_untested_folder_modules` — see [`walk_nv_for_check`] doc; `false`
/// preserves the original `walk_nv_filtered` test-discovery behavior exactly.
fn walk_nv_filtered_ex(
    root: &Path,
    out: &mut Vec<PathBuf>,
    lane: SlowLane,
    include_untested_folder_modules: bool,
) -> Result<()> {
    if !root.is_dir() {
        return Ok(());
    }
    // Plan 55 Ф.8: skip fixtures directories entirely (no recursion).
    if is_fixture_dir(root) {
        return Ok(());
    }
    let entries = std::fs::read_dir(root)
        .map_err(|e| anyhow!("read_dir {}: {:#}", root.display(), e))?;
    // Plan 42 D29 rev-3: collect direct .nv files в этой папке.
    // Если они — peers of folder-module (все объявляют одинаковый
    // `module X`), они НЕ компилируются как standalone test entries
    // (нет main, peers depend друг от друга). Folder-module
    // компилируется только через import из внешнего entry.
    // Plan 42.12 Ф.1: target OS filter — `_windows.nv` / `_linux.nv` /
    // `_macos.nv` standalone tests skip'аются на других платформах.
    let target = crate::imports::current_target_os();
    let mut direct_nv: Vec<PathBuf> = Vec::new();
    let mut sub_dirs: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| anyhow!("read_dir entry: {:#}", e))?;
        let path = entry.path();
        if path.is_dir() {
            sub_dirs.push(path);
        } else if path.extension().and_then(|s| s.to_str()) == Some("nv") {
            // Plan 42.12 Ф.1: standalone test с OS-specific suffix
            // skip'ается на других платформах.
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                // Plan 42.10: `_module.nv` — module-config peer, никогда
                // не запускается как standalone test (нет items, только attrs).
                if stem == "_module" {
                    continue;
                }
                // Plan 156: peel _slow (outermost suffix) -> slow-lane routing.
                let is_slow = is_slow_file_stem(stem);
                match lane {
                    SlowLane::Exclude => { if is_slow { continue; } }
                    SlowLane::Only    => { if !is_slow { continue; } }
                    SlowLane::Include => {}
                }
                let stem_no_slow = strip_slow_suffix(stem);
                let core_stem = stem_no_slow.strip_suffix("_test").unwrap_or(stem_no_slow);
                if !crate::imports::peer_active_for_target_pub(core_stem, target) {
                    continue;
                }
            }
            direct_nv.push(path);
        }
    }
    let is_folder_module = direct_nv.len() >= 2 && is_folder_module_dir(&direct_nv);
    if is_folder_module {
        // Plan 169.1 Ф.8: folder-module с test-блоками → один compile unit.
        // Первый файл (по алфавиту) — entry; resolver подтянет остальных peers
        // через resolve_imports_inline_ex (include_test_peers=true).
        // Folder-module без test-блоков — библиотека, пропускаем как раньше
        // (test-discovery semantics) — ЕСЛИ вызывающий не запросил
        // `include_untested_folder_modules` (`nova check`'s walk_nv_for_check,
        // [M-check-folder-enumerator-skips-no-prelude]: check must still verify
        // a tested-less library folder-module compiles).
        if include_untested_folder_modules || folder_module_has_tests(&direct_nv) {
            let mut sorted = direct_nv;
            sorted.sort();
            out.push(sorted.into_iter().next().unwrap());
        }
    } else {
        // Каждый файл — standalone test entry.
        for p in direct_nv {
            out.push(p);
        }
    }
    // Sub-dirs recursive (могут быть other modules / sub-modules).
    // Plan 55 Ф.8: fixture sub-dirs skip'аются через is_fixture_dir check
    // в самом walk_nv (defensive: можно skip здесь чтобы избежать syscalls,
    // но centralized check внутри walk_nv — единственная точка истины).
    for sub in sub_dirs {
        walk_nv_filtered_ex(&sub, out, lane, include_untested_folder_modules)?;
    }
    Ok(())
}

/// Plan 169.1.1: Like `walk_nv_filtered` but uses `TestSelection` to filter by type
/// (EXPECT_* marker) AND slow-file suffix. Reads file header only for type detection.
///
/// Silent-drop wrapper kept for existing callers/tests that don't care WHY a
/// file was excluded — see [`walk_nv_selected_ex`]
/// ([M-trap-tests-silent-skip-default-lane]) for the variant `run_all` uses,
/// which also reports the reason so it can surface a visible SKIP row.
pub fn walk_nv_selected(root: &Path, out: &mut Vec<PathBuf>, sel: &TestSelection) -> Result<()> {
    let mut excluded = Vec::new();
    walk_nv_selected_ex(root, out, &mut excluded, sel)
}

/// [M-trap-tests-silent-skip-default-lane]: like [`walk_nv_selected`], but
/// additionally collects every file/folder-module entry that WAS discovered
/// yet excluded purely because its lane (`EXPECT_*` type, or `_slow` suffix)
/// isn't in `sel` — tagged with [`LaneExclusion`] so the caller can turn each
/// into a visible `SKIP <path> # <lane> lane — requires <hint>` row instead
/// of the file just vanishing (the bug this fixes: `nova test
/// std/src/time/rt` — a dir holding only `EXPECT_RUNTIME_PANIC` trap tests —
/// used to report a bare "PASS: 0  FAIL: 0", indistinguishable from an empty
/// directory). `excluded` order follows discovery order (not sorted); callers
/// that need determinism sort it themselves (`run_all` does, alongside its
/// `inputs`).
pub fn walk_nv_selected_ex(
    root: &Path,
    out: &mut Vec<PathBuf>,
    excluded: &mut Vec<(PathBuf, LaneExclusion)>,
    sel: &TestSelection,
) -> Result<()> {
    if root.is_file() {
        let stem = root.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let is_slow = is_slow_file_stem(stem);
        if is_slow && !sel.include_slow {
            excluded.push((root.to_path_buf(), LaneExclusion::Slow));
            return Ok(());
        }
        let test_type = detect_test_type(root);
        if sel.types.contains(&test_type) {
            out.push(root.to_path_buf());
        } else {
            excluded.push((root.to_path_buf(), LaneExclusion::Type(test_type)));
        }
        return Ok(());
    }
    if !root.is_dir() {
        return Ok(());
    }
    if is_fixture_dir(root) {
        return Ok(());
    }
    let entries = std::fs::read_dir(root)
        .map_err(|e| anyhow!("read_dir {}: {:#}", root.display(), e))?;
    let target = crate::imports::current_target_os();
    let mut direct_nv: Vec<PathBuf> = Vec::new();
    let mut sub_dirs: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| anyhow!("read_dir entry: {:#}", e))?;
        let path = entry.path();
        if path.is_dir() {
            sub_dirs.push(path);
        } else if path.extension().and_then(|s| s.to_str()) == Some("nv") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if stem == "_module" { continue; }
                let is_slow = is_slow_file_stem(stem);
                if is_slow && !sel.include_slow {
                    // D376 "zero per-file I/O" preserved: no read, just the
                    // dirent name we already have — same cost as the silent
                    // `continue` this replaces.
                    excluded.push((path.clone(), LaneExclusion::Slow));
                    continue;
                }
                let stem_no_slow = strip_slow_suffix(stem);
                let core_stem = stem_no_slow.strip_suffix("_test").unwrap_or(stem_no_slow);
                // OS-suffix mismatch (`_windows.nv` on non-Windows, etc.) is a
                // DIFFERENT, already-expected category (platform gating, not a
                // lane selection) — deliberately NOT reported as LaneExclusion
                // here: it would spam a SKIP row per foreign-OS peer file
                // across the whole std/spec_tests tree on every run.
                if !crate::imports::peer_active_for_target_pub(core_stem, target) { continue; }
            }
            direct_nv.push(path);
        }
    }
    let is_folder_module = direct_nv.len() >= 2 && is_folder_module_dir(&direct_nv);
    if is_folder_module {
        if folder_module_has_tests(&direct_nv) {
            let mut sorted = direct_nv.clone();
            sorted.sort();
            if let Some(entry) = sorted.into_iter().next() {
                // Type for folder-module is determined by first file (entry)
                let test_type = detect_test_type(&entry);
                if sel.types.contains(&test_type) {
                    out.push(entry);
                } else {
                    excluded.push((entry, LaneExclusion::Type(test_type)));
                }
            }
        } else {
            // №453(а): confirmed folder-module, but no peer has a local
            // `test "..."` block — previously fell through with no `else`
            // and vanished with zero SKIP row (see `LaneExclusion::NoLocalTests`
            // doc-comment for the measured 31-directory fallout). Report the
            // same alphabetically-first peer used as the "entry" in the
            // has-tests branch above, so the SKIP row names a real file.
            let mut sorted = direct_nv.clone();
            sorted.sort();
            if let Some(entry) = sorted.into_iter().next() {
                excluded.push((entry, LaneExclusion::NoLocalTests));
            }
        }
    } else {
        for p in direct_nv {
            let test_type = detect_test_type(&p);
            if sel.types.contains(&test_type) {
                out.push(p);
            } else {
                excluded.push((p, LaneExclusion::Type(test_type)));
            }
        }
    }
    for sub in sub_dirs {
        walk_nv_selected_ex(&sub, out, excluded, sel)?;
    }
    Ok(())
}

/// Plan 42 D29 rev-3: detect — все эти .nv files объявляют тот же
/// `module X` (folder-module peers)?
fn is_folder_module_dir(files: &[PathBuf]) -> bool {
    if files.len() < 2 {
        return false;
    }
    // Plan 42.17 Ф.3: единый сканер `crate::imports::scan_module_decl`.
    let mut decls: Vec<Vec<String>> = Vec::with_capacity(files.len());
    for f in files {
        let src = match std::fs::read_to_string(f) {
            Ok(s) => s,
            Err(_) => return false,
        };
        match crate::imports::scan_module_decl(&src) {
            Some(d) => decls.push(d),
            None => return false,
        }
    }
    let first = &decls[0];
    decls.iter().all(|d| d == first)
}

/// #2537: one independent module splits the entire conformance CU into
/// single-file jobs. Check the real inputs without compiling the suite.
#[test]
fn conformance_root_is_one_folder_module() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec_tests/conformance");
    let peers: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "nv"))
        .collect();
    assert!(
        is_folder_module_dir(&peers),
        "independent fixtures belong in spec_tests/conformance/standalone/"
    );
}

/// Plan 169.1 Ф.8: хотя бы один peer содержит `test "` блок?
/// Читаем тела файлов — вызывается только для подтверждённых folder-module
/// (is_folder_module_dir уже прошёл), поэтому I/O здесь оправдан.
fn folder_module_has_tests(files: &[PathBuf]) -> bool {
    files.iter().any(|f| {
        std::fs::read_to_string(f)
            .map(|s| s.contains("test \""))
            .unwrap_or(false)
    })
}

/// Сборка display-name для теста на основе path + base.
/// `nova_tests/basics/literals.nv` → `basics/literals`.
/// `std/checksums/fnv.nv` → `std/checksums/fnv`.
/// [36.D.1] Build display name relative to cwd (or the nearest parent that
/// is one of the input dirs). Falls back to the full path if strip fails.
fn display_name(path: &Path, cwd: &Path) -> String {
    let rel = path.strip_prefix(cwd).unwrap_or(path);
    rel.with_extension("").to_string_lossy().replace('\\', "/")
}

/// Registry №1040 (acceptance item 1): a folder-module directory collapses
/// into ONE compile unit represented by its alphabetically first peer (Plan
/// 169.1 Ф.8), and `--filter` used to be matched against that entry's name
/// only — so a filter naming any OTHER peer of the folder selected nothing.
/// The collapse is deliberate (one CU per folder is both the mega-CU speed
/// and the peers semantics) and is kept whole: given such an entry, this
/// returns the display names of the peers whose name contains `filter`, or
/// `None` when the entry is not a folder-module entry / no peer matches.
/// I/O here is justified: it runs only when a filter is set and the entry
/// itself did not match.
fn folder_peer_matching_filter(entry: &Path, cwd: &Path, filter: &str) -> Option<Vec<String>> {
    let dir = entry.parent()?;
    let target = crate::imports::current_target_os();
    let mut peers: Vec<PathBuf> = Vec::new();
    for item in std::fs::read_dir(dir).ok()?.flatten() {
        let path = item.path();
        if path.extension().and_then(|s| s.to_str()) != Some("nv") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue; };
        // Same two gates `walk_nv_selected_ex` applies before collapsing.
        if stem == "_module" { continue; }
        let core_stem = strip_slow_suffix(stem);
        let core_stem = core_stem.strip_suffix("_test").unwrap_or(core_stem);
        if !crate::imports::peer_active_for_target_pub(core_stem, target) { continue; }
        peers.push(path);
    }
    if !is_folder_module_dir(&peers) {
        return None;
    }
    let matched: Vec<String> = peers.iter()
        .map(|p| display_name(p, cwd))
        .filter(|d| d.contains(filter))
        .collect();
    if matched.is_empty() { None } else { Some(matched) }
}

#[cfg(test)]
mod reg1040_folder_peer_filter_tests {
    use super::folder_peer_matching_filter;
    use std::path::PathBuf;

    fn scratch(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("nova_reg1040_{}_{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp root");
        root
    }

    fn write(path: &std::path::Path, body: &str) {
        std::fs::write(path, body).expect("write fixture file");
    }

    /// POSITIVE: `zeta.nv` is a peer of a folder-module whose entry is
    /// `alpha.nv` — a filter naming `zeta` finds it through the entry.
    #[test]
    fn peer_of_folder_module_is_found_from_entry() {
        let root = scratch("peer");
        write(&root.join("alpha.nv"), "module t\nfn a() {}\n");
        write(&root.join("zeta.nv"), "module t\ntest \"z\" {}\n");
        write(&root.join("_module.nv"), "[module]\n");

        let entry = root.join("alpha.nv");
        let got = folder_peer_matching_filter(&entry, &root, "zeta").expect("peer must match");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(got, vec!["zeta".to_string()], "cwd-relative display names");
    }

    /// NEGATIVE: nothing in the folder carries the name — no selection.
    #[test]
    fn no_peer_match_is_none() {
        let root = scratch("nomatch");
        write(&root.join("alpha.nv"), "module t\nfn a() {}\n");
        write(&root.join("beta.nv"), "module t\nfn b() {}\n");

        let got = folder_peer_matching_filter(&root.join("alpha.nv"), &root, "gamma");
        let _ = std::fs::remove_dir_all(&root);
        assert!(got.is_none());
    }

    /// NEGATIVE: a directory of unrelated standalone fixtures is NOT a
    /// folder-module — their files are separate inputs and need no lookup.
    #[test]
    fn standalone_dir_is_not_a_folder_module() {
        let root = scratch("standalone");
        write(&root.join("alpha.nv"), "module a\n");
        write(&root.join("zeta.nv"), "module z\n");

        let got = folder_peer_matching_filter(&root.join("alpha.nv"), &root, "zeta");
        let _ = std::fs::remove_dir_all(&root);
        assert!(got.is_none());
    }
}

/// JSON-escape для строк. Минимальный — обрабатывает контрольные символы.
/// `serde_json` не подключаем (extra dependency не нужна для одной функции).
///
/// Plan 26 Ф.17 #12: вход `&str` гарантирует valid UTF-8 (Rust invariant),
/// поэтому surrogate halves невозможны — non-BMP chars (эмодзи) выходят
/// как raw UTF-8 bytes что валидно по JSON spec (RFC 8259 §7). Также
/// дополнительно escape'аем `<` `>` `&` для HTML-embed safety (некоторые
/// CI dashboards рендерят JSON прямо в HTML page).
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            // U+2028 LINE SEPARATOR и U+2029 PARAGRAPH SEPARATOR —
            // валидны в JSON но ломают eval'd JavaScript (исторический
            // gotcha). Escape'аем как `\u20xx`. Cargo делает то же.
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out
}

/// Emit one line per test event в соответствии с `format`. Streaming —
/// output flush'ится сразу после каждой строки.
/// Б.3: при verbose — печатает захваченный stdout/stderr для Pass.


/// ВЕРШИНА диагностики рантайма — то, что различает ПРИЧИНУ падения.
///
/// Реестр 221.1 №990, способ 1. Вынесено в отдельную функцию НЕ ради
/// красоты: приёмка строки требует пробы БЕЗ прогона гейта, а логика,
/// запечённая внутрь трёхсотстрочной функции, проверяется только целым
/// прогоном; отдельного вызова у неё не было, и проверить её было нечем.
///
/// Берётся НЕ весь блок: дамп регистров (RAX/RBX/…) занял бы весь бюджет
/// одной строки вердикта и вытеснил кадры — то есть повторил бы способ 3
/// того же дефекта в новом месте. Регистры читают из полного лога, уже после
/// воспроизведения.
fn diag_head_window(lines: &[&str]) -> Option<String> {
    // Строки шапки, без которых падение не отличить от другого падения.
    const KEEP_PREFIXES: [&str; 4] = [
        "ExceptionCode:",
        "AccessMode:",
        "FaultAddress:",
        "RIP-RVA:",
    ];
    // Четырёх кадров хватает: `segv_diag.c` называет главным frame[1].
    const FRAMES_KEPT: usize = 4;

    let start = lines.iter().position(|l| l.contains("[SEGV-DIAG]"))?;
    let mut picked: Vec<&str> = Vec::new();
    let mut frames = 0usize;
    for l in &lines[start..] {
        let t = l.trim();
        if t.starts_with("=== [SEGV-DIAG END]") {
            break;
        }
        if KEEP_PREFIXES.iter().any(|p| t.starts_with(p)) {
            picked.push(t);
        } else if t.starts_with('#') && frames < FRAMES_KEPT {
            picked.push(t);
            frames += 1;
        }
    }
    let joined = picked.join(" | ");
    if joined.trim().is_empty() { None } else { Some(joined) }
}

/// Строка вердикта для отказа в СЛИТОЙ единице компиляции.
///
/// Реестр 221.1 №990, способ 2: ВЕРДИКТ АТРИБУЦИИ СТОИТ ПЕРВЫМ.
/// Раньше он приписывался ПОСЛЕ `raw_detail`. Печать режется по фиксированной
/// длине, а значит порядок слов РЕШАЕТ, что выживет: единственная строка,
/// ради которой существует `attribute_merged_cu_crash`, стояла в очереди за
/// самым длинным куском текста и срезалась ПЕРВОЙ. Замер 2026-09-06:
/// строка длиной 677 символов обрывалась посреди `ntdll!RtlUs`.
fn merged_cu_detail(
    count: usize,
    culprit: Option<&str>,
    raw_detail: &str,
    shown: &str,
) -> String {
    match culprit {
        Some(name) => format!(
            "[MERGED CU, {} файлов] вероятный виновник: {} | {} | кандидаты: {}",
            count, name, raw_detail, shown
        ),
        None => format!(
            "[MERGED CU, {} файлов] файл-виновник НЕ определён (нет \
             однозначного кадра в SEGV-стеке — нужен NOVA_DIAG_SEGV-\
             совместимый crash или уникальный `nova_fn_...` кадр) | {} | кандидаты: {}",
            count, raw_detail, shown
        ),
    }
}
/// Обрезка детали отказа для однострочного вердикта — ГРОМКАЯ, а не молчаливая.
///
/// Реестр 221.1 №990, способ 3. До 2026-09-06 оба места печати делали
/// `detail.chars().take(600)` БЕЗ маркера. Строка обрывалась посреди
/// слова (замер: `ntdll!RtlUs`), и читатель видел не «текст обрезан», а
///  «вот всё, что известно» — то есть молчаливая потеря выдавала себя за
/// полноту. Предел остаётся (одна строка на вердикт — верное решение для
/// прогона на тысячу фикстур), но потеря теперь НАЗЫВАЕТ СЕБЯ и говорит,
/// чем добрать остальное.
fn trunc_detail(detail: &str) -> String {
    const LIMIT: usize = 600;
    let total = detail.chars().count();
    if total <= LIMIT {
        return detail.to_string();
    }
    let head: String = detail.chars().take(LIMIT).collect();
    format!(
        "{}… [обрезано: {} из {} символов; полностью — NOVA_DEBUG_RUN_DUMP=1]",
        head, LIMIT, total
    )
}

fn emit_event(format: OutputFormat, idx: usize, total: usize, name: &str, outcome: &Outcome, verbosity: Verbosity) {
    let mut out = std::io::stdout().lock();
    match format {
        OutputFormat::Text => {
            let label = outcome.label();
            let detail = outcome.detail();
            if detail.is_empty() {
                let _ = writeln!(out, "{:<14} {}", label, name);
            } else {
                let trunc = trunc_detail(&detail);
                let _ = writeln!(out, "{:<14} {}  # {}", label, name, trunc);
            }
            // Б.3: verbose — dump captured output after Pass line.
            if matches!(verbosity, Verbosity::Verbose) {
                if let Outcome::Pass { captured_stdout, captured_stderr, .. } = outcome {
                    if let Some(s) = captured_stdout {
                        if !s.is_empty() {
                            let _ = writeln!(out, "  stdout: {}", s.trim_end());
                        }
                    }
                    if let Some(s) = captured_stderr {
                        if !s.is_empty() {
                            let _ = writeln!(out, "  stderr: {}", s.trim_end());
                        }
                    }
                }
            }
        }
        OutputFormat::Json => {
            let status = match outcome {
                Outcome::Pass { .. }    => "pass",
                Outcome::Timeout { .. } => "timeout",
                Outcome::Skipped { .. } => "skip",
                Outcome::Fail { .. }    => "fail",
            };
            let stage = match outcome {
                Outcome::Pass { .. }    => "",
                Outcome::Timeout { .. } => "timeout",
                Outcome::Skipped { .. } => "skip",
                Outcome::Fail { stage, .. } => match stage {
                    Stage::Codegen { .. }    => "codegen",
                    Stage::Cc { .. }         => "cc",
                    Stage::Run { .. }        => "run",
                    Stage::NoCFile           => "no-c-file",
                    Stage::Expectation { .. }=> "expectation",
                },
            };
            let detail = outcome.detail();
            let _ = writeln!(
                out,
                "{{\"event\":\"finished\",\"test\":\"{}\",\"status\":\"{}\",\"stage\":\"{}\",\"elapsed_ms\":{},\"detail\":\"{}\"}}",
                json_escape(name),
                status,
                stage,
                outcome.elapsed().as_millis(),
                json_escape(&detail),
            );
        }
        OutputFormat::Tap => {
            // TAP-13: skip → "ok N - name # SKIP reason".
            let _ = match outcome {
                Outcome::Pass { .. } => writeln!(out, "ok {} - {}", idx + 1, name),
                Outcome::Skipped { .. } => {
                    let detail = outcome.detail();
                    writeln!(out, "ok {} - {} # SKIP {}", idx + 1, name, detail)
                }
                _ => {
                    let detail = outcome.detail();
                    if detail.is_empty() {
                        writeln!(out, "not ok {} - {}", idx + 1, name)
                    } else {
                        writeln!(out, "not ok {} - {} # {}", idx + 1, name, detail)
                    }
                }
            };
        }
        OutputFormat::Junit => {
            // JUnit XML — batch format. Per-test events не stream'им.
        }
    }
    let _ = out.flush();
    let _ = (idx, total);
}

/// Plan 26 Ф.14: XML-escape для атрибутов / содержимого JUnit XML.
/// Минимальный — &<>"' и control chars.
fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\n' && c != '\r' && c != '\t' => {
                // XML 1.0 не допускает control chars кроме \n\r\t.
                out.push(' ');
            }
            c => out.push(c),
        }
    }
    out
}

/// Plan 26 Ф.10: загрузить ResultRecord'ы из JSON. Простой format
/// (один record на строку) — не нужен serde_json.
/// Plan 169.1 Ф.1: parse compile_ms/run_ms with backward-compat (missing → 0).
fn load_results(path: &Path) -> Vec<ResultRecord> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        // Парсим: {"name":"...","passed":true,"elapsed_ms":123,"compile_ms":80,"run_ms":43}
        // Минималистично через manual split — без regex/serde_json.
        // compile_ms/run_ms optional for backward compat (old files → 0).
        let name = extract_json_str(line, "\"name\":\"");
        let passed_str = extract_json_field(line, "\"passed\":");
        let elapsed_str = extract_json_field(line, "\"elapsed_ms\":");
        if let (Some(name), Some(passed), Some(elapsed)) = (name, passed_str, elapsed_str) {
            let passed = passed.trim() == "true";
            let elapsed_ms = elapsed.trim_end_matches('}').trim().parse::<u128>().unwrap_or(0);
            let compile_ms = extract_json_field(line, "\"compile_ms\":")
                .and_then(|s| s.trim_end_matches('}').trim().parse::<u128>().ok())
                .unwrap_or(0);
            let run_ms = extract_json_field(line, "\"run_ms\":")
                .and_then(|s| s.trim_end_matches('}').trim().parse::<u128>().ok())
                .unwrap_or(0);
            out.push(ResultRecord {
                name,
                passed,
                elapsed_ms,
                compile_ms,
                run_ms,
            });
        }
    }
    out
}

fn extract_json_str(line: &str, key: &str) -> Option<String> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn extract_json_field(line: &str, key: &str) -> Option<String> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let end = rest.find(',').unwrap_or_else(|| rest.find('}').unwrap_or(rest.len()));
    Some(rest[..end].to_string())
}

fn save_results(path: &Path, records: &[ResultRecord]) -> std::io::Result<()> {
    let mut s = String::new();
    for r in records {
        // Plan 169.1 Ф.1: include compile_ms/run_ms split timing fields.
        s.push_str(&format!(
            "{{\"name\":\"{}\",\"passed\":{},\"elapsed_ms\":{},\"compile_ms\":{},\"run_ms\":{}}}\n",
            json_escape(&r.name),
            r.passed,
            r.elapsed_ms,
            r.compile_ms,
            r.run_ms,
        ));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, s)
}

pub fn run_all(opts: TestAllOpts) -> Result<Summary> {
    // Plan 26 Ф.13: install Ctrl+C handler один раз.
    install_cancel_handler();

    // [M-d376-slow-suffix-folder-module-peer-merge]: latch the run-wide
    // slow-inclusion decision BEFORE any entry is walked/compiled — see
    // `set_test_run_include_slow`'s doc-comment for why this is needed in
    // addition to the entry-itself-is-`_slow` check.
    set_test_run_include_slow(opts.selection.include_slow);

    // Plan 27 Ф.D (audit 2026-05-12) + #269 Ф.2: early Boehm detection (or
    // vendored fallback build) с graceful exit если backend = Boehm и
    // gc.lib/libgc не найден. Без этого юзер получает cryptic linker error
    // для каждого теста.
    let _ = resolve_gc_or_exit(opts.gc_kind, opts.cg_include, opts.rt_dir, opts.toolchain.vcvars_path());

    // [36.D.1] Collect .nv files from all input_dirs (or fallback to tests_dir).
    let cwd = std::env::current_dir().unwrap_or_else(|_| opts.tests_dir.to_path_buf());
    let fallback_dir;
    let effective_dirs: &[PathBuf] = if opts.input_dirs.is_empty() {
        fallback_dir = [opts.tests_dir.to_path_buf()];
        &fallback_dir
    } else {
        opts.input_dirs
    };
    let mut inputs: Vec<PathBuf> = Vec::new();
    // [M-trap-tests-silent-skip-default-lane]: files discovered but excluded
    // purely by lane (EXPECT_* type not in selection, or *_slow without
    // --slow) — see `walk_nv_selected_ex` doc. Turned into visible
    // pre-computed SKIP jobs below instead of vanishing from `inputs`.
    let mut excluded_inputs: Vec<(PathBuf, LaneExclusion)> = Vec::new();
    for dir_or_file in effective_dirs {
        if dir_or_file.is_file() {
            inputs.push(dir_or_file.clone());
        } else {
            let mut found = Vec::new();
            walk_nv_selected_ex(dir_or_file, &mut found, &mut excluded_inputs, &opts.selection)?;
            inputs.extend(found);
        }
    }
    // Стабильный порядок по пути — shuffle потом переопределит если нужно.
    inputs.sort();
    excluded_inputs.sort_by(|a, b| a.0.cmp(&b.0));

    std::fs::create_dir_all(opts.tmp_dir)
        .map_err(|e| anyhow!("create tmp_dir: {:#}", e))?;

    // Plan 26 Ф.10: --rerun-failed pre-load list.
    let rerun_set: Option<std::collections::HashSet<String>> = if opts.rerun_failed {
        let path = opts.results_file
            .ok_or_else(|| anyhow!("--rerun-failed requires --results-file"))?;
        let prev = load_results(path);
        if prev.is_empty() {
            return Err(anyhow!(
                "--rerun-failed: results file {} empty or unreadable",
                path.display()
            ));
        }
        Some(prev.iter().filter(|r| !r.passed).map(|r| r.name.clone()).collect())
    } else {
        None
    };

    // Plan 27 Б.5: --filter-from exact-match set.
    let filter_from_set: Option<std::collections::HashSet<String>> = if let Some(p) = opts.filter_from {
        let text = std::fs::read_to_string(p)
            .map_err(|e| anyhow!("--filter-from: cannot read {}: {:#}", p.display(), e))?;
        Some(text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
    } else {
        None
    };

    // Build job list applying all filters. Shared by both real jobs and the
    // synthesized lane-exclusion SKIP jobs below, so --filter/--skip/
    // --filter-from/--rerun-failed narrow the SKIP rows exactly like real
    // tests (a lane-excluded file outside the requested --filter shouldn't
    // show up either).
    //
    // Registry №1040: `use_filter == false` runs every filter except the
    // `--filter` substring — the caller then decides the substring itself
    // (an entry may stand for a collapsed folder-module whose PEER carries
    // the name the filter asks for; see `folder_peer_matching_filter`).
    let passes_filters = |nv_path: &Path, display: &str, use_filter: bool| -> bool {
        if use_filter {
            if let Some(filter) = opts.filter {
                if !display.contains(filter) { return false; }
            }
        }
        // Plan 36.D: --skip применяется к display name И к raw path string
        // (для skip типа `std/runtime/` который может не попадать в display).
        if !opts.skip.is_empty() {
            let path_str = nv_path.to_string_lossy().replace('\\', "/");
            let skip_match = opts.skip.iter().any(|pat| {
                !pat.is_empty() && (display.contains(pat.as_str()) || path_str.contains(pat.as_str()))
            });
            if skip_match { return false; }
        }
        if let Some(set) = &filter_from_set {
            if !set.contains(display) { return false; }
        }
        if let Some(set) = &rerun_set {
            if !set.contains(display) { return false; }
        }
        true
    };
    // `Option<SkipReason>` = precomputed outcome for lane-excluded entries —
    // `None` (real job, goes through `run_one`) vs `Some(reason)` (skip
    // immediately, no codegen/cc/run attempted).
    let mut jobs: Vec<(String, PathBuf, Option<SkipReason>)> = Vec::new();
    // Registry №1040: folder-modules whose peer (not the entry) matched the
    // filter — the whole compile unit runs, so the run says so below.
    let mut peer_matched_units: Vec<(String, Vec<String>)> = Vec::new();
    // One display name, one job. The per-test subdir (`test_subdir`) is keyed
    // by the display name only, so two jobs sharing it shared one directory:
    // under `--jobs N` the twin that finished first dropped its `TempSubdir`
    // and removed the directory the other was still compiling into.
    let mut seen_displays: std::collections::HashSet<String> = std::collections::HashSet::new();
    for nv_path in &inputs {
        let display = display_name(nv_path, &cwd);
        if !seen_displays.insert(display.clone()) { continue; }
        if !passes_filters(nv_path, &display, true) {
            let Some(filter) = opts.filter else { continue; };
            if !passes_filters(nv_path, &display, false) { continue; }
            let Some(peers) = folder_peer_matching_filter(nv_path, &cwd, filter) else { continue; };
            peer_matched_units.push((display.clone(), peers));
        }
        jobs.push((display, nv_path.clone(), None));
    }
    for (nv_path, reason) in &excluded_inputs {
        let display = display_name(nv_path, &cwd);
        if !seen_displays.insert(display.clone()) { continue; }
        if !passes_filters(nv_path, &display, true) { continue; }
        jobs.push((display, nv_path.clone(), Some(SkipReason::LaneExcluded {
            lane: reason.lane_name(),
            hint: reason.hint(),
        })));
    }

    // Registry №1040 (K3): an empty selection is not a success. A positive
    // selector (`--filter`, `--filter-from`) that chose nothing used to end
    // in `PASS: 0  FAIL: 0` and exit 0 — a CI step judging by the exit code
    // went green without running a single test. Now it is an error, and the
    // results file of a previous run is left untouched (no empty record set
    // replaces it). `--rerun-failed` is the one lawful empty run: there an
    // empty set means "nothing to fix" and is said out loud instead.
    let selector = match (opts.filter, opts.filter_from) {
        (Some(f), _) => Some(format!("--filter `{}`", f)),
        (None, Some(p)) => Some(format!("--filter-from `{}`", p.display())),
        (None, None) => None,
    };
    if jobs.is_empty() {
        if let Some(selector) = &selector {
            if !opts.rerun_failed {
                return Err(anyhow!(
                    "{} selected no tests: {} file(s) discovered under {}",
                    selector,
                    inputs.len() + excluded_inputs.len(),
                    effective_dirs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
                ));
            }
        }
    }
    if opts.rerun_failed && jobs.is_empty() {
        eprintln!(
            "nova: --rerun-failed: no failed test to rerun among the discovered files — nothing to rerun"
        );
    }
    for (entry, peers) in &peer_matched_units {
        eprintln!(
            "nova: --filter matched peer(s) of folder-module `{}`: {} — the whole compile unit runs",
            entry,
            peers.join(", ")
        );
    }

    // Plan 27 Б.7: shuffle если задан seed.
    if let Some(raw_seed) = opts.shuffle_seed {
        let seed = if raw_seed == 0 { random_seed() } else { raw_seed };
        eprintln!("nova: shuffling {} tests with seed {}", jobs.len(), seed);
        let mut rng = Xorshift64::new(seed);
        shuffle(&mut jobs, &mut rng);
    }

    let total = jobs.len();

    // Plan 27 Б.5: --list — print names без запуска.
    if opts.list_only {
        for (display, _, _) in &jobs {
            println!("{}", display);
        }
        return Ok(Summary { pass: 0, fail: 0, skip: 0, results: Vec::new() });
    }

    // TAP-13 header.
    if opts.format == OutputFormat::Tap {
        println!("TAP version 13");
        println!("1..{}", total);
        let _ = std::io::stdout().flush();
    }

    // Plan 26 Ф.3: параллельный прогон через std::thread::scope.
    let jobs_arc = std::sync::Arc::new(jobs);
    let next_idx = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // Plan 169.1 Ф.1: store split timing (compile_ms, run_ms) alongside each result.
    let results_mutex = std::sync::Arc::new(std::sync::Mutex::new(
        Vec::<(usize, String, Outcome, (u128, u128))>::with_capacity(total),
    ));

    let workers = std::cmp::max(1, opts.jobs).min(total.max(1));

    // Plan 83.1 Ф.5: thread-budget против NumCPU²-oversubscription.
    // `workers` тест-процессов идут параллельно; каждому даём бюджет
    // NOVA_MAXPROCS = max(1, NumCPU / workers), чтобы суммарное число
    // M:N worker-потоков было ≈ NumCPU, а не NumCPU². Тесты с явным
    // `runtime.init(n>0)` или `// ENV NOVA_MAXPROCS=...` переопределяют.
    let maxprocs_budget: Option<u32> =
        Some(std::cmp::max(1, default_jobs() / workers) as u32);

    std::thread::scope(|s| {
        for _ in 0..workers {
            let jobs = std::sync::Arc::clone(&jobs_arc);
            let next_idx = std::sync::Arc::clone(&next_idx);
            let results_mutex = std::sync::Arc::clone(&results_mutex);
            let format = opts.format;
            let verbosity = opts.verbosity;
            let toolchain = &opts.toolchain;
            let libuv_ref = opts.libuv.as_ref();
            let tmp_dir = opts.tmp_dir;
            let cg_include = opts.cg_include;
            let rt_dir = opts.rt_dir;
            let mode = opts.mode;
            let timeout = opts.timeout;
            let keep_artifacts = opts.keep_artifacts;
            let retries = opts.retries;
            let gc_kind = opts.gc_kind;
            let mono_depth = opts.mono_depth;
            let contracts_mode = opts.contracts_mode;
            let repo = opts.repo;
            let stdlib_dir = opts.stdlib_dir;

            // [M-codegen-conformance-stack-overflow]: large generated test files
            // (Unicode conformance fixtures — thousands of asserts in one block)
            // need a deep codegen stack. The default scoped-thread stack (~2 MB)
            // overflows where the 8 MB main thread (`nova-codegen test-build`) does
            // not — so give workers 64 MB of headroom. Root fix (not a band-aid):
            // codegen depth is fine on a normal stack, only the worker stack was
            // undersized.
            std::thread::Builder::new()
                .stack_size(64 * 1024 * 1024)
                .spawn_scoped(s, move || loop {
                if is_cancelled() { return; }
                let idx = next_idx.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if idx >= jobs.len() { return; }
                let (display, nv_path, preskip) = &jobs[idx];
                let test_opts = TestBuildOpts {
                    nv_file: nv_path,
                    toolchain,
                    mode,
                    cg_include,
                    rt_dir,
                    tmp_dir,
                    display,
                    keep_artifacts,
                    libuv: libuv_ref,
                    timeout,
                    gc_kind,
                    verbosity,
                    mono_depth,
                    maxprocs_budget,
                    contracts_mode,
                    repo,
                    stdlib_dir,
                };
                // Plan 26 Ф.12: retry для transient AV/linker race fails.
                // Exponential backoff: 100ms, 200ms, 400ms.
                // Plan 26 Ф.17 #1: cumulative elapsed.
                let retry_start = Instant::now();
                // Plan 169.1 Ф.1: split timing output from run_one.
                let mut split: (u128, u128) = (0, 0);
                // [M-trap-tests-silent-skip-default-lane]: lane-excluded jobs
                // carry a precomputed SkipReason — never touch codegen/cc/run,
                // just surface the reason as an immediate Skipped outcome.
                let mut outcome = if let Some(reason) = preskip {
                    Outcome::Skipped { reason: reason.clone(), elapsed: Duration::from_millis(0) }
                } else {
                    run_one(&test_opts, &mut split)
                };
                let mut retry_count = 0u32;
                for attempt in 1..=retries {
                    if !is_transient_fail(&outcome) { break; }
                    let backoff = Duration::from_millis(100 * (1 << (attempt - 1)));
                    std::thread::sleep(backoff);
                    outcome = run_one(&test_opts, &mut split);
                    if outcome.is_pass() {
                        retry_count = attempt;
                        // DX-сигнал: retry помог — есть AV-race.
                        if matches!(format, OutputFormat::Text) {
                            let mut sout = std::io::stdout().lock();
                            let _ = writeln!(sout, "  ↻ retry-{} passed: {}", attempt, display);
                            let _ = sout.flush();
                        }
                        break;
                    }
                }
                if retries > 0 {
                    outcome = outcome.with_elapsed(retry_start.elapsed());
                }
                // Plan 27 Б.6: записываем retry count в Pass outcome.
                if retry_count > 0 {
                    outcome = outcome.with_retries(retry_count);
                }

                // Streaming output: Quiet — только FAIL (не Skipped); Normal/Verbose — все.
                let should_emit = match verbosity {
                    Verbosity::Quiet => !outcome.is_pass() && !outcome.is_skipped(),
                    Verbosity::Normal | Verbosity::Verbose => true,
                };
                if should_emit {
                    emit_event(format, idx, jobs.len(), display, &outcome, verbosity);
                }
                let mut guard = match results_mutex.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard.push((idx, display.clone(), outcome, split));
            }).expect("failed to spawn test worker thread");
        }
    });

    // Reassemble в порядке job-index.
    let mutex_inner = match std::sync::Arc::try_unwrap(results_mutex) {
        Ok(m) => m,
        Err(arc) => {
            eprintln!(
                "warning: results-mutex Arc has {} extra strong refs after scope() — \
                 worker leak; returning partial results",
                std::sync::Arc::strong_count(&arc) - 1
            );
            return Ok(Summary { pass: 0, fail: 0, skip: 0, results: Vec::new() });
        }
    };
    let mut indexed = match mutex_inner.into_inner() {
        Ok(v) => v,
        Err(poison) => { eprintln!("warning: results mutex poisoned, recovering"); poison.into_inner() }
    };
    indexed.sort_by_key(|(idx, _, _, _)| *idx);
    // Plan 169.1 Ф.1: carry split timing through results for save_results.
    let results_with_split: Vec<(String, Outcome, (u128, u128))> = indexed
        .into_iter()
        .map(|(_, name, outcome, split)| (name, outcome, split))
        .collect();
    let results: Vec<(String, Outcome)> = results_with_split
        .iter()
        .map(|(name, outcome, _)| (name.clone(), outcome.clone()))
        .collect();

    let mut pass = 0usize;
    let mut fail = 0usize;
    let mut skip = 0usize;
    for (_, s) in &results {
        if s.is_pass() { pass += 1; }
        else if s.is_skipped() { skip += 1; }
        else { fail += 1; }
    }

    // Registry №1040, second half: the selector DID choose files, but every
    // one of them is a lane-excluded SKIP — selected, yet nothing ran. A
    // green exit here would be the same empty selection in different clothes
    // (the registry's own case (1): `--filter m234` over spec_tests). The
    // SKIP rows above name the lane and the flag that unlocks it.
    if !opts.rerun_failed && pass + fail == 0 && skip > 0 {
        if let Some(selector) = &selector {
            return Err(anyhow!(
                "{} selected {} file(s), all skipped — nothing ran (see the SKIP rows for the lane that excludes them)",
                selector,
                skip
            ));
        }
    }

    // Plan 26 Ф.10: save results. Skip'ы не сохраняем (not pass/fail).
    if let Some(path) = opts.results_file {
        let records: Vec<ResultRecord> = results_with_split
            .iter()
            .filter(|(_, o, _)| !o.is_skipped())
            .map(|(name, outcome, split)| ResultRecord {
                name: name.clone(),
                passed: outcome.is_pass(),
                elapsed_ms: outcome.elapsed().as_millis(),
                compile_ms: split.0,
                run_ms: split.1,
            })
            .collect();
        if let Err(e) = save_results(path, &records) {
            eprintln!("warning: failed to save results file {}: {:#}", path.display(), e);
        }
    }

    // [M-169-timing-report-regression-gate]: if --max-test-ms N is set,
    // collect violators and exit(3) so CI catches accidental slow tests.
    if opts.max_test_ms > 0 {
        let mut violators: Vec<(String, u128)> = results_with_split
            .iter()
            .filter(|(_, o, _)| !o.is_skipped())
            .filter(|(_, o, _)| o.elapsed().as_millis() > opts.max_test_ms)
            .map(|(name, o, _)| (name.clone(), o.elapsed().as_millis()))
            .collect();
        if !violators.is_empty() {
            violators.sort_by(|a, b| b.1.cmp(&a.1));
            eprintln!(
                "\nerror: {} test(s) exceeded --max-test-ms {} threshold:",
                violators.len(),
                opts.max_test_ms
            );
            for (name, ms) in &violators {
                eprintln!("  {:>8}ms  {}", ms, name);
            }
            std::process::exit(3);
        }
    }

    // Plan 172.1 U.7.1: CC-FAIL audit report (un-expected type-class CC-FAIL
    // leaks on the corpus + classification of existing EXPECT_CC_ERROR fixtures).
    // Tooling-only — runs after results are assembled, changes no compilation.
    if opts.report_cc_leaks {
        print_cc_leak_report(&results, effective_dirs);
    }

    Ok(Summary { pass, fail, skip, results })
}

/// Вывод финального summary. Per-test events уже отстримлены в run_all.
///
/// Plan 26 Ф.4: формат влияет — Text печатает таблицу, JSON финальный
/// summary-event, TAP — `# pass/fail` комментарий.
/// Plan 26 Ф.8: всё в stdout (cargo/go test convention).
pub fn print_summary(summary: &Summary, format: OutputFormat) {
    let mut out = std::io::stdout().lock();
    match format {
        OutputFormat::Text => {
            let _ = writeln!(out);
            let _ = writeln!(out, "===== SUMMARY =====");
            let mut had_fail = false;
            for (name, status) in &summary.results {
                if status.is_pass() || status.is_skipped() { continue; }
                had_fail = true;
                let label = status.label();
                let detail = status.detail();
                let line = if detail.is_empty() {
                    format!("{:<14} {}", label, name)
                } else {
                    let trunc = trunc_detail(&detail);
                    format!("{:<14} {}  # {}", label, name, trunc)
                };
                let _ = writeln!(out, "{}", line);
            }
            if had_fail { let _ = writeln!(out); }

            // Plan 27 Ф.6: skip count. Plan 33 V1: причин теперь несколько
            // (alloc-backend + smt-backend) — общее «skipped», конкретика
            // в каждой SKIP-строке выше.
            if summary.skip > 0 {
                let _ = writeln!(out, "PASS: {}  FAIL: {}  SKIP: {} (skipped)",
                    summary.pass, summary.fail, summary.skip);
            } else {
                let _ = writeln!(out, "PASS: {}  FAIL: {}", summary.pass, summary.fail);
            }

            // Plan 27 Б.4: slowest tests — top 10 если тестов > 10.
            let runnable: Vec<(&str, Duration)> = summary.results.iter()
                .filter(|(_, o)| !o.is_skipped())
                .map(|(name, o)| (name.as_str(), o.elapsed()))
                .collect();
            if runnable.len() > 10 {
                let mut by_time = runnable.clone();
                by_time.sort_by(|a, b| b.1.cmp(&a.1));
                let _ = writeln!(out);
                let _ = writeln!(out, "===== SLOWEST TESTS (top 10) =====");
                for (name, elapsed) in by_time.iter().take(10) {
                    let _ = writeln!(out, "  {:.3}s  {}", elapsed.as_secs_f64(), name);
                }
            }
        }
        OutputFormat::Json => {
            // Plan 26 Ф.16 #11: failed-list в summary event.
            let total_ms: u128 = summary.results.iter().map(|(_, o)| o.elapsed().as_millis()).sum();
            let failed_names: Vec<String> = summary
                .results.iter()
                .filter(|(_, o)| !o.is_pass() && !o.is_skipped())
                .map(|(name, _)| format!("\"{}\"", json_escape(name)))
                .collect();
            let _ = writeln!(
                out,
                "{{\"event\":\"summary\",\"pass\":{},\"fail\":{},\"skip\":{},\"elapsed_ms\":{},\"failed\":[{}]}}",
                summary.pass, summary.fail, summary.skip, total_ms,
                failed_names.join(",")
            );
        }
        OutputFormat::Tap => {
            let _ = writeln!(out, "# pass {}", summary.pass);
            let _ = writeln!(out, "# fail {}", summary.fail);
            if summary.skip > 0 {
                let _ = writeln!(out, "# skip {}", summary.skip);
            }
        }
        OutputFormat::Junit => {
            // JUnit XML batch. Schema: <testsuites><testsuite><testcase>.
            // Skipped → <skipped/>. Pass with retry → <system-out>.
            let non_skip: Vec<(&String, &Outcome)> = summary.results.iter()
                .filter(|(_, o)| !o.is_skipped())
                .map(|(n, o)| (n, o))
                .collect();
            let total_s: f64 = non_skip.iter().map(|(_, o)| o.elapsed().as_secs_f64()).sum();
            let timestamp = chrono_like_iso8601();
            let _ = writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
            let _ = writeln!(out,
                "<testsuites name=\"nova_tests\" tests=\"{}\" failures=\"{}\" skipped=\"{}\" time=\"{:.3}\">",
                non_skip.len(), summary.fail, summary.skip, total_s);
            let _ = writeln!(out,
                "  <testsuite name=\"nova_tests\" tests=\"{}\" failures=\"{}\" skipped=\"{}\" time=\"{:.3}\" timestamp=\"{}\">",
                non_skip.len(), summary.fail, summary.skip, total_s, xml_escape(&timestamp));
            // Skipped tests first (per JUnit convention, any order is fine though).
            for (name, outcome) in summary.results.iter().filter(|(_, o)| o.is_skipped()) {
                let (classname, testname) = match name.rfind('/') {
                    Some(idx) => (&name[..idx], &name[idx + 1..]),
                    None => ("", name.as_str()),
                };
                let elapsed_s = outcome.elapsed().as_secs_f64();
                let detail = outcome.detail();
                let _ = writeln!(out,
                    "    <testcase classname=\"{}\" name=\"{}\" time=\"{:.3}\">",
                    xml_escape(classname), xml_escape(testname), elapsed_s);
                let _ = writeln!(out, "      <skipped message=\"{}\"/>", xml_escape(&detail));
                let _ = writeln!(out, "    </testcase>");
            }
            for (name, outcome) in &non_skip {
                let (classname, testname) = match name.rfind('/') {
                    Some(idx) => (&name[..idx], &name[idx + 1..]),
                    None => ("", name.as_str()),
                };
                let elapsed_s = outcome.elapsed().as_secs_f64();
                match outcome {
                    Outcome::Pass { retries, .. } => {
                        if *retries > 0 {
                            // Б.6: retry count visible in JUnit.
                            let _ = writeln!(out,
                                "    <testcase classname=\"{}\" name=\"{}\" time=\"{:.3}\">",
                                xml_escape(classname), xml_escape(testname), elapsed_s);
                            let _ = writeln!(out,
                                "      <system-out>retried {} time(s) before pass</system-out>",
                                retries);
                            let _ = writeln!(out, "    </testcase>");
                        } else {
                            let _ = writeln!(out,
                                "    <testcase classname=\"{}\" name=\"{}\" time=\"{:.3}\"/>",
                                xml_escape(classname), xml_escape(testname), elapsed_s);
                        }
                    }
                    Outcome::Fail { .. } | Outcome::Timeout { .. } => {
                        let stage_str = match outcome {
                            Outcome::Timeout { .. } => "timeout",
                            Outcome::Fail { stage, .. } => match stage {
                                Stage::Codegen { .. }    => "codegen",
                                Stage::Cc { .. }         => "cc",
                                Stage::Run { .. }        => "run",
                                Stage::NoCFile           => "no-c-file",
                                Stage::Expectation { .. }=> "expectation",
                            },
                            _ => "unknown",
                        };
                        let detail = outcome.detail();
                        let _ = writeln!(out,
                            "    <testcase classname=\"{}\" name=\"{}\" time=\"{:.3}\">",
                            xml_escape(classname), xml_escape(testname), elapsed_s);
                        let _ = writeln!(out,
                            "      <failure type=\"{}\" message=\"{}\"/>",
                            xml_escape(stage_str), xml_escape(&detail));
                        let _ = writeln!(out, "    </testcase>");
                    }
                    // Skipped already handled above.
                    _ => {}
                }
            }
            let _ = writeln!(out, "  </testsuite>");
            let _ = writeln!(out, "</testsuites>");
        }
    }
    let _ = out.flush();
}

// ---------- Plan 172.1 U.7.1: CC-FAIL audit harness ----------
//
// Purpose (compiler-conventions §0/§1/§6): C is a sanity-net, NEVER the first
// type-checker. A test that ends in `Stage::Cc` ("CC-FAIL") for a TYPE reason is
// a front-end gap — the checker should have produced a clean Nova diagnostic.
// This harness MEASURES the remaining gap so later 172.1 phases (U.3/U.4/172.2)
// can drive it to zero (the §0-progress metric), and reclassifies every existing
// `EXPECT_CC_ERROR` fixture into type-class (a leak to fix) vs capability-class
// (a legitimate D91 forbid-effect assertion to KEEP) vs toolchain/link.
//
// NB on §3: matching a C-compiler's diagnostic TEXT is not the banned hardcode —
// §3 forbids baking Nova type/fn NAMES into the compiler. Here we pattern-match
// the BACKEND's diagnostic phrases (clang/gcc text + MSVC codes), which is the
// only way to classify cc output. Genuinely ambiguous inputs are reported as
// `Unknown` (not force-fit), per §4 ("no silent holes") and §7.3 (human-confirm
// the borderline set).

/// Classification of a C-compiler failure / `EXPECT_CC_ERROR` assertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CcErrorClass {
    /// Type-system leak: SHOULD be a clean Nova checker diagnostic (§0/§1/§6).
    /// Category mismatch, narrowing, no-overload, no-member, unknown `Nova_` type,
    /// no-such-variant/method. These are the leaks U.7 drives to zero.
    Type,
    /// Capability-isolation (D91 forbid-effect): a method/member is genuinely
    /// absent because the effect was forbidden — a legitimate CC assertion. KEEP.
    Capability,
    /// Toolchain/link failure (linker, file-lock, missing header/runtime symbol).
    /// NOT a type error; a separate bucket the U.7 gate must never count as a leak.
    Toolchain,
    /// Could not be classified from the available text — needs human review.
    Unknown,
}

impl CcErrorClass {
    pub fn label(self) -> &'static str {
        match self {
            CcErrorClass::Type => "TYPE",
            CcErrorClass::Capability => "CAPABILITY",
            CcErrorClass::Toolchain => "TOOLCHAIN",
            CcErrorClass::Unknown => "UNKNOWN",
        }
    }
}

/// clang/gcc text + MSVC codes that denote a TYPE error. Operand `s` must be
/// already-lowercased.
fn cc_text_is_type_class(s: &str) -> bool {
    const PATS: &[&str] = &[
        "incompatible",
        "passing argument",
        "no member named",
        "too few arguments",
        "too many arguments",
        "no matching function",
        "is not a member",
        "is not a structure or union",
        "member reference",
        "subscripted value is not",
        "called object type",
        "conflicting types for",
        "undeclared identifier",
        "unknown type name",
        "initializing",
        // MSVC diagnostic text / codes
        "cannot convert",
        "does not take",
        "c2440", "c2664", "c2660", "c2039", "c2027", "c2065", "c2228", "c2036",
    ];
    PATS.iter().any(|p| s.contains(p))
}

/// clang/gcc/MSVC phrases that denote a TOOLCHAIN/LINK failure (never a type
/// leak). Operand `s` must be already-lowercased.
fn cc_text_is_toolchain(s: &str) -> bool {
    const PATS: &[&str] = &[
        "cannot open output file",
        "spawn cc",
        "mkdir subdir",
        "mkdir obj_dir",
        "undefined reference",
        "undefined symbol",
        "unresolved external",
        "lld-link",
        "ld.lld",
        "linker command failed",
        "lnk2019", "lnk1120", "lnk2001",
        "cannot open include file",
        "file not found",
        "no such file",
        "c1083",
    ];
    PATS.iter().any(|p| s.contains(p))
}

/// Classify a raw CC error string captured at run time (list A — the actual
/// `Stage::Cc` failures on the corpus). Toolchain checked first: a failure that
/// reached the linker compiled cleanly, so it is never a type leak.
pub fn classify_cc_error_text(error: &str) -> CcErrorClass {
    let s = error.to_lowercase();
    if cc_text_is_toolchain(&s) {
        return CcErrorClass::Toolchain;
    }
    if cc_text_is_type_class(&s) {
        return CcErrorClass::Type;
    }
    CcErrorClass::Unknown
}

/// Classify an `EXPECT_CC_ERROR` marker (list B) by its asserted pattern + path
/// context. D91 capability-isolation fixtures live under `negative_capability/`;
/// the asserted symbol's case disambiguates a mangled Nova *type* (`Nova_…`,
/// front-end gap) from a runtime C *function* symbol (`nova_…`, link assertion).
pub fn classify_cc_expect(pat: &str, path: &Path) -> CcErrorClass {
    let p = pat.to_lowercase();
    let path_str = path.to_string_lossy().replace('\\', "/");
    let in_capability_dir = path_str.contains("/negative_capability/");

    // Mangled Nova *type*/variant symbol (capital `Nova_…`, `MemOrdering_…`):
    // unknown-type / no-such-variant / no-such-method = a front-end gap (type-class).
    if pat.starts_with("Nova_") || pat.starts_with("MemOrdering") {
        return CcErrorClass::Type;
    }
    // Lowercase runtime C symbol (e.g. `nova_fn_main_impl`) or an explicit link
    // phrase → a link/toolchain assertion, not a type leak.
    if pat.starts_with("nova_") || cc_text_is_toolchain(&p) {
        return CcErrorClass::Toolchain;
    }
    if cc_text_is_type_class(&p) {
        return CcErrorClass::Type;
    }
    // Empty/generic pattern: rely on directory context.
    if in_capability_dir {
        return CcErrorClass::Capability;
    }
    // No source-only signal (typically an empty-pattern type test outside the
    // capability dir) → needs human review rather than a forced guess (§4/§7.3).
    CcErrorClass::Unknown
}

/// Recursively collect every `.nv` file under `dir` (raw — no folder-module /
/// slow-lane / target-OS filtering), so the EXPECT_CC_ERROR audit is exhaustive
/// over the corpus rather than over the runnable-entry subset.
fn collect_all_nv_raw(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return; };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_all_nv_raw(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("nv") {
            out.push(path);
        }
    }
}

/// Plan 172.1 U.7.1: emit the CC-FAIL audit report.
///
/// - **(A)** Un-expected CC-FAIL leaks on the run corpus, classified — a
///   `Stage::Cc` outcome is, by construction, a test whose cc step failed with
///   NO satisfied `EXPECT_CC_ERROR` (run_one converts a matching EXPECT_CC_ERROR
///   to `Pass`). The type-class subtotal is the §0-progress metric U.7 drives to
///   zero.
/// - **(B)** Every existing `EXPECT_CC_ERROR` fixture under `scan_dirs`,
///   classified type-class (a leak to migrate to a Nova diagnostic) vs
///   capability-class (legitimate D91, KEEP) vs toolchain/link.
pub fn print_cc_leak_report(results: &[(String, Outcome)], scan_dirs: &[PathBuf]) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out);
    let _ = writeln!(out, "===== CC-FAIL AUDIT (Plan 172.1 U.7.1) =====");

    // ---- List A: un-expected CC-FAILs (tests WITHOUT a satisfied EXPECT_CC_ERROR).
    let mut a_rows: Vec<(CcErrorClass, &str, String)> = Vec::new();
    let (mut a_type, mut a_tool, mut a_unknown) = (0usize, 0usize, 0usize);
    for (name, outcome) in results {
        if let Outcome::Fail { stage: Stage::Cc { error }, .. } = outcome {
            let class = classify_cc_error_text(error);
            match class {
                CcErrorClass::Type => a_type += 1,
                CcErrorClass::Toolchain => a_tool += 1,
                // Capability is not expected from raw run-time cc text on the
                // positive corpus; fold any into `unknown` for visibility.
                CcErrorClass::Capability | CcErrorClass::Unknown => a_unknown += 1,
            }
            let detail: String = error.chars().take(140).collect();
            a_rows.push((class, name.as_str(), detail));
        }
    }
    a_rows.sort_by(|x, y| x.0.label().cmp(y.0.label()).then(x.1.cmp(y.1)));
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "[A] Un-expected CC-FAIL leaks on run corpus ({} tests ran):",
        results.len()
    );
    if a_rows.is_empty() {
        let _ = writeln!(out, "  (none)");
    } else {
        for (class, name, detail) in &a_rows {
            let _ = writeln!(out, "  {:<10} {}  # {}", class.label(), name, detail);
        }
    }
    let _ = writeln!(
        out,
        "  --- A totals: type-class={}  toolchain={}  unknown={}  (total CC-FAIL={})",
        a_type, a_tool, a_unknown, a_rows.len()
    );

    // ---- List B: existing EXPECT_CC_ERROR fixtures, classified (source scan).
    let mut files: Vec<PathBuf> = Vec::new();
    for d in scan_dirs {
        if d.is_dir() {
            collect_all_nv_raw(d, &mut files);
        } else if d.extension().and_then(|s| s.to_str()) == Some("nv") {
            files.push(d.clone());
        }
    }
    files.sort();
    files.dedup();
    let mut b_rows: Vec<(CcErrorClass, String, String)> = Vec::new();
    let (mut b_type, mut b_cap, mut b_tool, mut b_unknown) = (0usize, 0usize, 0usize, 0usize);
    for f in &files {
        let Ok(src) = std::fs::read_to_string(f) else { continue; };
        for m in parse_expect(&src) {
            if let ExpectMarker::CcError(pat) = m {
                let class = classify_cc_expect(&pat, f);
                match class {
                    CcErrorClass::Type => b_type += 1,
                    CcErrorClass::Capability => b_cap += 1,
                    CcErrorClass::Toolchain => b_tool += 1,
                    CcErrorClass::Unknown => b_unknown += 1,
                }
                let rel = f.to_string_lossy().replace('\\', "/");
                let pat_disp = if pat.is_empty() { "<any>".to_string() } else { pat.clone() };
                b_rows.push((class, rel, pat_disp));
            }
        }
    }
    b_rows.sort_by(|x, y| x.0.label().cmp(y.0.label()).then(x.1.cmp(&y.1)));
    let _ = writeln!(out);
    let _ = writeln!(out, "[B] Existing EXPECT_CC_ERROR fixtures (classified):");
    if b_rows.is_empty() {
        let _ = writeln!(out, "  (none)");
    } else {
        for (class, path, pat) in &b_rows {
            let _ = writeln!(out, "  {:<10} {}  // EXPECT_CC_ERROR {}", class.label(), path, pat);
        }
    }
    let _ = writeln!(
        out,
        "  --- B totals: type-class={}  capability={}  toolchain={}  unknown={}  (total={})",
        b_type, b_cap, b_tool, b_unknown, b_rows.len()
    );

    // ---- Headline §0-progress metric.
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        ">>> U.7 §0-progress metric — type-class CC-FAIL leaks (A) = {}",
        a_type
    );
    let _ = writeln!(
        out,
        ">>> EXPECT_CC_ERROR still type-class (candidates to become Nova diagnostics) = {}",
        b_type
    );
    let _ = out.flush();
}

/// Best-effort ISO-8601 timestamp без extra deps. Format: YYYY-MM-DDTHH:MM:SS.
/// На systems где SystemTime accuracy ≥1 s — достаточно для JUnit timestamp.
fn chrono_like_iso8601() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs()).unwrap_or(0);
    // Простой Y/M/D разбор. Не handlим leap seconds, UTC always.
    let days = (secs / 86400) as i64;
    let h = ((secs % 86400) / 3600) as u32;
    let m = ((secs % 3600) / 60) as u32;
    let s = (secs % 60) as u32;
    // Days since 1970-01-01. Простое вычисление Y/M/D через
    // алгоритм Howard Hinnant (civil_from_days).
    let (y, mo, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", y, mo, d, h, m, s)
}

/// Howard Hinnant's civil_from_days — стандартный алгоритм
/// для конверсии days-since-epoch → (year, month, day) без libc/chrono.
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe as i32 + (era as i32) * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

#[cfg(test)]
mod tests {

    #[test]
    fn test_strict_effects_marker_is_a_whole_header_line() {
        use super::requests_strict_effects;

        assert!(requests_strict_effects("  // TEST_STRICT_EFFECTS  \r\n"));
        assert!(!requests_strict_effects("// See TEST_STRICT_EFFECTS"));
        assert!(!requests_strict_effects("// TEST_STRICT_EFFECTS extra"));
        assert!(!requests_strict_effects("fn f() => 1 // TEST_STRICT_EFFECTS"));
        let header = "// comment\n".repeat(29);
        assert!(requests_strict_effects(&format!("{header}// TEST_STRICT_EFFECTS")));
        assert!(!requests_strict_effects(&format!("{header}\n// TEST_STRICT_EFFECTS")));
    }

    #[test]
    fn test_strict_effects_scope_is_thread_local_and_unwind_safe() {
        use crate::strict_effects::{strict_effects_enabled, with_test_strict_effects};
        use std::sync::Barrier;

        let default = strict_effects_enabled();
        let barrier = Barrier::new(2);
        let concurrent = std::thread::scope(|scope| {
            let other = scope.spawn(|| {
                barrier.wait();
                let enabled = with_test_strict_effects(false, strict_effects_enabled);
                barrier.wait();
                enabled
            });
            with_test_strict_effects(true, || {
                barrier.wait();
                barrier.wait();
                assert!(strict_effects_enabled());
                assert!(with_test_strict_effects(false, strict_effects_enabled));

                let panicked = std::panic::catch_unwind(|| {
                    with_test_strict_effects(true, || panic!("nested compilation panic"));
                });
                assert!(panicked.is_err());
                assert!(strict_effects_enabled());
            });
            other.join().unwrap()
        });
        assert_eq!(concurrent, default);
        assert_eq!(strict_effects_enabled(), default);

        let panicked = std::panic::catch_unwind(|| {
            with_test_strict_effects(true, || panic!("compilation panic"));
        });
        assert!(panicked.is_err());
        assert_eq!(strict_effects_enabled(), default);
    }

    #[test]
    fn test_strict_effects_runner_restores_mode_after_a_diagnostic() {
        // Match the stack used by run_all's codegen workers.
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                use super::*;
                use crate::strict_effects::strict_effects_enabled;

                let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
                let stdlib_dir = crate::manifest::resolve_std_path(repo);
                let dir = TempSubdir::new(
                    std::env::temp_dir().join(format!("nova_test_strict_effects_{}", std::process::id())),
                    false,
                ).unwrap();
                let marked = dir.path().join("marked.nv");
                let neighbor = dir.path().join("neighbor.nv");
                // The corpus fixture opts into strict mode itself. Construct
                // both controls from the same unmarked source, including its pins.
                let source = include_str!("../../spec_tests/strict_effects/neg_transitive_undeclared.nv")
                    .lines()
                    .filter(|line| line.trim() != "// TEST_STRICT_EFFECTS")
                    .collect::<Vec<_>>()
                    .join("\n");
                assert!(!requests_strict_effects(&source));
                let expect = "// EXPECT_COMPILE_ERROR E_UNDECLARED_TRANSITIVE_EFFECT";
                std::fs::write(&marked, format!("// TEST_STRICT_EFFECTS\n{expect}\n{source}")).unwrap();
                std::fs::write(
                    &neighbor,
                    format!("{expect}\n{}", source.replace(
                        "module strict_effects.neg_transitive_undeclared", "module neighbor",
                    )),
                ).unwrap();

                // Both outcomes are decided before invoking a native toolchain.
                let toolchain = Toolchain::Gcc { gcc: "unused".into() };
                let run = |nv_file: &Path| run_one(&TestBuildOpts {
                    nv_file,
                    toolchain: &toolchain,
                    mode: Mode::Dev,
                    cg_include: dir.path(),
                    rt_dir: dir.path(),
                    tmp_dir: dir.path(),
                    display: "strict effects unit test",
                    keep_artifacts: false,
                    libuv: None,
                    timeout: Duration::from_secs(60),
                    gc_kind: GcKind::default(),
                    verbosity: Verbosity::Normal,
                    mono_depth: None,
                    maxprocs_budget: None,
                    contracts_mode: ast::ContractsMode::Checked,
                    repo,
                    stdlib_dir: &stdlib_dir,
                }, &mut (0, 0));

                let default = strict_effects_enabled();
                let marked_outcome = run(&marked);
                assert!(matches!(marked_outcome, Outcome::Pass { .. }), "{marked_outcome:?}");
                let neighbor_outcome = run(&neighbor);
                if default {
                    assert!(matches!(neighbor_outcome, Outcome::Pass { .. }), "{neighbor_outcome:?}");
                } else {
                    assert!(matches!(
                        neighbor_outcome,
                        Outcome::Fail {
                            stage: Stage::Expectation { mismatch: ExpectMismatch::NoCompileError { .. } },
                            ..
                        }
                    ), "{neighbor_outcome:?}");
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn consecutive_pins_require_both_errors_on_the_following_line() {
        let entries = crate::lints::parse_nova_expect_comments(
            "// nova:expect E_ONE -- cause\n// nova:expect E_TWO -- consequence\nitem\n",
        );
        let pins: Vec<_> = entries.iter().collect();
        let entry = std::path::Path::new("entry.nv");
        let check = |text: &str| super::check_pinned_diagnostics(entry, &pins, text, super::PinKind::Error);
        let first = "entry.nv:3:1: error: [E_ONE] first";
        let second = "entry.nv:3:1: error: [E_TWO] second";
        assert!(check(&format!("{second}\n{first}")).is_ok());
        assert!(check(first).is_err());
        assert!(check(second).is_err());
        assert!(check(&format!("{first}\n{first}")).is_err());
        assert!(check(&format!("{second}\nentry.nv:2:1: error: [E_ONE] first")).is_err());
    }

    #[test]
    fn warning_pins_check_the_entry_line_and_complete_code() {
        let entries = crate::lints::parse_nova_expect_comments(
            "// nova:expect W_ONE -- first\nfirst\n",
        );
        let pins: Vec<_> = entries.iter().collect();
        let entry = std::path::Path::new("entry.nv");
        let check = |text: &str| super::check_pinned_diagnostics(entry, &pins, text, super::PinKind::Warning);
        assert!(check("entry.nv:2:1: warning: [W_ONE] first\nentry.nv:5:1: warning: other").is_ok());
        assert!(check("entry.nv:1:1: warning: [W_ONE] first").is_err());
        assert!(check("peer.nv:2:1: warning: [W_ONE] first").is_err());
        assert!(check("entry.nv:2:1: warning: [W_ONE_EXTRA] first").is_err());
        assert!(check("entry.nv:2:1: warning: different\n    | W_ONE").is_err());
        assert!(check("entry.nv:2:1: error: [W_ONE] lint stream").is_ok());
    }

    #[test]
    fn exact_negative_pins_require_one_entry_error_each() {
        let entries = crate::lints::parse_nova_expect_comments(
            "// nova:expect E_ONE -- first\nfirst\n// nova:expect E_TWO -- second\nsecond\n",
        );
        let pins: Vec<_> = entries.iter().collect();
        let entry = std::path::Path::new("entry.nv");
        let first = "entry.nv:2:1: error: [E_ONE] first";
        let second = "entry.nv:4:1: error: [E_TWO] second";
        let check = |text: &str| super::check_pinned_diagnostics(entry, &pins, text, super::PinKind::Error);
        assert!(check(&format!("{second}\n{first}")).is_ok());
        assert!(check(first).is_err());
        assert!(check(&format!("{first}\n{second}\n{second}")).is_err());
        assert!(check(&format!("{first}\npeer.nv:4:1: error: [E_TWO] second")).is_err());
        assert!(check(&format!("{first}\nentry.nv:4:1: error: [E_TWO_EXTRA] second")).is_err());
        assert!(check(&format!("{first}\n    | E_TWO")).is_err());
        assert!(check(&format!("{first}\n{second}\npeer.nv:1:1: error: unrelated")).is_err());
    }


    // ---- Registry 221.1 #975: the runner must NAME the signal ----------
    //
    // The Unix arm of `signal_note` is `cfg`-excluded on the machine this is
    // written on, so it cannot be typechecked here, let alone run. The first
    // fix on this row was accepted on the strength of ONE CI log line saying
    // `убит сигналом SIGSEGV(11)` -- evidence that arrives hours later and only
    // if something happens to crash. This test moves the proof to the build: on
    // any Unix runner it either passes or the suite goes red, and it needs no
    // crash to happen.
    //
    // `from_raw(11)` is a wait-status whose low seven bits are the signal, which
    // is what `ExitStatus::signal()` reads.
    // ---- Registry 221.1 #1135: the archive key must SEE the compiler --------
    //
    // The defect was an ABSENT measurement, not a wrong one: on Unix
    // `resolve_archive_cc_path` returned the bare name `cc`, `metadata("cc")`
    // resolved against the CWD and failed, and the fingerprint came back `None`.
    // The key stayed stable -- the Option's discriminant hashes -- so nothing ever
    // looked broken while a clang upgrade quietly failed to bust the cache.
    //
    // The FIRST probe for this tried to observe the side effect (a new bucket
    // appearing after swapping $CC) and showed nothing at all, because a plain
    // fixture run does not build the archive. The property is what can be called
    // alone, so the property is what is tested -- the same reasoning the module
    // comment above gives for testing logic rather than whole runs.
    #[cfg(unix)]
    #[test]
    fn archive_key_sees_the_compiler() {
        use std::path::PathBuf;
        // ЧЕРЕЗ НАСТОЯЩУЮ ДВЕРЬ. Первая редакция этого теста звала помощник
        // `resolve_cc_absolute` напрямую — и оставалась ЗЕЛЁНОЙ с выключателем,
        // возвращавшим дофиксное поведение, потому что сломана была не она.
        // Проба в обе стороны поймала это немедленно: тест, зелёный без фикса,
        // не доказывает ничего.
        let tc = super::Toolchain::Gcc { gcc: PathBuf::from("gcc") };
        let p = nova_driver_support::native_runtime::resolve_archive_cc_path(&tc);
        assert!(
            p.is_absolute(),
            "compiler path not resolved: {:?} -- metadata() of a bare name fails",
            p
        );
        assert!(
            nova_driver_support::native_runtime::rt_archive_compiler_fingerprint(&p).is_some(),
            "no fingerprint for {:?} -- the archive key would carry no compiler",
            p
        );

        // Обратная сторона: несуществующее имя обязано остаться БЕЗ отпечатка,
        // иначе ключ принял бы выдумку за измерение.
        let bogus = nova_driver_support::native_runtime::resolve_cc_absolute("nova-no-such-compiler-1135");
        assert!(nova_driver_support::native_runtime::rt_archive_compiler_fingerprint(&bogus).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn signal_note_names_the_signal() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;

        let segv = super::signal_note(&ExitStatus::from_raw(11));
        assert!(segv.contains("SIGSEGV"), "SIGSEGV not named: {:?}", segv);
        assert!(segv.contains("11"), "signal number missing: {:?}", segv);

        // A signal outside our table must still be reported BY NUMBER rather
        // than silently dropped -- that silence is the defect itself.
        let odd = super::signal_note(&ExitStatus::from_raw(31));
        assert!(odd.contains("31"), "unnamed signal lost its number: {:?}", odd);

        // And a normal exit must add nothing, or every green run would carry a
        // note about a signal that never arrived.
        let ok = super::signal_note(&ExitStatus::from_raw(0));
        assert!(ok.is_empty(), "note added to a signal-free exit: {:?}", ok);
    }

    // ---- Реестр 221.1 №990: отчётный путь не теряет улику -------------
    //
    // ПРОБА ЗДЕСЬ, А НЕ В ПРОГОНЕ, ПОТОМУ ЧТО ДЕФЕКТ ЖИЛ ДВА МЕСЯЦА
    // именно в виде логики, которую нечем было вызвать отдельно: она стояла
    // внутри трёхсотстрочной функции и проверялась только целым прогоном — то есть
    // проверить её было нечем.

    /// Стек той же формы, что пишет `nova_rt/segv_diag.c`, с тридцатью кадрами.
    /// Форма взята из ЖИВОГО лога (nova-p274, 2026-09-06), а не придумана:
    /// зелёная проба на несуществующей форме доказывает ничего (реестр №989).
    fn synthetic_segv_stack() -> Vec<String> {
        let mut v: Vec<String> = vec![
            "Running 1 tests...".to_string(),
            "".to_string(),
            "=== [SEGV-DIAG] EXCEPTION_ACCESS_VIOLATION ===".to_string(),
            "PID=1234 TID=5678".to_string(),
            "ExceptionCode:    0xC0000005".to_string(),
            "ExceptionAddress: 0x7FF722765D0D (RIP at fault)".to_string(),
            "AccessMode:       read (info[0]=0)".to_string(),
            "FaultAddress:     0x0000000000000008 (target of the bad op)".to_string(),
            "ExeBase:          0x7FF722000000".to_string(),
            "RIP-RVA:          0x765D0D (= RIP - ExeBase, if RIP in exe)".to_string(),
            "RIP=0000765D0D RSP=00000000AB RBP=00000000CD".to_string(),
            "RAX=0000000000 RBX=0000000000 RCX=0000000000 RDX=0000000000".to_string(),
            "=== Stack trace (frame[1] = caller of crash site = KEYSTONE) ==="
                .to_string(),
        ];
        for i in 0..30 {
            v.push(format!("  #{:02} 00007FF700000000  bin!frame_{}+0x10", i, i));
        }
        v.push("=== [SEGV-DIAG END] ===".to_string());
        v
    }

    #[test]
    fn diag_head_window_keeps_the_crash_site_not_the_windows_startup() {
        let owned = synthetic_segv_stack();
        let lines: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
        let got = diag_head_window(&lines).expect("окно не найдено при живой диагностике");

        // Различающее причину — на месте.
        assert!(got.contains("ExceptionCode:    0xC0000005"), "нет кода исключения: {}", got);
        assert!(got.contains("FaultAddress:"), "нет адреса обращения: {}", got);
        assert!(got.contains("RIP-RVA:"), "нет RVA: {}", got);
        // ТОЧКА ПАДЕНИЯ — главное, что терялось до фикса.
        assert!(got.contains("frame_0"), "нет кадра #00: {}", got);
        assert!(got.contains("frame_1"), "нет кадра #01 (KEYSTONE): {}", got);
        // Глубокие кадры НЕ берутся: именно они раньше съедали весь бюджет.
        assert!(!got.contains("frame_29"), "глубокий кадр попал в окно: {}", got);
        // Дамп регистров НЕ берётся — иначе способ 3 повторился бы в новом месте.
        assert!(!got.contains("RAX="), "дамп регистров съел бюджет: {}", got);

        // ОБРАТНАЯ СТОРОНА ПРОБЫ, ВСТРОЕННАЯ В ТЕСТ. Зелёный тест на новом
        // коде не доказывает, что старый был плох. Поэтому ЗДЕСЬ ЖЕ считается, что
        // вернуло бы ПРЕЖНЕЕ правило (шесть ПОСЛЕДНИХ строк) на ТОМ ЖЕ входе.
        // Если когда-нибудь эти два результата совпадут — значит проба перестала
        // различать фикс и его отсутствие, и её надо пересматривать, а не верить ей.
        let as_old_rule: String = {
            let last: Vec<&str> = lines.iter().rev().take(6).copied().collect();
            last.into_iter().rev().collect::<Vec<_>>().join(" | ")
        };
        assert!(as_old_rule.contains("frame_29"),
                "старое правило брало ГЛУБОКИЕ кадры — вход перестал воспроизводить дефект: {}",
                as_old_rule);
        assert!(!as_old_rule.contains("ExceptionCode:"),
                "старое правило теряло код исключения: {}", as_old_rule);
        assert!(!as_old_rule.contains("frame_1 "),
                "старое правило теряло KEYSTONE-кадр: {}", as_old_rule);
    }

    #[test]
    fn diag_head_window_is_silent_without_diagnostics() {
        // Обратная сторона: без диагностики поведение обязано остаться ПРЕЖНИМ
        // (шесть последних строк) — фикс обязан красить ровно то, что чинил.
        let owned = vec![
            "Running 1 tests...".to_string(),
            "some output".to_string(),
            "more output".to_string(),
        ];
        let lines: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
        assert!(diag_head_window(&lines).is_none());
    }

    #[test]
    fn trunc_detail_never_truncates_silently() {
        let short = "короткая деталь";
        assert_eq!(trunc_detail(short), short, "короткое не трогается");

        let long: String = std::iter::repeat('x').take(1000).collect();
        let got = trunc_detail(&long);
        // До фикса здесь было ровно 600 символов без единого признака обрезки,
        // и читатель видел «вот всё, что известно» вместо «текст оборван».
        assert!(got.contains("обрезано"), "обрезка молчалива: {}", got);
        assert!(got.contains("1000"), "не назван полный размер: {}", got);
        assert!(got.contains("NOVA_DEBUG_RUN_DUMP"), "не сказано, чем добрать остальное: {}", got);
    }

    #[test]
    fn merged_cu_detail_puts_the_verdict_before_the_long_text() {
        // Способ 2: при фиксированном бюджете порядок слов решает, что выживет.
        let raw: String = std::iter::repeat('y').take(900).collect();
        let got = merged_cu_detail(1179, None, &raw, "a.nv, b.nv");
        let verdict_at = got.find("НЕ определён").expect("в строке нет вердикта атрибуции");
        let raw_at = got.find("yyy").expect("в строке нет raw_detail");
        assert!(verdict_at < raw_at,
                "вердикт стоит ПОСЛЕ длинного текста — обрезка съест его первым");
        // И главное, сквозная приёмка строки №990: после обрезки вердикт ВСЁ ЕЩЁ виден.
        let printed = trunc_detail(&got);
        assert!(printed.contains("НЕ определён"),
                "после обрезки вердикт пропал — ровно дефект №990: {}", printed);
        assert!(printed.contains("обрезано"), "обрезка молчалива: {}", printed);
    }
    use super::*;

    fn first_marker(src: &str) -> Option<ExpectMarker> {
        parse_expect(src).into_iter().next()
    }

    // ---- [M-test-runner-tempdir-race-jobs]: transient exec-lock classifier ----

    #[test]
    fn exec_lock_classifies_transient_windows_codes() {
        // ERROR_ACCESS_DENIED / ERROR_SHARING_VIOLATION — the two codes a
        // freshly-linked .exe momentarily locked by AV/Defender scan-on-
        // execute (or another process still holding a handle) surfaces as.
        // These SHOULD be retried instead of failing the test outright.
        let denied = std::io::Error::from_raw_os_error(5);
        let sharing = std::io::Error::from_raw_os_error(32);
        assert!(is_transient_exec_lock_error(&denied));
        assert!(is_transient_exec_lock_error(&sharing));
    }

    #[test]
    fn exec_lock_does_not_classify_real_errors() {
        // A genuinely missing binary / real permissions problem must NOT be
        // retried — that would turn an honest failure into a false PASS (or
        // just needlessly slow down a real, reproducible failure).
        let not_found = std::io::Error::from_raw_os_error(2); // ERROR_FILE_NOT_FOUND
        let generic = std::io::Error::new(std::io::ErrorKind::Other, "boom");
        assert!(!is_transient_exec_lock_error(&not_found));
        assert!(!is_transient_exec_lock_error(&generic));
    }

    // ---- Plan 172.1 U.7.1: CC-FAIL classifier tests ----

    #[test]
    fn cc_classify_text_type_vs_toolchain() {
        // Type-class C diagnostics (clang/gcc text + MSVC codes).
        assert_eq!(
            classify_cc_error_text("foo.c:9:5: error: passing 'int' to parameter of incompatible type 'nova_str'"),
            CcErrorClass::Type
        );
        assert_eq!(
            classify_cc_error_text("error: no member named 'host_str' in 'NovaSocketAddr'"),
            CcErrorClass::Type
        );
        assert_eq!(
            classify_cc_error_text("error: too few arguments to function call, expected 2"),
            CcErrorClass::Type
        );
        assert_eq!(
            classify_cc_error_text("error: member reference type 'nova_int' (aka 'long long') is not a structure or union"),
            CcErrorClass::Type
        );
        // codegen-emitted invalid C (lvalue cast) is NOT a type-checking gap →
        // stays Unknown for human review, not force-fit into Type.
        assert_eq!(
            classify_cc_error_text("error: assignment to cast is illegal, lvalue casts are not supported"),
            CcErrorClass::Unknown
        );
        assert_eq!(
            classify_cc_error_text("x.c(12): error C2440: 'initializing': cannot convert from 'int' to 'char'"),
            CcErrorClass::Type
        );
        // Toolchain/link must win even if a type-looking token appears.
        assert_eq!(
            classify_cc_error_text("lld-link: error: undefined symbol: nova_fn_main_impl"),
            CcErrorClass::Toolchain
        );
        assert_eq!(
            classify_cc_error_text("spawn cc: program not found"),
            CcErrorClass::Toolchain
        );
        assert_eq!(
            classify_cc_error_text("LINK : fatal error LNK1120: 1 unresolved externals"),
            CcErrorClass::Toolchain
        );
        // Genuinely unclassifiable → Unknown, not a forced guess (§4).
        assert_eq!(classify_cc_error_text("some unrelated message"), CcErrorClass::Unknown);
    }

    #[test]
    fn cc_classify_expect_by_pattern_and_path() {
        use std::path::PathBuf;
        // Empty pattern in the capability dir = legitimate D91 assertion (KEEP).
        let cap = PathBuf::from("nova_tests/negative_capability/channel_sender_no_recv.nv");
        assert_eq!(classify_cc_expect("", &cap), CcErrorClass::Capability);
        // Type-class pattern.
        let typ = PathBuf::from("nova_tests/plan135/neg2_wrong_arg_type.nv");
        assert_eq!(classify_cc_expect("incompatible type", &typ), CcErrorClass::Type);
        let nomem = PathBuf::from("nova_tests/plan135/neg1_no_overload_not_found.nv");
        assert_eq!(classify_cc_expect("no member named", &nomem), CcErrorClass::Type);
        // Mangled Nova *type*/variant symbol (capital) = front-end gap (type-class).
        let atomics = PathBuf::from("nova_tests/atomics/neg/x.nv");
        assert_eq!(classify_cc_expect("Nova_AtomicI32_static_from_bytes", &atomics), CcErrorClass::Type);
        assert_eq!(classify_cc_expect("MemOrdering_NoSuchVariant", &atomics), CcErrorClass::Type);
        // Lowercase runtime C symbol = link/toolchain assertion (NOT a type leak).
        let link = PathBuf::from("nova_tests/plan159/neg_library_not_pruned.nv");
        assert_eq!(classify_cc_expect("nova_fn_main_impl", &link), CcErrorClass::Toolchain);
        // Empty pattern outside the capability dir = no source-only signal → review.
        let amb = PathBuf::from("nova_tests/plan59/neg/f9_tuple_type_mismatch_rejected.nv");
        assert_eq!(classify_cc_expect("", &amb), CcErrorClass::Unknown);
    }

    #[test]
    fn parse_expect_compile_error() {
        let src = "// EXPECT_COMPILE_ERROR undefined identifier\nmodule x\n";
        match first_marker(src) {
            Some(ExpectMarker::CompileError(p)) => assert_eq!(p, "undefined identifier"),
            other => panic!("expected CompileError, got {:?}", other),
        }
    }

    #[test]
    fn parse_expect_runtime_panic() {
        let src = "// EXPECT_RUNTIME_PANIC index out of bounds\nmodule x\n";
        match first_marker(src) {
            Some(ExpectMarker::RuntimePanic(p)) => assert_eq!(p, "index out of bounds"),
            other => panic!("expected RuntimePanic, got {:?}", other),
        }
    }

    #[test]
    fn parse_expect_exit_code() {
        let src = "// EXPECT_EXIT_CODE 42\nmodule x\n";
        match first_marker(src) {
            Some(ExpectMarker::ExitCode(n)) => assert_eq!(n, 42),
            other => panic!("expected ExitCode, got {:?}", other),
        }
    }

    #[test]
    fn parse_expect_stdout() {
        let src = "// EXPECT_STDOUT hello\nmodule x\n";
        match first_marker(src) {
            Some(ExpectMarker::Stdout(p)) => assert_eq!(p, "hello"),
            other => panic!("expected Stdout, got {:?}", other),
        }
    }

    #[test]
    fn parse_expect_stderr() {
        let src = "// EXPECT_STDERR panic\nmodule x\n";
        match first_marker(src) {
            Some(ExpectMarker::Stderr(p)) => assert_eq!(p, "panic"),
            other => panic!("expected Stderr, got {:?}", other),
        }
    }

    #[test]
    fn parse_expect_multi_marker() {
        // RUNTIME_PANIC + STDOUT работают вместе — оба маркера собираются.
        let src = "// EXPECT_RUNTIME_PANIC nova: unhandled Fail: bang\n\
                   // EXPECT_STDOUT DEFER_FIRED\nmodule x\n";
        let markers = parse_expect(src);
        assert_eq!(markers.len(), 2, "expected 2 markers, got {:?}", markers);
        assert!(matches!(&markers[0], ExpectMarker::RuntimePanic(p) if p == "nova: unhandled Fail: bang"));
        assert!(matches!(&markers[1], ExpectMarker::Stdout(p) if p == "DEFER_FIRED"));
    }

    #[test]
    fn parse_expect_multiple_stdout() {
        // Несколько EXPECT_STDOUT-паттернов — все собираются.
        let src = "// EXPECT_STDOUT line1\n// EXPECT_STDOUT line2\nmodule x\n";
        let markers = parse_expect(src);
        assert_eq!(markers.len(), 2);
        assert!(matches!(&markers[0], ExpectMarker::Stdout(p) if p == "line1"));
        assert!(matches!(&markers[1], ExpectMarker::Stdout(p) if p == "line2"));
    }

    #[test]
    fn parse_expect_skips_after_30_lines() {
        // 30 пустых + комментарий-маркер на 31-й
        let mut src = String::new();
        for _ in 0..30 {
            src.push_str("\n");
        }
        src.push_str("// EXPECT_EXIT_CODE 7\n");
        assert!(parse_expect(&src).is_empty());
    }

    #[test]
    fn parse_expect_none_no_marker() {
        let src = "module x\nfn main() { print(\"hi\") }\n";
        assert!(parse_expect(src).is_empty());
    }

    #[test]
    fn parse_expect_after_module_line() {
        // Ф.15 regression: до fix'а `?` оператор возвращал None на
        // первой non-`//` строке, не дочитав маркер ниже.
        let src = "module foo\n\n// EXPECT_EXIT_CODE 42\ntest \"x\" {}\n";
        match first_marker(src) {
            Some(ExpectMarker::ExitCode(42)) => {}
            other => panic!("expected ExitCode(42), got {:?}", other),
        }
    }

    #[test]
    fn parse_expect_after_blank_line() {
        // Blank line на 1-й строке не должна abort'нуть поиск.
        let src = "\n// EXPECT_STDOUT hello\nmodule foo\n";
        match first_marker(src) {
            Some(ExpectMarker::Stdout(p)) => assert_eq!(p, "hello"),
            other => panic!("expected Stdout(hello), got {:?}", other),
        }
    }

    #[test]
    fn parse_expect_mixed_comment_and_code() {
        // Mix of comment, code, and marker — marker должен найтись.
        let src = "// some doc comment\nmodule foo\n// more doc\n\
                   // EXPECT_RUNTIME_PANIC index out of bounds\ntest {}\n";
        match first_marker(src) {
            Some(ExpectMarker::RuntimePanic(p)) => assert_eq!(p, "index out of bounds"),
            other => panic!("expected RuntimePanic, got {:?}", other),
        }
    }

    // ---------- Plan 83.1 Ф.2: parse_env (`// ENV NAME=VALUE`) ----------

    #[test]
    fn parse_env_single() {
        let src = "// ENV NOVA_MAXPROCS=3\nmodule x\n";
        assert_eq!(parse_env(src), vec![("NOVA_MAXPROCS".into(), "3".into())]);
    }

    #[test]
    fn parse_env_multiple() {
        let src = "// ENV FOO=1\n// ENV BAR=two\nmodule x\n";
        assert_eq!(
            parse_env(src),
            vec![
                ("FOO".into(), "1".into()),
                ("BAR".into(), "two".into()),
            ]
        );
    }

    #[test]
    fn parse_env_empty_value() {
        // VALUE может быть пустым — переменная задаётся пустой строкой.
        let src = "// ENV NOVA_MAXPROCS=\nmodule x\n";
        assert_eq!(parse_env(src), vec![("NOVA_MAXPROCS".into(), "".into())]);
    }

    #[test]
    fn parse_env_value_with_equals() {
        // Только первый `=` разделяет; остаток уходит в VALUE.
        let src = "// ENV KEY=a=b=c\nmodule x\n";
        assert_eq!(parse_env(src), vec![("KEY".into(), "a=b=c".into())]);
    }

    #[test]
    fn parse_env_requires_separator() {
        // `ENVOTHER` не должен матчиться как директива ENV.
        let src = "// ENVOTHER=1\nmodule x\n";
        assert!(parse_env(src).is_empty());
    }

    #[test]
    fn parse_env_ignores_no_equals() {
        let src = "// ENV JUSTNAME\nmodule x\n";
        assert!(parse_env(src).is_empty());
    }

    #[test]
    fn parse_env_none() {
        let src = "module x\ntest \"t\" {}\n";
        assert!(parse_env(src).is_empty());
    }

    #[test]
    fn parse_env_skips_after_30_lines() {
        let mut src = String::new();
        for _ in 0..30 {
            src.push('\n');
        }
        src.push_str("// ENV NOVA_MAXPROCS=4\n");
        assert!(parse_env(&src).is_empty());
    }

    // ---------- [A-S1 mutclock-regress]: collect_marker_sources ----------
    // Root cause of the mut_clock auto-idle-advance ordering flake: a
    // folder-module CU's `opts.nv_file` is the alphabetically-first peer
    // (e.g. `core.nv`), which typically has no header directives — those
    // live on the peer that declares the `test "..."` blocks (`core_test.nv`).
    // `collect_marker_sources` must surface that peer's own source as a
    // SEPARATE entry (not lose it past a naive 30-line-of-the-concatenation
    // cutoff) so callers' per-source `parse_env`/etc still see it.

    #[test]
    fn collect_marker_sources_single_file_no_peers() {
        let dir = std::env::temp_dir().join(format!("nova_cms_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let entry = dir.join("solo.nv");
        std::fs::write(&entry, "module solo\ntest \"x\" { assert(true) }\n").unwrap();
        let src = std::fs::read_to_string(&entry).unwrap();
        let sources = collect_marker_sources(&src, &entry);
        assert_eq!(sources.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collect_marker_sources_finds_same_module_peer_directive() {
        let dir = std::env::temp_dir().join(format!("nova_cms_test2_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // Entry file: alphabetically first, same shape as core.nv — no
        // ENV directive of its own, `module` line pushed past line 30 by
        // a long header comment (mirrors the real fixture).
        let entry = dir.join("core.nv");
        let mut entry_src = String::new();
        for i in 0..40 {
            entry_src.push_str(&format!("// header line {}\n", i));
        }
        entry_src.push_str("module testing.handlers\n");
        std::fs::write(&entry, &entry_src).unwrap();
        // Peer file: alphabetically after, carries the directive AND the
        // `test` blocks — same module declaration.
        let peer = dir.join("core_test.nv");
        std::fs::write(
            &peer,
            "// ENV NOVA_AUTOARM=0\nmodule testing.handlers\ntest \"y\" { assert(true) }\n",
        )
        .unwrap();
        let sources = collect_marker_sources(&entry_src, &entry);
        assert_eq!(sources.len(), 2, "expected entry + 1 same-module peer");
        // Simulates the `run_one` merge: at least one source must parse
        // the directive — this is exactly what silently returned empty
        // before the fix (parse_env(&src) only ever saw `entry_src`).
        let found_autoarm = sources
            .iter()
            .flat_map(|s| parse_env(s))
            .any(|(k, v)| k == "NOVA_AUTOARM" && v == "0");
        assert!(found_autoarm, "NOVA_AUTOARM=0 directive from peer file must be visible");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collect_marker_sources_ignores_different_module_peer() {
        let dir = std::env::temp_dir().join(format!("nova_cms_test3_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let entry = dir.join("a.nv");
        let entry_src = "module a\ntest \"x\" { assert(true) }\n".to_string();
        std::fs::write(&entry, &entry_src).unwrap();
        // Unrelated .nv file in the same directory, different module —
        // must NOT be pulled in.
        let unrelated = dir.join("b.nv");
        std::fs::write(&unrelated, "// ENV SHOULD_NOT_APPEAR=1\nmodule b\n").unwrap();
        let sources = collect_marker_sources(&entry_src, &entry);
        assert_eq!(sources.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------- Plan 26 Ф.17 #11: civil_from_days regression tests ----------

    #[test]
    fn civil_from_days_epoch() {
        // Unix epoch 1970-01-01.
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[test]
    fn civil_from_days_y2k() {
        // 2000-01-01 = 10957 дней с epoch.
        assert_eq!(civil_from_days(10957), (2000, 1, 1));
    }

    #[test]
    fn civil_from_days_leap_year_29_feb() {
        // 2000 leap year → 29 Feb валидно. 10957 + 31 + 28 = 11016.
        assert_eq!(civil_from_days(11016), (2000, 2, 29));
        // Следующий день — 1 Mar.
        assert_eq!(civil_from_days(11017), (2000, 3, 1));
    }

    #[test]
    fn civil_from_days_recent() {
        // 2024-01-15 = 19737 дней с epoch.
        assert_eq!(civil_from_days(19737), (2024, 1, 15));
    }

    // ---------- Plan 26 Ф.16 #10: duplicate marker first-wins ----------

    #[test]
    fn parse_expect_duplicate_first_wins() {
        let src = "// EXPECT_EXIT_CODE 1\n// EXPECT_STDOUT hello\ntest {}\n";
        match first_marker(src) {
            Some(ExpectMarker::ExitCode(1)) => {}
            other => panic!("expected ExitCode(1) (first), got {:?}", other),
        }
    }

    #[test]
    fn display_name_simple() {
        let path = Path::new("d:/repo/nova_tests/basics/literals.nv");
        let cwd = Path::new("d:/repo");
        assert_eq!(display_name(path, cwd), "nova_tests/basics/literals");
    }

    #[test]
    fn display_name_stdlib() {
        let path = Path::new("d:/repo/std/checksums/fnv.nv");
        let cwd = Path::new("d:/repo");
        assert_eq!(display_name(path, cwd), "std/checksums/fnv");
    }

    // Решение — чистой функцией: два теста ниже не трогают среду вовсе и
    // потому не могут мешать ни друг другу, ни соседям по процессу.
    #[test]
    fn march_flag_default() {
        assert_eq!(march_flag_for(false), if cfg!(target_arch = "aarch64") { "armv8-a" } else { "x86-64-v3" });
    }

    #[test]
    fn march_flag_native_env() {
        assert_eq!(march_flag_for(true), "native");
    }

    /// Среду читает РОВНО ОДИН тест — иначе возвращается та самая гонка.
    /// Обе стороны проверяются здесь последовательно, в известном порядке.
    #[test]
    fn march_flag_reads_the_environment() {
        std::env::set_var("NOVA_MARCH_NATIVE", "1");
        assert_eq!(march_flag(), "native");
        std::env::remove_var("NOVA_MARCH_NATIVE");
        assert_eq!(march_flag(), if cfg!(target_arch = "aarch64") { "armv8-a" } else { "x86-64-v3" });
    }

    #[test]
    fn parse_smt_backend_marker_present() {
        let src = "// REQUIRES_SMT_BACKEND z3\n// EXPECT_COMPILE_ERROR x\nmodule m\n";
        assert_eq!(parse_smt_backend_requirement(src), Some("z3".into()));
    }

    #[test]
    fn parse_smt_backend_marker_case_insensitive() {
        let src = "// REQUIRES_SMT_BACKEND Trivial\nmodule m\n";
        assert_eq!(parse_smt_backend_requirement(src), Some("trivial".into()));
    }

    #[test]
    fn parse_smt_backend_marker_missing() {
        let src = "module m\nfn f() => 1\n";
        assert_eq!(parse_smt_backend_requirement(src), None);
    }

    #[test]
    fn parse_smt_backend_marker_only_first_30_lines() {
        let mut s = String::new();
        for _ in 0..40 { s.push_str("// padding\n"); }
        s.push_str("// REQUIRES_SMT_BACKEND z3\n");
        // 31-я строка и далее не учитываются.
        assert_eq!(parse_smt_backend_requirement(&s), None);
    }

    // Plan 72 P3-B: vtable dispatch for protocol-as-value.
    // Originally (P0) this fixture expected E7201; P3-B implements vtable codegen
    // so the same pattern now succeeds. Verifies codegen_to_c succeeds (no E7201).
    #[test]
    fn p0_erased_now_dispatches_via_vtable() {
        let nv_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent().unwrap()
            .join("nova_tests/plan72/p0_erased_method_call_neg.nv");
        if !nv_path.exists() {
            return;
        }
        let src = std::fs::read_to_string(&nv_path).expect("read p0 fixture");
        let repo = find_repo_root_from(&nv_path).expect("p0 fixture is in-tree");
        let stdlib_dir = crate::manifest::resolve_std_path(&repo);
        let result = codegen_to_c(
            &nv_path, &src, None, ast::ContractsMode::Checked, &repo, &stdlib_dir,
            &std::env::temp_dir(), true,
        );
        assert!(result.is_ok(), "P3-B vtable dispatch: codegen должен успешно скомпилировать, но: {:?}", result.err());
    }

    #[test]
    fn d134_generic_symbols_are_stable_across_imports() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let fixtures = repo.join("spec_tests/conformance/standalone/r2820_symbols");
        let stdlib = crate::manifest::resolve_std_path(repo);
        let scratch = std::env::temp_dir().join(format!("nova_d134_symbols_{}", std::process::id()));
        for case in ["forward", "reverse", "left_only"] {
            let path = fixtures.join(format!("{case}.nv"));
            let source = std::fs::read_to_string(&path).unwrap();
            let out = scratch.join(case);
            std::fs::create_dir_all(&out).unwrap();
            let (_, _, _, artifact) = codegen_to_c(
                &path, &source, None, ast::ContractsMode::Checked, repo, &stdlib, &out, true,
            ).unwrap_or_else(|error| panic!("{case}: {error}"));
            let c = generated_c_text(&artifact, &out);
            let symbols: std::collections::BTreeSet<_> = c.lines()
                .filter(|line| line.ends_with(" {"))
                .filter_map(|line| line.split_once('(')?.0.split_whitespace().last())
                .filter(|name| name.starts_with("nova_fn_13r2820_symbols"))
                .collect();
            let mut expected = std::collections::BTreeSet::from([
                "nova_fn_13r2820_symbols4left6render____nova_int",
                "nova_fn_13r2820_symbols4left6choose__ov0____nova_int",
                "nova_fn_13r2820_symbols4left6choose__ov0____nova_str",
                "nova_fn_13r2820_symbols4left6choose__ov1____nova_int",
                "nova_fn_13r2820_symbols4left6choose__ov1____nova_str",
            ]);
            if case != "left_only" {
                expected.extend([
                    "nova_fn_13r2820_symbols5right6render____nova_int",
                    "nova_fn_13r2820_symbols5right6choose____nova_int",
                ]);
            }
            assert_eq!(symbols, expected, "{case}");
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    fn claim_d355_test_root(path: PathBuf) -> std::io::Result<TempSubdir> {
        // Only a directory created by this call may be removed by the guard.
        std::fs::create_dir(&path)?;
        Ok(TempSubdir { path, keep: false })
    }

    #[test]
    fn d355_test_root_collision_preserves_existing_contents() {
        let root = claim_d355_test_root(
            std::env::temp_dir().join(format!("nova_d355_root_collision_{}", std::process::id())),
        ).unwrap();
        let occupied = root.path().join("occupied");
        std::fs::create_dir(&occupied).unwrap();
        let marker = occupied.join("marker");
        std::fs::write(&marker, b"existing contents").unwrap();

        // Dropping the result also catches an erroneous success that adopted
        // the existing directory and accepted responsibility for cleanup.
        let result = claim_d355_test_root(occupied);
        let error = result.as_ref().err().map(std::io::Error::kind);
        drop(result);
        assert_eq!(std::fs::read(&marker).unwrap(), b"existing contents");
        assert_eq!(error, Some(std::io::ErrorKind::AlreadyExists));
    }

    fn emit_d355_c(path: &Path, repo: &Path, stdlib: &Path, out: &Path) -> String {
        crate::testing::on_compiler_stack(|| {
            std::fs::create_dir_all(out).unwrap();
            let source = std::fs::read_to_string(path).unwrap();
            let (_, _, _, artifact) = codegen_to_c(
                path, &source, None, ast::ContractsMode::Checked, repo, stdlib, out, false,
            ).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            generated_c_text(&artifact, out)
        })
    }

    fn method_definitions<'c>(c: &'c str, methods: &[&str]) -> std::collections::BTreeSet<&'c str> {
        c.lines()
            .filter(|line| line.ends_with(" {"))
            .filter_map(|line| line.split_once('(')?.0.split_whitespace().last())
            .filter(|symbol| symbol.split_once("_method_").is_some_and(|(_, method)| {
                methods.contains(&method.split("__").next().unwrap_or(method))
            }))
            .collect()
    }

    #[test]
    fn d355_specialization_symbols_survive_source_edits() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let stdlib = repo.join("std/src");
        let fixtures = repo.join("spec_tests/conformance/standalone");
        let blankets = fixtures.join("d355_blanket_identity");
        let slice = std::fs::read_to_string(fixtures.join("p301_slice_overload_choice.nv")).unwrap();
        let body = slice.replace(
            "module standalone.p301_slice_overload_choice", "module identityprobe.main",
        ).replace("fn main() Io -> () {", "fn main() Io -> () {\n    println(left())\n    println(right())");
        let root = claim_d355_test_root(
            std::env::temp_dir().join(format!("nova_d355_source_edits_{}", std::process::id())),
        ).unwrap();

        let mut baseline = None;
        for (case, crlf, reversed, comments) in [
            ("lf", false, false, false),
            ("crlf", true, false, false),
            ("imports", false, true, false),
            ("comments", false, false, true),
        ] {
            let input = root.path().join(case);
            std::fs::create_dir(&input).unwrap();
            std::fs::write(input.join("nova.toml"), "[package]\nname = \"identityprobe\"\n").unwrap();
            let write_source = |name: &str, source: String| {
                let mut source = source.replace("\r\n", "\n");
                if comments {
                    source.insert_str(0, "// Shift declaration locations.\n\n");
                }
                if crlf {
                    source = source.replace('\n', "\r\n");
                }
                std::fs::write(input.join(name), source).unwrap();
            };
            for module in ["common.nv", "left.nv", "right.nv"] {
                write_source(module, std::fs::read_to_string(blankets.join(module)).unwrap());
            }
            let imports = if reversed {
                "import ./right.{right}\nimport ./left.{left}"
            } else {
                "import ./left.{left}\nimport ./right.{right}"
            };
            write_source("main.nv", body.replace(
                "module identityprobe.main", &format!("module identityprobe.main\n{imports}"),
            ));
            let c = emit_d355_c(&input.join("main.nv"), repo, &stdlib, &input.join("out"));
            let methods = ["render", "pick", "plain", "mark"];
            let names = method_definitions(&c, &methods);
            for method in methods {
                assert_eq!(
                    method_definitions(&c, &[method]).len(), 2,
                    "{case}: expected two definitions of {method}, got {names:?}",
                );
            }
            // Comparing the set alone would miss two symbols exchanged between callers.
            let calls = ["4left4left(void) {", "5right5right(void) {"].map(|definition| {
                let body = c_function_body(&c, definition);
                let name = body.lines().find_map(|line| {
                    let target = line.trim().strip_prefix("return ")?;
                    let (name, _) = target.split_once('(')?;
                    names.contains(name).then_some(name)
                }).expect("the caller uses its blanket specialization");
                name.to_owned()
            });
            assert_ne!(calls[0], calls[1], "{case}: both calls use the same declaration");
            let names = names.into_iter().map(str::to_owned).collect::<std::collections::BTreeSet<_>>();
            let result = (names, calls);
            assert_eq!(baseline.get_or_insert_with(|| result.clone()), &result, "{case}");
        }
    }

    #[test]
    fn d355_std_specialization_symbols_match_installed_sources() {
        fn copy_sources(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let destination = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy_sources(&entry.path(), &destination);
                } else {
                    std::fs::copy(entry.path(), destination).unwrap();
                }
            }
        }

        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let checkout = repo.join("std/src");
        let root = claim_d355_test_root(
            std::env::temp_dir().join(format!("nova_d355_std_layout_{}", std::process::id())),
        ).unwrap();
        // Install the source tree only, as in the standalone distribution.
        let installed = root.path().join("installed/stdlib");
        copy_sources(&checkout, &installed);
        let entry = root.path().join("main.nv");
        std::fs::write(&entry, r#"module identityprobe.main
fn main() Io {
    ro a = [1, 2].collect()
    ro b = "a,b".split(",").collect()
    println("${a.len()} ${b.len()}")
}
"#).unwrap();
        let checkout_c = emit_d355_c(&entry, repo, &checkout, &root.path().join("checkout"));
        let installed_c = emit_d355_c(&entry, repo, &installed, &root.path().join("installed-c"));
        let checkout_names = method_definitions(&checkout_c, &["collect"]);
        assert_eq!(checkout_names.len(), 3, "{checkout_names:?}");
        assert_eq!(checkout_names, method_definitions(&installed_c, &["collect"]));
    }

    // D488 (registry 221.1 №2178): the stack slot under the descriptor of
    // `str.bytes()` is lent ONLY against the declaration the call provably
    // goes to. Checked on the C itself -- a run can read a stale slot and
    // still print the right thing. The body of one function definition of
    // the generated C, by the name its definition line ends with. A definition
    // line starts with `static ` in a single unit and without it once the
    // splitter promoted it (multi-TU is on by default) — both are the body.
    fn c_function_body<'c>(c: &'c str, definition_ends_with: &str) -> &'c str {
        let mut starts = std::iter::once(0).chain(c.match_indices('\n').map(|(i, _)| i + 1));
        let start = starts
            .find(|&i| {
                let line = c[i..].split('\n').next().unwrap_or("");
                line.ends_with(definition_ends_with)
            })
            .unwrap_or_else(|| panic!("no definition ending with {definition_ends_with}"));
        let end = c[start..].find("\n}\n").expect("function end") + 3;
        &c[start..start + end]
    }

    #[test]
    fn mutex_guard_stack_slot_c() {
        // Codegen of a CU with the std library needs the stack the drivers give it.
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(mutex_guard_stack_slot_c_body)
            .expect("spawn")
            .join()
            .expect("the body does not panic");
    }

    /// The C of spec_tests/conformance/standalone/mutex_guard_stack_slot.nv:
    /// which lock writes its guard into a slot of the caller and which keeps
    /// the heap form (D488 rule 1 for the lock guard, registry 221.1 TBD).
    fn mutex_guard_stack_slot_c_body() {
        let nv_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent().unwrap()
            .join("spec_tests/conformance/standalone/mutex_guard_stack_slot.nv");
        if !nv_path.exists() {
            return;
        }
        let src = std::fs::read_to_string(&nv_path).expect("read the guard fixture");
        let repo = find_repo_root_from(&nv_path).expect("the guard fixture is in-tree");
        let stdlib_dir = crate::manifest::resolve_std_path(&repo);
        let out_dir = std::env::temp_dir().join(format!("nova_guard_slot_c_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&out_dir);
        let result = codegen_to_c(
            &nv_path, &src, None, ast::ContractsMode::Checked, &repo, &stdlib_dir, &out_dir, true,
        );
        let text = result.as_ref().expect("the fixture compiles");
        let c = generated_c_text(&text.3, &out_dir);
        let _ = std::fs::remove_dir_all(&out_dir);
        let lent = |body: &str| body.contains("Nova_Mutex_method_lock__sret(");
        let heap = |body: &str| body.contains("= Nova_Mutex_method_lock(");
        let slot_declared =
            |body: &str| body.contains("Nova_MutexGuard _nv_tmp_") && body.contains("= {0};");

        // The positions: the guard is written into a slot of its own frame.
        for position in [
            "9pos_plain(Nova_Mutex* m) {",
            "9pos_defer(Nova_Mutex* m) {",
            "9pos_block(Nova_Mutex* m) {",
            "8pos_loop(Nova_Mutex* m) {",
            "9pos_early(Nova_Mutex* m) {",
            "7pos_try(Nova_Mutex* m, NovaRes_nova_unit_nova_int* r) {",
        ] {
            let body = c_function_body(&c, position);
            assert!(lent(body), "{position}: the lock did not take the stack slot:\n{body}");
            assert!(slot_declared(body), "{position}: the slot is not declared in the frame:\n{body}");
            assert!(!heap(body), "{position}: the heap form of the lock is not expected:\n{body}");
        }
        // The guard is bound to the slot, not to a record of the heap.
        assert!(
            c_function_body(&c, "9pos_plain(Nova_Mutex* m) {").contains("_sret(m, (&_nv_tmp_"),
            "the slot is passed by address:\n{}",
            c_function_body(&c, "9pos_plain(Nova_Mutex* m) {")
        );
        // The controls: the guard leaves its frame -- the heap form.
        for control in [
            "12ret_returned(Nova_Mutex* m) {",
            "19ret_returned_nested(Nova_Mutex* m) {",
            "12ret_guard_id(Nova_Mutex* m) {",
            "11ret_generic(Nova_Mutex* m) {",
            "18ret_generic_method(Nova_Mutex* m) {",
            "17ret_generic_twice(Nova_Mutex* m) {",
            "16ret_match_return(Nova_Mutex* m, nova_bool c) {",
            "13ret_cond_move(Nova_Mutex* m, nova_bool c) {",
            "15ret_loop_return(Nova_Mutex* m) {",
        ] {
            let body = c_function_body(&c, control);
            assert!(!lent(body), "{control}: an escaping guard took a stack slot:\n{body}");
            assert!(heap(body), "{control}: the heap form of the lock is expected:\n{body}");
        }
        // Two guards of one frame: the one that stays gets the slot, the one
        // that is returned keeps the heap.
        let two = c_function_body(&c, "14ret_two_guards(Nova_Mutex* m, Nova_Mutex* n) {");
        assert!(lent(two) && heap(two), "ret_two_guards: one slot and one heap guard are expected:\n{two}");
        let first_slot = two.find("Nova_Mutex_method_lock__sret(").expect("the lent lock");
        let first_heap = two.find("= Nova_Mutex_method_lock(").expect("the heap lock");
        assert!(first_heap < first_slot, "the returned guard is bound first and must be the heap one:\n{two}");
    }

    #[test]
    fn d488_sret_no_argument_c() {
        // Codegen of a CU with the std library needs the stack the drivers give it.
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(d488_sret_no_argument_c_body)
            .expect("spawn")
            .join()
            .expect("the body does not panic");
    }

    /// The C of spec_tests/conformance/standalone/d488_sret_no_argument.nv:
    /// a producer without arguments called through its `__sret` variant from
    /// a direct and from a named argument gives `f__sret(dest)`, never
    /// `f__sret(, dest)` (registry 221.1 TBD).
    fn d488_sret_no_argument_c_body() {
        let nv_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent().unwrap()
            .join("spec_tests/conformance/standalone/d488_sret_no_argument.nv");
        if !nv_path.exists() {
            return;
        }
        let src = std::fs::read_to_string(&nv_path).expect("read the fixture");
        let repo = find_repo_root_from(&nv_path).expect("the fixture is in-tree");
        let stdlib_dir = crate::manifest::resolve_std_path(&repo);
        let out_dir = std::env::temp_dir().join(format!("nova_sret_no_arg_c_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&out_dir);
        let result = codegen_to_c(
            &nv_path, &src, None, ast::ContractsMode::Checked, &repo, &stdlib_dir, &out_dir, true,
        );
        let text = result.as_ref().expect("the fixture compiles");
        let c = generated_c_text(&text.3, &out_dir);
        let _ = std::fs::remove_dir_all(&out_dir);
        let main = c_function_body(&c, "nova_unit nova_fn_main_impl(void) {");
        // The producer takes no argument: the argument rewrite lends it a slot,
        // and the call text has no leading comma anywhere in the unit.
        assert!(
            main.contains("z_make__sret((&") && main.contains("__nova_arg_src1 = nova_fn_10standalone21d488_sret_no_argument6z_make__sret((&"),
            "the named argument lends a slot:\n{main}"
        );
        assert!(
            !c.contains("__sret(,"),
            "a call to a producer without arguments was printed with a leading comma:\n{}",
            c.lines().filter(|l| l.contains("__sret(,")).collect::<Vec<_>>().join("\n")
        );
        // The variant itself exists, with the buffer as its only parameter.
        let variant = c_function_body(&c, "6z_make__sret(Nova_ZRec* _out) {");
        assert!(
            variant.contains("Nova_ZRec* ") && variant.contains("= _out;"),
            "the variant builds the record in the caller's buffer:\n{variant}"
        );
    }

    #[test]
    fn d488_stack_descriptor_c() {
        // Codegen of a CU with the std library needs the stack the drivers give it.
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(d488_stack_descriptor_c_body)
            .expect("spawn")
            .join()
            .expect("the body does not panic");
    }

    fn d488_stack_descriptor_c_body() {
        let nv_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent().unwrap()
            .join("spec_tests/conformance/standalone/d488_str_bytes_stack_descriptor.nv");
        if !nv_path.exists() {
            return;
        }
        let src = std::fs::read_to_string(&nv_path).expect("read the D488 fixture");
        let repo = find_repo_root_from(&nv_path).expect("the D488 fixture is in-tree");
        let stdlib_dir = crate::manifest::resolve_std_path(&repo);
        let out_dir = std::env::temp_dir().join(format!("nova_d488_c_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&out_dir);
        let result = codegen_to_c(
            &nv_path, &src, None, ast::ContractsMode::Checked, &repo, &stdlib_dir, &out_dir, true,
        );
        let text = result.as_ref().expect("the fixture compiles");
        let c = generated_c_text(&text.3, &out_dir);
        let _ = std::fs::remove_dir_all(&out_dir);
        let lent = |body: &str| body.contains("Nova_str_method_bytes__sret(s, (&");
        let heap = |body: &str| body.contains("Nova_str_method_bytes(s)");

        // A callable VALUE is not a declaration: no slot, the heap form.
        for control in [
            "17d488_frame_shadow(Nova_D488Box* box, nova_str s) {",
            "16d488_frame_param(Nova_D488Box* box, nova_str s, void* sink) {",
            "16d488_frame_bound(Nova_D488Box* box, nova_str s, void* sink) {",
        ] {
            let body = c_function_body(&c, control);
            assert!(!lent(body), "{control}: a call to a callable value lent a stack slot:\n{body}");
            assert!(heap(body), "{control}: the heap form of the view is expected:\n{body}");
        }
        // A declaration that keeps its parameter: no slot, the heap form.
        for control in [
            "17d488_frame_retain(Nova_D488Box* box, nova_str s) {",
            "16d488_frame_store(Nova_D488Box* box, nova_str s) {",
            // By name: the lowering's binding is not seen, so it gets no slot.
            "17d488_frame_byname(Nova_D488Box* box, nova_str s) {",
        ] {
            let body = c_function_body(&c, control);
            assert!(!lent(body), "{control}: a keeping callee got a stack slot:\n{body}");
            assert!(heap(body), "{control}: the heap form of the view is expected:\n{body}");
        }
        // Transitive: `d488_relay` hands the view to a method that keeps it.
        let relay = c_function_body(&c, "10d488_relay(Nova_D488Box* box, Nova_Vec____nova_byte* b) {");
        assert!(relay.contains("Nova_D488Box_method_keep(box, b)"), "d488_relay hands its parameter on:\n{relay}");
        let frame_relay = c_function_body(&c, "16d488_frame_relay(Nova_D488Box* box, nova_str s) {");
        assert!(!lent(frame_relay), "d488_frame_relay: a keeping relay got a stack slot:\n{frame_relay}");
        assert!(heap(frame_relay), "d488_frame_relay: the heap form of the view is expected:\n{frame_relay}");

        // A slice is built by the same mechanism: `@push` stores it, so the
        // descriptor of `data[1..4]` is not lent. (A synthesised node carrying
        // the span of its own argument once lent the slot to itself.)
        let slice = c_function_body(&c, "d488_frame_slice(nova_str s) {");
        assert!(slice.contains("method_push(out, Vec____nova_byte_method_index__NovaValue_Range("), "d488_frame_slice pushes the slice:\n{slice}");
        assert!(!slice.contains("_sret("), "d488_frame_slice: a slice stored by `@push` got a stack slot:\n{slice}");

        // The positions: the slot is lent.
        let main = c_function_body(&c, "nova_unit nova_fn_main_impl(void) {");
        // Every call that writes a view of `s` into a slot of `main`.
        let slots = main.matches("__sret(s, (&").count();
        assert_eq!(
            slots,
            13,
            "the direct argument, the `ro` binding, the free function, the generic callee, the `once` call, the three returned views bound in `main`, the returned view that is a direct argument, the two appends of `twice` and the two of the `chain` -- each lends one slot:\n{main}"
        );
        // A string literal receiver: the view of `_nova_strlit_*` is lent too.
        assert_eq!(
            main.matches("Nova_str_method_bytes__sret(_nova_strlit_").count(),
            1,
            "the literal receiver's view is lent a slot:\n{main}"
        );
        assert!(main.contains("Nova_Vec____nova_byte _nv_tmp_") && main.contains("= {0};"), "the slots are declared in the caller's frame:\n{main}");
        // A named argument: the lowering's own statement is rewritten -- the
        // one evaluation of the argument writes into a slot declared with it,
        // inside the lowering's block; the binding and the call are untouched.
        // The C call itself, not a source comment that spells the Nova call.
        let named = main
            .find("10d488_named(__nova_bind_first, __nova_bind_view)")
            .expect("the named call is in main");
        let lowered = &main[..named];
        // The lowering's block opens on its own line; a `{` inside a comment is no block.
        let lowered = lowered.rfind("\n        {\n").map(|b| &lowered[b..]).unwrap_or(lowered);
        assert!(
            lowered.contains("Nova_Vec____nova_byte _nv_tmp_") && lowered.contains("= {0};"),
            "the slot of a named argument is declared in the lowering's block:\n{lowered}"
        );
        assert!(
            lowered.contains("__nova_arg_src1 = Nova_str_method_bytes__sret("),
            "a named argument's one evaluation writes into the slot:\n{lowered}"
        );
        assert!(
            lowered.contains("__nova_bind_view = __nova_arg_src1;") && lowered.matches("__nova_arg_src1").count() == 2,
            "the lowering's binding reads the temporary exactly once:\n{lowered}"
        );
        assert!(
            main.matches("__nova_arg_src1 = Nova_str_method_bytes__sret(").count() == 2,
            "both named calls (plain and with a side effect) lend a slot:\n{main}"
        );
        // A view RETURNED by a function: the producer writes into the caller's
        // buffer. Four spellings of the tail, each variant forwards `_out`.
        for (variant, forwards) in [
            ("15d488_ret_coerce__sret(nova_str s, Nova_Vec____nova_byte* _out) {", "Nova_str_method_bytes__sret(s, _out)"),
            ("14d488_ret_bytes__sret(nova_str s, Nova_Vec____nova_byte* _out) {", "Nova_str_method_bytes__sret(s, _out)"),
            ("13d488_ret_stmt__sret(nova_str s, Nova_Vec____nova_byte* _out) {", "Nova_str_method_bytes__sret(s, _out)"),
            ("14d488_ret_chain__sret(nova_str s, Nova_Vec____nova_byte* _out) {", "14d488_ret_bytes__sret(s, _out)"),
        ] {
            let body = c_function_body(&c, variant);
            assert!(body.contains(forwards), "{variant} does not forward the caller's buffer:\n{body}");
        }
        // The producer that returns a heap pointer keeps its plain form.
        let plain = c_function_body(&c, "14d488_ret_bytes(nova_str s) {");
        assert!(plain.contains("return Nova_str_method_bytes(s);"), "the plain form allocates:\n{plain}");
        assert!(main.contains("14d488_ret_chain__sret(s, (&"), "the returned view as a direct argument is lent:\n{main}");
        // The same result stored after the producer's frame: the heap form.
        for control in [
            "19d488_frame_keptcall(Nova_D488Box* box, nova_str s) {",
            "19d488_frame_keptpush(Nova_D488Box* box, nova_str s) {",
        ] {
            let body = c_function_body(&c, control);
            assert!(body.contains("14d488_ret_bytes(s)"), "{control}: the heap form of the producer is expected:\n{body}");
            assert!(!body.contains("__sret("), "{control}: a stored result got a stack slot:\n{body}");
        }
        // The variant itself writes into the caller's buffer and forwards it.
        let variant = c_function_body(&c, "Nova_str_method_bytes__sret(nova_str nova_self, Nova_Vec____nova_byte* _out) {");
        assert!(variant.contains("_out);"), "the variant forwards the caller's buffer:\n{variant}");
    }

    // ---- Plan 221.1 №158: honest merged-CU RUN-FAIL attribution ----

    #[test]
    fn demangle_nova_fn_splits_module_and_short_name() {
        let (segs, name) = demangle_nova_fn(
            "nova_fn_10spec_tests11conformance11ok_declared",
        ).expect("should demangle");
        assert_eq!(segs, vec!["spec_tests".to_string(), "conformance".to_string()]);
        assert_eq!(name, "ok_declared");
    }

    #[test]
    fn demangle_nova_fn_rejects_synthetic_names() {
        // `nova_fn_main_impl` / test wrappers / dispatch shims are NOT this
        // scheme (no length-prefix after `nova_fn_`) — must return None so
        // callers skip to the next stack frame instead of misparsing.
        assert!(demangle_nova_fn("nova_fn_main_impl").is_none());
        assert!(demangle_nova_fn("Nova_Log1_info").is_none());
        assert!(demangle_nova_fn("nova_test_d62__131__0").is_none());
    }

    #[test]
    fn attribute_merged_cu_crash_finds_real_culprit_from_captured_segv_trace() {
        // Real `NOVA_DIAG_SEGV=1` stderr captured 2026-07-30 off the ACTUAL
        // pre-fix `d62_raw_effect_op_pos.nv` crash (`Nova_Log1_info`
        // deref'ing a NULL `_nova_handler_Log1`) — see registry №158. Before
        // this fix, `walk_nv_filtered_ex`'s folder-module collapse blamed
        // whichever peer sorted first alphabetically (`a_q3_...`), never the
        // real file. This asserts the NEW attribution correctly reads the
        // KEYSTONE frame (`nova_fn_10spec_tests11conformance11ok_declared`)
        // and maps it back to `d62_raw_effect_op_pos.nv` — the ONLY peer that
        // actually declares `fn ok_declared`.
        let stderr = r#"
=== [SEGV-DIAG] EXCEPTION_ACCESS_VIOLATION ===
=== Stack trace (frame[1] = caller of crash site = KEYSTONE) ===
  #00 00007FF6269C55CB  d62_raw_effect_op_pos!Nova_Log1_info+0x2B  (d62_raw_effect_op_pos.c:1281)
  #01 00007FF6269C5323  d62_raw_effect_op_pos!nova_fn_10spec_tests11conformance11ok_declared+0x33  (d62_raw_effect_op_pos.c:9256)
  #02 00007FF6269C4AD6  d62_raw_effect_op_pos!nova_test_d62__131__exported_fn_______________________raw_op_________0+0x26  (d62_raw_effect_op_pos.c:9433)
  #03 00007FF6269C4276  d62_raw_effect_op_pos!nova_test_chunk_0+0x186  (d62_raw_effect_op_pos.c:10265)
  #04 00007FF6269C3E3B  d62_raw_effect_op_pos!nova_fn_main_impl+0x3B  (d62_raw_effect_op_pos.c:10361)
=== [SEGV-DIAG END] ===
"#;
        let root = std::env::temp_dir().join(format!("nova_p221_attr_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp root");
        let a_q3 = root.join("a_q3_println_debug_record.nv");
        let d61 = root.join("d61_effect_handler_direct_call.nv");
        let d62 = root.join("d62_raw_effect_op_pos.nv");
        std::fs::write(&a_q3, "module spec_tests.conformance\nfn unrelated_a() -> int { 1 }\n").unwrap();
        std::fs::write(&d61, "module spec_tests.conformance\nfn unrelated_d61() -> int { 2 }\n").unwrap();
        std::fs::write(
            &d62,
            "module spec_tests.conformance\nexport fn ok_declared(s str) -> int { 1 }\n",
        ).unwrap();
        let peers = vec![a_q3.clone(), d61.clone(), d62.clone()];
        let culprit = attribute_merged_cu_crash(stderr, &peers);
        assert_eq!(culprit, Some(d62), "must name the REAL culprit, not the alphabetically-first peer (a_q3)");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn attribute_merged_cu_crash_honestly_refuses_to_guess() {
        // No SEGV-DIAG block at all (e.g. a stack-overflow/abort that never
        // reaches the VEH) — must return `None`, never fall back to naming
        // some file as if it were determined.
        assert_eq!(attribute_merged_cu_crash("no diag here", &[]), None);
        // A keystone frame whose short name matches MULTIPLE peers is
        // ambiguous — must also refuse (`None`), not pick the first one.
        let stderr = "  #01 0000000000000000  x!nova_fn_5mymod6shared+0x1  (x.c:1)\n";
        let root = std::env::temp_dir().join(format!("nova_p221_attr_ambig_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp root");
        let f1 = root.join("f1.nv");
        let f2 = root.join("f2.nv");
        std::fs::write(&f1, "fn shared() -> int { 1 }\n").unwrap();
        std::fs::write(&f2, "fn shared() -> int { 2 }\n").unwrap();
        assert_eq!(attribute_merged_cu_crash(stderr, &[f1, f2]), None);
        let _ = std::fs::remove_dir_all(&root);
    }

}

// Plan 156: slow-test-lane discovery (`*_slow.nv`).
#[cfg(test)]
mod plan156_slow_lane_tests {
    use super::{is_slow_file_stem, walk_nv_filtered, SlowLane};
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    /// Collect the bare file names (basename, with extension) discovered by a
    /// walk — robust to path separators across platforms.
    fn names(files: &[PathBuf]) -> BTreeSet<String> {
        files
            .iter()
            .map(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .expect("utf-8 file name")
                    .to_string()
            })
            .collect()
    }

    fn write(path: &Path, body: &str) {
        std::fs::write(path, body).expect("write fixture file");
    }

    #[test]
    fn is_slow_file_stem_classification() {
        assert!(is_slow_file_stem("big_slow"), "_slow stem must be slow");
        assert!(
            !is_slow_file_stem("notslow"),
            "ends with 'slow' but not '_slow' -> NOT slow"
        );
        assert!(!is_slow_file_stem("a"), "plain stem must not be slow");
    }

    #[test]
    fn walk_nv_filtered_slow_lanes() {
        // Unique, deterministic temp dir (process id, no timestamps/random).
        let root = std::env::temp_dir().join(format!("nova_p156_slowlane_{}", std::process::id()));
        // Idempotency: start from a clean slate.
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp root");
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).expect("create temp sub");

        // Distinct `module X` per file (or none) so folder-module detection
        // does NOT group them into a single non-standalone unit.
        write(&root.join("a.nv"), "module a_mod\n");
        write(&root.join("big_slow.nv"), "module big_slow_mod\n");
        // Edge: ends with "slow" but NOT "_slow" -> treated as NORMAL.
        write(&root.join("notslow.nv"), "module notslow_mod\n");
        write(&sub.join("nested_slow.nv"), "module nested_slow_mod\n");
        write(&sub.join("plain.nv"), "module plain_mod\n");

        // Exclude: skip *_slow.nv at every level.
        let mut excl = Vec::new();
        walk_nv_filtered(&root, &mut excl, SlowLane::Exclude).expect("walk exclude");
        let excl = names(&excl);
        assert!(excl.contains("a.nv"), "Exclude must keep a.nv: {:?}", excl);
        assert!(
            excl.contains("notslow.nv"),
            "Exclude must keep notslow.nv (edge): {:?}",
            excl
        );
        assert!(
            excl.contains("plain.nv"),
            "Exclude must keep sub/plain.nv: {:?}",
            excl
        );
        assert!(
            !excl.contains("big_slow.nv"),
            "Exclude must drop big_slow.nv: {:?}",
            excl
        );
        assert!(
            !excl.contains("nested_slow.nv"),
            "Exclude must drop sub/nested_slow.nv: {:?}",
            excl
        );

        // Include: everything.
        let mut incl = Vec::new();
        walk_nv_filtered(&root, &mut incl, SlowLane::Include).expect("walk include");
        let incl = names(&incl);
        for f in ["a.nv", "big_slow.nv", "notslow.nv", "nested_slow.nv", "plain.nv"] {
            assert!(incl.contains(f), "Include must contain {}: {:?}", f, incl);
        }

        // Only: ONLY *_slow.nv.
        let mut only = Vec::new();
        walk_nv_filtered(&root, &mut only, SlowLane::Only).expect("walk only");
        let only = names(&only);
        let expected: BTreeSet<String> =
            ["big_slow.nv", "nested_slow.nv"].iter().map(|s| s.to_string()).collect();
        assert_eq!(only, expected, "Only must contain exactly the *_slow.nv files");

        // Cleanup.
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn walk_nv_selected_type_filter() {
        use super::{walk_nv_selected, TestSelection, TestType};
        use std::fs;
        let root = std::env::temp_dir().join(format!("nova_p169_sel_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp root");
        // positive
        fs::write(root.join("pos.nv"), "fn main() {}").unwrap();
        // compile-error
        fs::write(root.join("ce.nv"), "// EXPECT_COMPILE_ERROR\nfn main() {}").unwrap();
        // panic
        fs::write(root.join("pan.nv"), "// EXPECT_RUNTIME_PANIC\nfn main() {}").unwrap();
        // timeout
        fs::write(root.join("to.nv"), "// EXPECT_TIMEOUT\nfn main() {}").unwrap();
        // exit
        fs::write(root.join("ex.nv"), "// EXPECT_EXIT\nfn main() {}").unwrap();
        // slow positive
        fs::write(root.join("slow_pos_slow.nv"), "fn main() {}").unwrap();

        // default: only Positive, no slow
        let sel = TestSelection::default();
        let mut out = vec![];
        walk_nv_selected(&root, &mut out, &sel).unwrap();
        assert_eq!(out.len(), 1);
        assert!(out[0].ends_with("pos.nv"));

        // compile-error only
        let sel_ce = TestSelection { types: [TestType::CompileError].into(), include_slow: false };
        let mut out2 = vec![];
        walk_nv_selected(&root, &mut out2, &sel_ce).unwrap();
        assert_eq!(out2.len(), 1);
        assert!(out2[0].ends_with("ce.nv"));

        // panic + positive
        let sel_pp = TestSelection { types: [TestType::Positive, TestType::Panic].into(), include_slow: false };
        let mut out3 = vec![];
        walk_nv_selected(&root, &mut out3, &sel_pp).unwrap();
        assert_eq!(out3.len(), 2);

        // full
        let sel_full = TestSelection::full();
        let mut out4 = vec![];
        walk_nv_selected(&root, &mut out4, &sel_full).unwrap();
        assert_eq!(out4.len(), 6); // all 6 files
        let _ = std::fs::remove_dir_all(&root);
    }

    /// [M-trap-tests-silent-skip-default-lane]: `walk_nv_selected` silently
    /// dropped every non-Positive/non-included-slow file — `nova test
    /// std/src/time/rt` (3 legit EXPECT_RUNTIME_PANIC trap tests, no
    /// positives) reported a bare "PASS: 0  FAIL: 0" with zero trace of why.
    /// `walk_nv_selected_ex` must report EVERY excluded file tagged with the
    /// right `LaneExclusion`, so `run_all` can turn each into a visible SKIP
    /// row (`SKIP <path> # <lane> lane — requires <hint>`).
    #[test]
    fn walk_nv_selected_ex_reports_excluded_lanes() {
        use super::{walk_nv_selected_ex, LaneExclusion, TestSelection, TestType};
        use std::fs;
        let root = std::env::temp_dir().join(format!("nova_p_trap_excl_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp root");
        fs::write(root.join("pos.nv"), "fn main() {}").unwrap();
        fs::write(root.join("ce.nv"), "// EXPECT_COMPILE_ERROR\nfn main() {}").unwrap();
        fs::write(root.join("pan.nv"), "// EXPECT_RUNTIME_PANIC\nfn main() {}").unwrap();
        fs::write(root.join("to.nv"), "// EXPECT_TIMEOUT\nfn main() {}").unwrap();
        fs::write(root.join("ex.nv"), "// EXPECT_EXIT\nfn main() {}").unwrap();
        fs::write(root.join("big_slow.nv"), "fn main() {}").unwrap();

        // Default selection (Positive-only, no slow) — a dir like
        // std/src/time/rt (only EXPECT_RUNTIME_PANIC files) must NOT look
        // like an empty/typo'd directory: every non-positive file shows up
        // in `excluded`, none silently vanish.
        let sel = TestSelection::default();
        let mut out = vec![];
        let mut excluded = vec![];
        walk_nv_selected_ex(&root, &mut out, &mut excluded, &sel).unwrap();
        assert_eq!(out.len(), 1, "only pos.nv selected: {:?}", out);
        assert!(out[0].ends_with("pos.nv"));
        assert_eq!(excluded.len(), 5, "5 files excluded, none silently dropped: {:?}", excluded);

        let find = |suffix: &str| -> LaneExclusion {
            excluded.iter().find(|(p, _)| p.ends_with(suffix))
                .unwrap_or_else(|| panic!("{} missing from excluded: {:?}", suffix, excluded))
                .1
        };
        assert_eq!(find("ce.nv"), LaneExclusion::Type(TestType::CompileError));
        assert_eq!(find("pan.nv"), LaneExclusion::Type(TestType::Panic));
        assert_eq!(find("to.nv"), LaneExclusion::Type(TestType::Timeout));
        assert_eq!(find("ex.nv"), LaneExclusion::Type(TestType::Exit));
        assert_eq!(find("big_slow.nv"), LaneExclusion::Slow);

        // Lane-name/hint text is exactly what the SKIP row prints
        // (SkipReason::LaneExcluded's description: "<lane> lane — requires <hint>").
        assert_eq!(LaneExclusion::Type(TestType::Panic).lane_name(), "runtime-panic");
        assert_eq!(LaneExclusion::Type(TestType::Panic).hint(), "--full");
        assert_eq!(LaneExclusion::Slow.lane_name(), "slow");
        assert_eq!(LaneExclusion::Slow.hint(), "--slow");

        // --full selects everything — nothing left excluded.
        let sel_full = TestSelection::full();
        let mut out_full = vec![];
        let mut excluded_full = vec![];
        walk_nv_selected_ex(&root, &mut out_full, &mut excluded_full, &sel_full).unwrap();
        assert_eq!(out_full.len(), 6);
        assert!(excluded_full.is_empty(), "full selection must exclude nothing: {:?}", excluded_full);

        let _ = std::fs::remove_dir_all(&root);
    }

    /// №453(а): a confirmed folder-module (2+ peers declaring the same
    /// `module X`) with NO local `test "..."` block must show up as a
    /// visible SKIP row, not vanish. Before the `else` branch was added to
    /// `walk_nv_selected_ex`'s `is_folder_module` check, this directory
    /// produced zero entries in both `out` and `excluded` — indistinguishable
    /// from an empty/typo'd path (measured fallout: 31 real directories).
    #[test]
    fn walk_nv_selected_ex_reports_testless_folder_module() {
        use super::{walk_nv_selected_ex, LaneExclusion, TestSelection};
        use std::fs;
        let root = std::env::temp_dir().join(format!("nova_p453_notest_fm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp root");
        // Two co-equal peers declaring the SAME module, neither with a
        // `test "..."` block — a real folder-module, just untested.
        fs::write(root.join("a.nv"), "module notest_mod\n\npub fn helper() -> int {\n    return 1\n}\n").unwrap();
        fs::write(root.join("b.nv"), "module notest_mod\n\npub fn helper2() -> int {\n    return 2\n}\n").unwrap();

        let sel = TestSelection::default();
        let mut out = vec![];
        let mut excluded = vec![];
        walk_nv_selected_ex(&root, &mut out, &mut excluded, &sel).unwrap();
        assert!(out.is_empty(), "nothing runnable in a testless folder-module: {:?}", out);
        assert_eq!(excluded.len(), 1, "the folder-module must show up ONCE in excluded, not vanish: {:?}", excluded);
        let (path, reason) = &excluded[0];
        assert!(path.ends_with("a.nv"), "reports the alphabetically-first peer: {:?}", path);
        assert_eq!(*reason, LaneExclusion::NoLocalTests);
        assert_eq!(reason.lane_name(), "no-tests");
        assert_eq!(reason.hint(), "a local `test \"...\"` block (nothing to run standalone)");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// The exact SKIP detail string a user sees for a runtime-panic trap
    /// test excluded from the default lane (the owner-reported symptom:
    /// `std/src/time/rt/*_trap_test.nv` PASS 0 FAIL 0, no SKIP visible).
    #[test]
    fn lane_excluded_skip_reason_description() {
        use super::{LaneExclusion, SkipReason, TestType};
        let reason = SkipReason::LaneExcluded {
            lane: LaneExclusion::Type(TestType::Panic).lane_name(),
            hint: LaneExclusion::Type(TestType::Panic).hint(),
        };
        assert_eq!(reason.description(), "runtime-panic lane — requires --full");
    }

    #[test]
    fn detect_test_type_markers() {
        use super::{detect_test_type, TestType};
        use std::fs;
        let root = std::env::temp_dir().join(format!("nova_p169_det_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp root");
        let pos = root.join("pos.nv");
        fs::write(&pos, "fn main() {}").unwrap();
        assert_eq!(detect_test_type(&pos), TestType::Positive);
        let ce = root.join("ce.nv");
        fs::write(&ce, "// EXPECT_COMPILE_ERROR\nfn main() {}").unwrap();
        assert_eq!(detect_test_type(&ce), TestType::CompileError);
        let pan = root.join("pan.nv");
        fs::write(&pan, "// EXPECT_RUNTIME_PANIC\nfn main() {}").unwrap();
        assert_eq!(detect_test_type(&pan), TestType::Panic);
        // №1494: a marker NAMED in prose does not choose the lane -- the shape of
        // std/src/time/overflow_safe_test.nv line 8, and a non-comment mention.
        let prose = root.join("prose.nv");
        fs::write(&prose, "// Trap behaviour lives in std/time/rt/ (EXPECT_RUNTIME_PANIC).\n// No EXPECT_COMPILE_ERROR here either.\nfn main() {}").unwrap();
        assert_eq!(detect_test_type(&prose), TestType::Positive);
        let code = root.join("code.nv");
        fs::write(&code, "fn main() { println(\"EXPECT_RUNTIME_PANIC\") }").unwrap();
        assert_eq!(detect_test_type(&code), TestType::Positive);
        // ...while an indented marker LINE still does (the parse_expect reading).
        let ind = root.join("ind.nv");
        fs::write(&ind, "   //   EXPECT_RUNTIME_PANIC boom\nfn main() {}").unwrap();
        assert_eq!(detect_test_type(&ind), TestType::Panic);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn marker_body_one_reading() {
        // №1494: every header directive is read through `marker_body`, so the
        // readers that used to demand exactly `// ` now agree with the lane door
        // and with `parse_expect` -- and none of them answers to a mention.
        use super::{marker_body, parse_alloc_constraint, parse_smt_backend_requirement,
                    parse_timeout_ms, AllocConstraint, GcKindTag};
        use std::time::Duration;
        assert_eq!(marker_body("  //   EXPECT_STDOUT x"), Some("EXPECT_STDOUT x"));
        assert_eq!(marker_body("x = 1 // EXPECT_STDOUT x"), None);
        assert_eq!(parse_timeout_ms("// EXPECT_TIMEOUT_MS 50"), Some(Duration::from_millis(50)));
        assert_eq!(parse_timeout_ms("//EXPECT_TIMEOUT_MS 50"), Some(Duration::from_millis(50)));
        assert_eq!(parse_timeout_ms("    //  EXPECT_TIMEOUT_MS 50"), Some(Duration::from_millis(50)));
        assert_eq!(parse_timeout_ms("// see EXPECT_TIMEOUT_MS 50"), None);
        assert_eq!(parse_smt_backend_requirement("//  REQUIRES_SMT_BACKEND Z3"), Some("z3".to_string()));
        assert_eq!(parse_smt_backend_requirement("// needs REQUIRES_SMT_BACKEND z3"), None);
        assert!(matches!(parse_alloc_constraint("//ALLOC_REQUIRES boehm"), AllocConstraint::Requires(GcKindTag::Boehm)));
        assert!(matches!(parse_alloc_constraint("//   ALLOC_EXCLUDES malloc"), AllocConstraint::Excludes(GcKindTag::Malloc)));
        assert!(matches!(parse_alloc_constraint("// not ALLOC_REQUIRES boehm"), AllocConstraint::None));
    }
}

/// The whole generated C of a `codegen_to_c` result, whatever its shape: the
/// single `.c` the runner wrote, or `_common.h` followed by the parts. Tests
/// that judge the TEXT of generated code read this — with multi-TU on by
/// default a CU over the threshold is split and no single file is written.
#[cfg(test)]
fn generated_c_text(
    artifact: &CodegenArtifact,
    out_dir: &Path,
) -> String {
    match artifact {
        CodegenArtifact::Single => {
            let c_path = std::fs::read_dir(out_dir)
                .expect("the output directory")
                .map(|e| e.expect("an entry").path())
                .find(|p| p.extension().map_or(false, |e| e == "c"))
                .expect("the generated C");
            std::fs::read_to_string(&c_path).expect("read the generated C")
        }
        CodegenArtifact::Split { common_h, parts } => {
            let mut text = common_h.clone();
            for part in parts {
                text.push_str(part);
            }
            text
        }
    }
}

/// The multi-TU decision door. The decision is a pure function of (toolchain
/// capable?, `NOVA_MULTI_TU` text) so these tests read no environment
/// variable (one process, one environment).
#[cfg(test)]
mod multi_tu_decision_tests {
    use super::{multi_tu_capable, Toolchain};
    use crate::codegen::multi_tu_requested;

    fn msvc() -> Toolchain {
        Toolchain::Msvc { env: vec![], vcvars: None }
    }

    fn clang() -> Toolchain {
        Toolchain::Clang { clang: "clang".into(), env: vec![], vcvars: None }
    }

    #[test]
    fn on_by_default_and_zero_opts_out() {
        assert!(multi_tu_requested(true, None), "unset: ON (0.1.14 default)");
        for on in ["1", "true", "yes"] {
            assert!(multi_tu_requested(true, Some(on)), "{on:?}: only 0/false/off opts out");
        }
        for off in ["0", "false", "off", "", " 0 ", "OFF"] {
            assert!(!multi_tu_requested(true, Some(off)), "{off:?} must opt out");
        }
    }

    #[test]
    fn incapable_toolchain_stays_single_tu_whatever_the_flag_says() {
        // MSVC has no arm in `compile_translation_units`; the split is an
        // optimisation, so it yields instead of failing the build.
        assert!(!multi_tu_requested(false, None));
        assert!(!multi_tu_requested(false, Some("1")));
        assert!(!multi_tu_requested(false, Some("0")));
    }

    #[test]
    fn only_msvc_is_incapable() {
        assert!(!multi_tu_capable(&msvc()));
        assert!(multi_tu_capable(&clang()));
    }

    #[test]
    fn the_door_and_the_emitter_agree_when_the_flag_is_unset() {
        // `CEmitter::new` reads the environment, so this one runs under the
        // test runner's environment: assert only while the flag is unset.
        if std::env::var("NOVA_MULTI_TU").is_err() {
            let emitter = crate::codegen::CEmitter::new();
            assert!(emitter.multi_tu_decision_for_test(), "unset: the emitter splits");
        }
    }
}

#[cfg(test)]
mod exit_grace_tests {
    use super::{expects_detached_finish, judge_exit_grace, Outcome, Stage};
    use std::time::Duration;

    const REPORT: &str =
        "nova: exit: 8 detached fiber(s) did not finish within the exit grace of 1000 ms";

    fn pass() -> Outcome {
        Outcome::Pass {
            detail: String::new(),
            elapsed: Duration::from_millis(1),
            captured_stdout: None,
            captured_stderr: None,
            retries: 0,
        }
    }

    #[test]
    fn exit_grace_directive_is_an_exact_header_comment() {
        assert!(expects_detached_finish("  //  EXPECT_DETACHED_FINISH  "));
        assert!(!expects_detached_finish("// EXPECT_DETACHED_FINISH_OTHER"));
        assert!(!expects_detached_finish("// See EXPECT_DETACHED_FINISH"));
        assert!(!expects_detached_finish(&format!(
            "{}// EXPECT_DETACHED_FINISH",
            "// filler\n".repeat(30)
        )));
    }

    #[test]
    fn exit_grace_fails_a_passing_run_with_exit_code_zero() {
        let stderr = format!("{REPORT}\n{}", "nova: detach-fiber detail\n".repeat(60));
        let Outcome::Fail { stage: Stage::Run { error }, .. } =
            judge_exit_grace(pass(), &stderr, 0)
        else {
            panic!("expected a run failure for the exit grace report");
        };
        assert!(error.contains("exit code 0"));
        assert!(error.contains(REPORT));
    }

    #[test]
    fn exit_grace_preserves_a_pass_without_a_positive_count_report() {
        let stderr = format!("note: {REPORT}\n{}", REPORT.replacen("exit: 8", "exit: 0", 1));
        assert!(matches!(judge_exit_grace(pass(), &stderr, 0), Outcome::Pass { .. }));
    }

    #[test]
    fn exit_grace_preserves_an_existing_failure() {
        let failure = Outcome::Fail {
            stage: Stage::Run { error: "original failure".into() },
            elapsed: Duration::from_millis(1),
        };
        assert!(matches!(
            judge_exit_grace(failure, REPORT, 70),
            Outcome::Fail { stage: Stage::Run { error }, .. } if error == "original failure"
        ));
    }
}
