//! Plan 81 Ф.9 — content-addressed build cache.
//!
//! `nova build` каждый раз заново прогоняет весь Rust-side пайплайн —
//! type-check, effect-inference, desugaring, call-normalization,
//! codegen — для всех импортированных модулей. Этот кэш устраняет
//! повторную работу: при байт-идентичных входах сгенерированный C
//! (`.c`) переиспользуется напрямую.
//!
//! **Что кэшируется — сгенерированный `.c` целиком.** Nova использует
//! inline-expansion (`resolve_imports_inline` сливает entry + все
//! импортированные модули в один `Module` → один `.c`); раздельной
//! компиляции модулей в архитектуре нет, поэтому естественная
//! гранулярность кэша — сборка целиком, а не отдельный модуль.
//! (Module-granular инкрементальная сборка потребовала бы separate
//! compilation — это отдельная крупная архитектурная работа, не v1;
//! план Ф.9 это и отмечал как «не v1».)
//!
//! **Ключ** = хэш(содержимое всех исходных файлов сборки + отпечаток
//! исполняемого файла компилятора Nova + активные `#cfg`-features +
//! target OS + mono-depth + field-cache settings + содержимое `compiler-codegen/nova_rt/**/*.{c,h}`).
//! `.c` НЕ зависит от C-тулчейна — поэтому ключ его не включает; clang
//! запускается всегда, и его обновления применяются немедленно (нет риска
//! устаревшего бинарника после апгрейда clang). Любое изменение входа →
//! другой ключ → промах → полная пересборка.
//!
//! Заголовки рантайма (CX5): сгенерированный `.c` — это `#include
//! "nova_rt/nova_rt.h"` плюс код программы, т.е. заголовки входят в каждую
//! единицу трансляции. Они не меняют текст `.c`, поэтому раньше не попадали
//! в ключ, и правка заголовка давала «build cache hit» на программе,
//! скомпилированной из другого рантайма. Попадание само по себе безвредно
//! (clang перечитывает заголовки), но запись кэша обязана называть то, из
//! чего она собрана: тот же ключ служит именем записи, и ничто не отличает
//! запись «до правки» от записи «после». Кэш пишется ТОЛЬКО после успешной сборки —
//! значит попадание гарантирует, что вход байт-в-байт совпадает с
//! ранее успешно собранным (и, следовательно, успешно прошедшим
//! type-check).
//!
//! Хранилище: `<repo>/target/.nova-cache/<key>.c` (v5 ключа). v1 без eviction —
//! каталог можно удалить вручную (`target/` — disposable). Отключается
//! через `NOVA_CACHE=0`; пропускается при `--keep-artifacts` (там
//! нужен полный набор промежуточных артефактов реальной сборки).

use nova_codegen::ast::{ContractsMode, PeerFile};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// Каталог кэша: `<repo>/target/.nova-cache/`.
pub fn cache_dir(repo: &Path) -> PathBuf {
    repo.join("target").join(".nova-cache")
}

/// Активен ли кэш сборки? Включён по умолчанию; отключается
/// `NOVA_CACHE=0` (также принимаются `off` / `false`).
pub fn cache_enabled() -> bool {
    !matches!(std::env::var("NOVA_CACHE").as_deref(),
              Ok("0") | Ok("off") | Ok("false"))
}

fn hash_compiler(path: &Path, h: &mut DefaultHasher) -> std::io::Result<()> {
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut remaining = file.metadata()?.len();
    remaining.hash(h);
    let mut buf = [0u8; 64 * 1024];
    while remaining > 0 {
        let n = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n])?;
        h.write(&buf[..n]);
        remaining -= n as u64;
    }
    Ok(())
}

/// Вычислить content-addressed ключ для сгенерированного `.c`.
///
/// Возвращает `None`, если отпечатать компилятор или прочитать какой-то
/// исходный файл не удалось — тогда caller выполняет обычную полную
/// сборку без кэша (graceful — кэш только оптимизация).
pub fn compute_c_key(
    peer_files: &[PeerFile],
    features: &[String],
    target_os: &str,
    mono_depth: Option<usize>,
    // Plan 194 A2.1 (замена Plan 140 Ф.2 / D24 amend `contracts_off: bool`):
    // contract build-policy режим (`checked`/`optimized`/`verified`) влияет
    // на codegen → входит в ключ, иначе кэш одного режима переиспользовался
    // бы для другого. В этом атоме все три режима производят byte-identical
    // `.c` (см. emit_c.rs `contracts_elided_for`), но ключ уже разделяет их
    // — задел под будущую Z3-driven дифференциацию (A2.2+/A3).
    contracts_mode: ContractsMode,
    // Plan 186 (D412): файлы, встроенные через `embed("path")` - их байты
    // попадают в сгенерированный `.c` (HexBlobLit -> static const), поэтому
    // правка встроенного файла ОБЯЗАНА инвалидировать кэш.
    embed_files: &[PathBuf],
    // Plan 197 (--strict-effects, experimental): a cache HIT skips
    // `types::check_module` entirely (see module doc — "байт-идентичный
    // вход уже прошёл type-check"). Без этого флага в ключе, сборка БЕЗ
    // `--strict-effects` кэшировала бы `.c`, а последующая сборка ТОГО ЖЕ
    // источника С флагом тихо взяла бы кэш и пропустила бы strict-проверки
    // — флаг перестал бы быть гейтом. `.c` от флага не зависит (та же
    // codegen), но право на cache-HIT — зависит.
    strict_effects: bool,
    // CX5: каталог C-рантайма (`compiler-codegen/nova_rt`). Заголовки
    // входят в каждую единицу трансляции — см. doc модуля.
    runtime_dir: &Path,
) -> Option<String> {
    let mut h = DefaultHasher::new();
    // Версия схемы ключа — смена формата кэша инвалидирует все записи.
    // v2 (Plan 194 A2.1): `contracts_off: bool` → `contracts_mode: ContractsMode`
    // (3 варианта вместо 2) — старые v1-ключи больше не сопоставимы.
    // v3 (CX5): в ключ вошло содержимое `nova_rt/**/*.{c,h}`.
    // v4 (#2156): a hit bypasses the field-cache pass for both emission shapes.
    // v5: compiler contents replace size and modification time.
    "nova-c-cache-v5".hash(&mut h);
    nova_codegen::field_cache::FieldCacheConfig::from_env_or_default().hash(&mut h);
    // These two pass controls live outside FieldCacheConfig.
    std::env::var("NOVA_FC_LOOP_ITERS").ok().hash(&mut h);
    std::env::var("NOVA_FC_LEGACY_ITERATIVE_CLOSURE").ok().hash(&mut h);

    // On Linux follow the running image even if its path has been replaced.
    #[cfg(target_os = "linux")]
    let exe = Path::new("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let exe = std::env::current_exe().ok()?;
    hash_compiler(exe.as_ref(), &mut h).ok()?;

    // cfg-вход: активные features (отсортированы для детерминизма) +
    // target OS + предел мономорфизации.
    let mut feats: Vec<&String> = features.iter().collect();
    feats.sort();
    feats.len().hash(&mut h);
    for f in feats {
        f.hash(&mut h);
    }
    target_os.hash(&mut h);
    mono_depth.hash(&mut h);
    // Plan 194 A2.1: contract build-policy режим меняет (в будущих атомах)
    // codegen — входит в ключ уже сейчас.
    contracts_mode.hash(&mut h);
    // Plan 197: strict-effects gate — see param doc above.
    strict_effects.hash(&mut h);

    // Каждый исходный файл сборки: путь + содержимое. Сортировка по
    // пути — детерминированный порядок независимо от обхода резолвера.
    let mut files: Vec<&PeerFile> = peer_files.iter().collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files.len().hash(&mut h);
    for pf in files {
        pf.path.to_string_lossy().hash(&mut h);
        let bytes = std::fs::read(&pf.path).ok()?;
        bytes.hash(&mut h);
    }
    // Plan 186 (D412): embed-файлы - путь + содержимое (отсортированы для
    // детерминизма; resolve_embeds уже возвращает sorted+dedup, но не
    // полагаемся на это).
    let mut embeds: Vec<&PathBuf> = embed_files.iter().collect();
    embeds.sort();
    embeds.len().hash(&mut h);
    for ef in embeds {
        ef.to_string_lossy().hash(&mut h);
        let bytes = std::fs::read(ef).ok()?;
        bytes.hash(&mut h);
    }
    // CX5: содержимое рантайма на любой глубине (`libuv/include/uv.h`
    // включают и архив, и программа). Непрочитываемое дерево — не «тот же
    // ключ», а отсутствие ключа: полная сборка без кэша.
    nova_codegen::source_digest::tree_digest(runtime_dir, &["c", "h"])?.hash(&mut h);
    Some(format!("{:016x}", h.finish()))
}

/// Сериализация per-module эмиссии (план 297) для кэша: тот же ключ, что у
/// одиночного `.c`, другое расширение — `.modules`. Формат: строка с числом
/// единиц, строка с длиной общего заголовка, общий заголовок, затем на каждую
/// единицу строку `<длина имени> <длина тела>` и подряд имя и тело. Длины —
/// в байтах.
pub(crate) fn encode_modules(output: &nova_codegen::codegen::ProgramModules) -> String {
    let mut out = format!("{}
{}
", output.modules.len(), output.common_h.len());
    out.push_str(&output.common_h);
    for (name, body) in &output.modules {
        out.push_str(&format!("{} {}
", name.len(), body.len()));
        out.push_str(name);
        out.push_str(body);
    }
    out
}

/// Обратная к `encode_modules`. `None` — файл повреждён или не того формата.
pub(crate) fn decode_modules(text: &str) -> Option<nova_codegen::codegen::ProgramModules> {
    fn line<'a>(rest: &mut &'a str) -> Option<&'a str> {
        let (head, tail) = rest.split_once('\n')?;
        *rest = tail;
        Some(head)
    }
    let mut rest = text;
    let count: usize = line(&mut rest)?.parse().ok()?;
    let common_len: usize = line(&mut rest)?.parse().ok()?;
    let common_h = rest.get(..common_len)?.to_string();
    rest = rest.get(common_len..)?;
    let mut modules = std::collections::BTreeMap::new();
    for _ in 0..count {
        let mut sizes = line(&mut rest)?.split_whitespace();
        let name_len: usize = sizes.next()?.parse().ok()?;
        let body_len: usize = sizes.next()?.parse().ok()?;
        let name = rest.get(..name_len)?.to_string();
        rest = rest.get(name_len..)?;
        let body = rest.get(..body_len)?.to_string();
        rest = rest.get(body_len..)?;
        modules.insert(name, body);
    }
    Some(nova_codegen::codegen::ProgramModules { common_h, modules })
}

/// Прочитать закэшированную per-module эмиссию по ключу. `None` — промах.
pub(crate) fn load_modules(
    repo: &Path,
    key: &str,
) -> Option<nova_codegen::codegen::ProgramModules> {
    let path = cache_dir(repo).join(format!("{}.modules", key));
    decode_modules(&std::fs::read_to_string(path).ok()?)
}

/// Сохранить per-module эмиссию в кэш. Лучшее усилие, запись атомарна —
/// как у `store_c`.
pub(crate) fn store_modules(
    repo: &Path,
    key: &str,
    output: &nova_codegen::codegen::ProgramModules,
) {
    let dir = cache_dir(repo);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let final_path = dir.join(format!("{}.modules", key));
    let tmp_path = dir.join(format!("{}.{}.tmp", key, std::process::id()));
    if std::fs::write(&tmp_path, encode_modules(output)).is_ok() {
        if std::fs::rename(&tmp_path, &final_path).is_err() {
            let _ = std::fs::remove_file(&tmp_path);
        }
    }
}

/// Прочитать закэшированный `.c` по ключу. `None` — промах.
pub fn load_c(repo: &Path, key: &str) -> Option<String> {
    let path = cache_dir(repo).join(format!("{}.c", key));
    std::fs::read_to_string(&path).ok()
}

/// Сохранить сгенерированный `.c` в кэш. Best-effort: ошибки
/// проглатываются — отсутствие кэша не должно ронять сборку. Запись
/// атомарна (через temp-файл + rename), чтобы параллельные сборки не
/// прочитали наполовину записанный файл.
pub fn store_c(repo: &Path, key: &str, c_code: &str) {
    let dir = cache_dir(repo);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let final_path = dir.join(format!("{}.c", key));
    let tmp_path = dir.join(format!("{}.{}.tmp", key, std::process::id()));
    if std::fs::write(&tmp_path, c_code).is_ok() {
        if std::fs::rename(&tmp_path, &final_path).is_err() {
            let _ = std::fs::remove_file(&tmp_path);
        }
    }
}

/// Read the version once per build, using the same Clang executable as compilation.
#[allow(dead_code, reason = "Plan 297: consumed by the per-module build driver")]
pub fn clang_version(clang: &Path) -> Option<String> {
    let output = std::process::Command::new(clang).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let version = std::str::from_utf8(&output.stdout).ok()?.lines().next()?;
    (!version.trim().is_empty()).then(|| version.to_owned())
}

/// Content key for a compiled translation unit.
#[derive(Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "Plan 297: consumed by the per-module build driver")]
pub struct ObjectKey(u64);

/// Pass effective flags in command-line order (including the target) and
/// the first line of the toolchain version.
#[allow(dead_code, reason = "Plan 297: consumed by the per-module build driver")]
pub fn compute_obj_key(
    c_code: &str,
    flags: &[impl AsRef<std::ffi::OsStr>],
    version: &str,
) -> ObjectKey {
    compute_obj_key_with_dependencies(c_code, flags, version, "")
}

pub fn compute_obj_key_with_dependencies(
    c_code: &str,
    flags: &[impl AsRef<std::ffi::OsStr>],
    version: &str,
    dependencies: &str,
) -> ObjectKey {
    let mut hasher = DefaultHasher::new();
    "nova-obj-cache-v1".hash(&mut hasher);
    c_code.hash(&mut hasher);
    version.hash(&mut hasher);
    dependencies.hash(&mut hasher);
    flags.len().hash(&mut hasher);
    for flag in flags {
        flag.as_ref().hash(&mut hasher);
    }
    ObjectKey(hasher.finish())
}

fn obj_path(repo: &Path, key: &ObjectKey) -> PathBuf {
    cache_dir(repo).join("obj").join(format!("{:016x}.o", key.0))
}

/// Return the path to a cached object, or `None` on a miss.
#[allow(dead_code, reason = "Plan 297: consumed by the per-module build driver")]
pub fn load_obj(repo: &Path, key: &ObjectKey) -> Option<PathBuf> {
    let path = obj_path(repo, key);
    path.is_file().then_some(path)
}

/// Publish an already compiled object atomically. The caller can still link
/// its original object if caching fails.
#[allow(dead_code, reason = "Plan 297: consumed by the per-module build driver")]
pub fn store_obj(repo: &Path, key: &ObjectKey, object: &Path) -> Option<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    if let Some(path) = load_obj(repo, key) {
        return Some(path);
    }
    let path = obj_path(repo, key);
    std::fs::create_dir_all(path.parent()?).ok()?;
    let temp = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    if std::fs::copy(object, &temp).and_then(|_| std::fs::rename(&temp, &path)).is_ok() {
        return Some(path);
    }
    let _ = std::fs::remove_file(temp);
    load_obj(repo, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiler_replacement_with_preserved_metadata_changes_hash() {
        let path = tmp_root("compiler");
        let fingerprint = || {
            let mut h = DefaultHasher::new();
            hash_compiler(&path, &mut h).unwrap();
            h.finish()
        };
        let mut bytes = vec![0; 65537];
        std::fs::write(&path, &bytes).unwrap();
        let modified = path.metadata().unwrap().modified().unwrap();
        let original = fingerprint();
        assert_eq!(original, fingerprint());
        bytes[65536] = 1;
        std::fs::write(&path, &bytes).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap()
            .set_modified(modified).unwrap();
        assert_eq!(path.metadata().unwrap().modified().unwrap(), modified);
        assert_ne!(original, fingerprint());
        std::fs::remove_file(&path).unwrap();
        assert!(hash_compiler(&path, &mut DefaultHasher::new()).is_err());
    }

    #[test]
    fn object_key_is_stable_and_tracks_compilation_inputs() {
        let c = "int x;";
        let flags = ["-O2", "-flto=thin"];
        let version = "clang version 18";
        let key = compute_obj_key(c, &flags, version);
        assert_eq!(key, compute_obj_key(c, &flags, version));
        assert_ne!(key, compute_obj_key("int y;", &flags, version));
        assert_ne!(key, compute_obj_key(c, &["-O0", "-flto=thin"], version));
        assert_ne!(key, compute_obj_key(c, &["-flto=thin", "-O2"], version));
        assert_ne!(key, compute_obj_key(c, &["-O2 -flto=thin"], version));
        assert_ne!(key, compute_obj_key(c, &flags, "clang version 19"));
    }

    #[test]
    fn object_cache_publishes_only_existing_objects() {
        let root = tmp_root("object");
        let source = root.join("compiled.o");
        let key = compute_obj_key("int x;", &["-O2"], "clang version 18");
        assert_eq!(load_obj(&root, &key), None);
        assert_eq!(store_obj(&root, &key, &source), None);
        assert_eq!(load_obj(&root, &key), None);
        std::fs::write(&source, b"compiled object").unwrap();
        let cached = store_obj(&root, &key, &source).unwrap();
        assert_eq!(cached.parent().unwrap(), cache_dir(&root).join("obj"));
        assert_eq!(cached.extension().unwrap(), "o");
        assert_eq!(load_obj(&root, &key), Some(cached.clone()));
        assert_eq!(std::fs::read(cached).unwrap(), b"compiled object");
        std::fs::remove_dir_all(root).unwrap();
    }

    fn mk_peer(path: PathBuf) -> PeerFile {
        PeerFile {
            path,
            file_id: 0,
            imports: Vec::new(),
            inactive_functions: Default::default(),
            items_here: Vec::new(),
            imported_item_names: std::collections::HashSet::new(),
            is_entry_module: true,
            module_name: vec!["t".to_string()],
        }
    }

    fn tmp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "nova_p81_f9_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ))
    }

    #[test]
    fn key_is_stable_and_content_sensitive() {
        let root = tmp_root("key");
        std::fs::create_dir_all(&root).unwrap();
        // CX5: the key hashes `runtime_dir`; an existing empty tree is the
        // neutral input here.
        let rt = root.join("nova_rt");
        std::fs::create_dir_all(&rt).unwrap();
        let a = root.join("a.nv");
        std::fs::write(&a, "module t\nfn main() -> int => 0\n").unwrap();
        let peers = vec![mk_peer(a.clone())];

        let k1 = compute_c_key(&peers, &[], "windows", None, ContractsMode::Checked, &[], false, &rt).expect("key");
        let k2 = compute_c_key(&peers, &[], "windows", None, ContractsMode::Checked, &[], false, &rt).expect("key");
        assert_eq!(k1, k2, "identical inputs → identical key");

        // Изменение содержимого файла → другой ключ.
        std::fs::write(&a, "module t\nfn main() -> int => 1\n").unwrap();
        let k3 = compute_c_key(&peers, &[], "windows", None, ContractsMode::Checked, &[], false, &rt).expect("key");
        assert_ne!(k1, k3, "changed source content → different key");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn key_reflects_cfg_inputs() {
        let root = tmp_root("cfg");
        std::fs::create_dir_all(&root).unwrap();
        // CX5: the key hashes `runtime_dir`; an existing empty tree is the
        // neutral input here.
        let rt = root.join("nova_rt");
        std::fs::create_dir_all(&rt).unwrap();
        let a = root.join("a.nv");
        std::fs::write(&a, "module t\nfn main() -> int => 0\n").unwrap();
        let peers = vec![mk_peer(a)];

        let base = compute_c_key(&peers, &[], "windows", None, ContractsMode::Checked, &[], false, &rt).unwrap();
        let other_target = compute_c_key(&peers, &[], "linux", None, ContractsMode::Checked, &[], false, &rt).unwrap();
        let with_feat =
            compute_c_key(&peers, &["z3".to_string()], "windows", None, ContractsMode::Checked, &[], false, &rt).unwrap();
        let other_depth = compute_c_key(&peers, &[], "windows", Some(900), ContractsMode::Checked, &[], false, &rt).unwrap();
        // Plan 194 A2.1: contract build-policy режим входит в ключ.
        let other_contracts_mode = compute_c_key(&peers, &[], "windows", None, ContractsMode::Optimized, &[], false, &rt).unwrap();
        // Plan 197: --strict-effects входит в ключ (иначе cache-hit тихо
        // пропускал бы check_module под флагом — см. param doc).
        let strict_on = compute_c_key(&peers, &[], "windows", None, ContractsMode::Checked, &[], true, &rt).unwrap();
        assert_ne!(base, other_target, "target OS is part of the key");
        assert_ne!(base, with_feat, "active features are part of the key");
        assert_ne!(base, other_depth, "mono-depth is part of the key");
        assert_ne!(base, other_contracts_mode, "contract build-policy mode is part of the key");
        assert_ne!(base, strict_on, "strict-effects flag is part of the key");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn key_reflects_embed_files() {
        // Plan 186 (D412): содержимое embed-файла входит в ключ.
        let root = tmp_root("embed");
        std::fs::create_dir_all(&root).unwrap();
        let rt = root.join("nova_rt");
        std::fs::create_dir_all(&rt).unwrap();
        let a = root.join("a.nv");
        std::fs::write(&a, "module t
fn main() -> int => 0
").unwrap();
        let blob = root.join("logo.bin");
        std::fs::write(&blob, [0x48u8, 0x69]).unwrap();
        let peers = vec![mk_peer(a)];

        let no_embed = compute_c_key(&peers, &[], "windows", None, ContractsMode::Checked, &[], false, &rt).unwrap();
        let with_embed =
            compute_c_key(&peers, &[], "windows", None, ContractsMode::Checked, &[blob.clone()], false, &rt).unwrap();
        assert_ne!(no_embed, with_embed, "embed file set is part of the key");

        std::fs::write(&blob, [0x48u8, 0x69, 0x00]).unwrap();
        let changed =
            compute_c_key(&peers, &[], "windows", None, ContractsMode::Checked, &[blob.clone()], false, &rt).unwrap();
        assert_ne!(with_embed, changed, "embed file CONTENT is part of the key");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// CX5: the generated `.c` is `#include "nova_rt/nova_rt.h"` plus the
    /// program, so the runtime headers are part of every compilation unit.
    /// They do not change the TEXT of the `.c`, and a key over that text
    /// alone named one entry for two different runtimes.
    #[test]
    fn key_reflects_runtime_headers_at_every_depth() {
        let root = tmp_root("runtime");
        std::fs::create_dir_all(&root).unwrap();
        let a = root.join("a.nv");
        std::fs::write(&a, "module t\nfn main() -> int => 0\n").unwrap();
        let peers = vec![mk_peer(a)];
        let rt = root.join("nova_rt");
        let deep = rt.join("libuv").join("include");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(rt.join("fibers.h"), b"#define NOVA_A 1\n").unwrap();
        std::fs::write(deep.join("uv.h"), b"#define UV_A 1\n").unwrap();
        let key = |rt: &Path| {
            compute_c_key(&peers, &[], "linux", None, ContractsMode::Checked, &[], false, rt)
                .expect("key")
        };
        let base = key(&rt);
        assert_eq!(base, key(&rt), "identical runtime -> identical key");

        // Top-level header, same length.
        std::fs::write(rt.join("fibers.h"), b"#define NOVA_A 2\n").unwrap();
        let top = key(&rt);
        assert_ne!(base, top, "a runtime header is part of the key");

        // Nested header, same length: the case the archive cache missed.
        std::fs::write(deep.join("uv.h"), b"#define UV_A 2\n").unwrap();
        let nested = key(&rt);
        assert_ne!(top, nested, "a nested runtime header is part of the key");

        // A new runtime source file is an input too.
        std::fs::write(rt.join("extra.c"), b"int extra;\n").unwrap();
        assert_ne!(nested, key(&rt), "a runtime source file is part of the key");

        // A runtime directory that cannot be read gives NO key: a full
        // build without the cache, never a hit on an unreadable tree.
        assert!(compute_c_key(
            &peers,
            &[],
            "linux",
            None,
            ContractsMode::Checked,
            &[],
            false,
            &root.join("absent")
        )
        .is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn store_then_load_roundtrip() {
        let root = tmp_root("store");
        let key = "deadbeefcafef00d";
        assert!(load_c(&root, key).is_none(), "miss before store");
        store_c(&root, key, "/* generated C */\nint main(){return 0;}\n");
        let loaded = load_c(&root, key).expect("hit after store");
        assert!(loaded.contains("int main()"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn modules_roundtrip_and_separation_from_single_c() {
        let root = tmp_root("modules");
        let key = "feedfacefeedface";
        let mut modules = std::collections::BTreeMap::new();
        modules.insert("a".to_string(), "int a(void) { return 1; }\n".to_string());
        modules.insert("b".to_string(), "/* unit, not C: }{ */\n".to_string());
        let output = nova_codegen::codegen::ProgramModules {
            common_h: "#ifndef H\n#define H\nint a(void);\n#endif\n".to_string(),
            modules,
        };
        assert!(load_modules(&root, key).is_none(), "miss before store");
        store_modules(&root, key, &output);
        let loaded = load_modules(&root, key).expect("hit after store");
        assert_eq!(loaded.common_h, output.common_h);
        assert_eq!(loaded.modules, output.modules);
        // Same key, other file: a stored single-unit `.c` is not served to a
        // per-module build, and the other way round.
        assert!(load_c(&root, key).is_none());
        store_c(&root, key, "int main(void){return 0;}\n");
        assert!(load_c(&root, key).is_some());
        assert!(load_modules(&root, key).is_some());
        assert!(decode_modules("garbage").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
