//! Multi-module program discovery for the Carina build path (274.16 Ш.4,
//! registry №1889).
//!
//! The pinned Carina B1 `emit` contract takes ONE entry file plus a program
//! root (`NOVAC_SELF_PATH`) that it reads recursively, grouping every
//! directory of `.nv` files into one unit. Handing the seed the compiler's
//! own tree (`novac/src`) is right only for building Carina itself: for a
//! user program the entry lies outside that root, so the entry is compiled
//! as a lone unit and every call into the program's own modules fails
//! (measured: `E_NOVAC_SUBSET`, "`greet` is not a callable novac knows").
//! Pointing the root at the whole package instead is not viable either: the
//! directory-unit grouping would merge every sibling file of a crowded
//! corpus directory into one unit (measured: `spec_tests` as the root does
//! not terminate in ten minutes, and `conformance/standalone` would be one
//! unit of 404 `main`s).
//!
//! So the driver — the thin CLI/graph owner per the Ш.4 boundary — discovers
//! the program's own module graph with a deliberately shallow textual scan
//! (import lines and module declarations only; parsing, checking and
//! emitting Nova stay with the pinned Carina B1) and stages exactly the
//! reachable files into a fresh per-build tree that preserves the
//! package-relative layout, so each staged directory is exactly one module
//! of the program. A program with no program modules at all keeps the
//! historical single-file invocation untouched.
//!
//! EXTERNAL PACKAGES (task 129, the class measured by tasks 122/128): the
//! same walk used to STOP at the package boundary, so the seed never saw a
//! dependency's declarations at all (`undeclared type name ... in the
//! declarations handed to novac`). Now the import walk crosses into every
//! dependency of the lockfile graph (the build root's `[replace]` overlay
//! honored for every edge, mirroring the oracle's
//! `imports::lookup_dependency`): a dependency's modules are staged one
//! directory PER MODULE under `_deps/<module path>/`, because the seed's
//! directory-is-one-unit grouping cannot hold a `src/` that mixes several
//! `module` lines. The seed's program graph links only RELATIVE import
//! edges between units (registry №1924's root), so inside the staged copies
//! — never in the user's sources — every import that names a staged
//! dependency module is rewritten to the relative path of that module's
//! staged directory. The rewrite preserves the path's last segment, which
//! is exactly what the seed's import visibility matches on (274.11 E.10's
//! named simplification).
//!
//! OWN-PACKAGE qualified imports (registry №1924, task 132) get the same
//! treatment: `import mypkg.helper.{greet}` names a staged OWN module, and
//! the seed builds the entry-to-module edge only for a relative import, so
//! the staged copy carries `./helper` instead (a cross-unit edge; a module
//! in the importing file's own directory needs no edge — its peers already
//! share the unit's namespace — and keeps today's text). Both forms resolve
//! to the same module per D78 rev-4: a qualified import is a path from the
//! package root, a relative one a path from the importing file, and the
//! rewrite trades one spelling for the other without moving any module.
//!
//! Known boundaries of the shallow scan (all failures are loud at the seed,
//! never silent): import paths split across lines are not seen; only plain
//! literal `embed`/`embed_str` file assets are staged (not `embed_dir`); a
//! package-qualified
//! import of the package ROOT itself (`import mypkg.{x}`) has no last
//! segment to name and keeps its text; spans in the seed's diagnostics name
//! the staged copies, and a rewritten import line shifts the byte offsets
//! behind it within that copy.

use anyhow::{Context, Result};
use nova_driver_support::git_cache;
use nova_driver_support::manifest::{DepSource, Manifest};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

/// The staged subtree root of every dependency module: `_deps/<module path
/// with '/' separators>/`. No dots in the name on purpose: the seed's
/// relative-import reader splits the path at the first `.`, so a dotted
/// directory name would truncate the edge target.
const DEPS_PREFIX: &str = "_deps";

/// The dependency roots of the build graph: package name -> the dependency's
/// source root on disk (a `path` checkout, a `[replace]` target, or a git
/// cache checkout). Transitive: a dependency's own dependencies resolve the
/// same way, with the BUILD ROOT's `[replace]` consulted for every edge (Go
/// scope), as the oracle's `imports::lookup_dependency` does.
pub(crate) struct DepRoots {
    roots: HashMap<String, PathBuf>,
}

impl DepRoots {
    fn source_root(&self, package_name: &str) -> Option<&Path> {
        self.roots.get(package_name).map(PathBuf::as_path)
    }
}

/// Collect the dependency roots of the package described by
/// `root_manifest`. Unresolvable edges (a missing checkout, a manifest that
/// will not parse, a name mismatch) are skipped here: when the program
/// actually imports such a dependency the seed refuses the unhanded module
/// by name, which is the same honest refusal an unresolved import gives
/// today.
pub(crate) fn collect_dep_roots(root_manifest: &Manifest) -> DepRoots {
    let mut roots: HashMap<String, PathBuf> = HashMap::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    seen.insert(normalize_path(&root_manifest.manifest_dir));
    let mut queue: Vec<Manifest> = vec![root_manifest.clone()];
    while let Some(manifest) = queue.pop() {
        for dep in &manifest.dependencies {
            // The root's `[replace]` (including `nova.override.toml`)
            // overlays every edge of the graph, not only the root's own;
            // its relative paths resolve against the ROOT's directory.
            let (source, base) = match root_manifest.replace.get(&dep.name) {
                Some(src) => (src.clone(), root_manifest.manifest_dir.clone()),
                None => (dep.source.clone(), manifest.manifest_dir.clone()),
            };
            let dir = match &source {
                DepSource::Path(rel) => normalize_path(&base.join(rel)),
                DepSource::Git { url, pin } => match git_cache::resolve_git_dep(url, pin, None) {
                    Ok(resolved) => resolved.checkout,
                    Err(_) => continue,
                },
                DepSource::Registry(_) | DepSource::Invalid(_) => continue,
            };
            let toml = dir.join("nova.toml");
            let Some(dep_manifest) = nova_driver_support::manifest::parse_manifest(&toml, &dir)
            else {
                continue;
            };
            if dep_manifest.package_name != dep.name {
                continue;
            }
            roots
                .entry(dep.name.clone())
                .or_insert_with(|| dep_manifest.source_root.clone());
            if seen.insert(normalize_path(&dir)) {
                queue.push(dep_manifest);
            }
        }
    }
    DepRoots { roots }
}

/// One source file of the staged program: where it is read from and where it
/// lands inside the stage tree (relative, `/`-separated).
pub(crate) struct ProgramFile {
    pub source: PathBuf,
    pub staged: String,
}

/// The result of the program walk: the files to stage (the entry NOT among
/// them) and, per importing file, the import tokens that name a staged
/// module the seed can only reach through a relative import — a dependency
/// module or an own-package module — with the token that must be rewritten
/// mapped to that module's staged location (`token as written` -> staged
/// module path: `_deps/<module path>` for dependencies, the package-relative
/// location for own modules).
pub(crate) struct Discovery {
    pub files: Vec<ProgramFile>,
    pub rewrites: HashMap<PathBuf, Vec<(String, String)>>,
}

/// The program's source files, discovered from the entry: the entry's
/// folder-module peers plus the transitive closure of its relative,
/// own-package and dependency imports. The entry itself is NOT part of
/// `files`.
pub(crate) fn discover_program_files(
    entry: &Path,
    manifest: &Manifest,
    deps: &DepRoots,
) -> Result<Discovery> {
    let mut known: BTreeSet<PathBuf> = BTreeSet::new();
    let mut staged: HashMap<PathBuf, String> = HashMap::new();
    let mut rewrites: HashMap<PathBuf, Vec<(String, String)>> = HashMap::new();
    known.insert(normalize_path(entry));
    let mut queue: Vec<PathBuf> = vec![entry.to_path_buf()];

    // Peers of the entry's own folder-module share its namespace without an
    // import (D78), so no scan of imports can find them: they are the files
    // of the entry's directory declaring the same `module` line. A `_slow`
    // entry keeps its slow peers (the oracle's entry-sibling scan).
    if let Some(module) = module_line(&read_text(entry)?) {
        if let Some(dir) = entry.parent() {
            let entry_is_slow = entry
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.ends_with("_slow"));
            for peer in module_peer_files(dir, &module, entry_is_slow)? {
                let peer = normalize_path(&peer);
                if known.insert(peer.clone()) {
                    staged.insert(peer.clone(), staged_own(&peer, manifest));
                    queue.push(peer);
                }
            }
        }
    }

    while let Some(file) = queue.pop() {
        let text = read_text(&file)?;
        let file_dir = file
            .parent()
            .ok_or_else(|| anyhow::anyhow!("program file has no parent: {}", file.display()))?;
        for import in scan_import_paths(&text) {
            if let Some((dep_module, members)) = resolve_dep_import(&import, deps)? {
                // A dependency module: staged one directory per module, and
                // the importing file's token is rewritten to that
                // directory's relative path at staging time.
                for member in &members {
                    let member = normalize_path(member);
                    if known.insert(member.clone()) {
                        let staged_dir = dep_staged_dir(&dep_module);
                        let name = member
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        staged.insert(member.clone(), format!("{staged_dir}/{name}"));
                        queue.push(member);
                    }
                }
                if !members.is_empty() {
                    rewrites
                        .entry(normalize_path(&file))
                        .or_default()
                        .push((import, dep_staged_dir(&dep_module)));
                }
                continue;
            }
            // An own-package qualified import (registry №1924): the module
            // is staged below, and its staged copy must name it relatively
            // for the seed to build the edge. Same-unit targets (the
            // importing file's own directory) and the package root keep
            // their text — see `own_staged_module_loc`.
            let own_loc = if own_qualified(&import, manifest) {
                own_staged_module_loc(&import, manifest, &staged_dir_of(&file, manifest))
            } else {
                None
            };
            for candidate in resolve_import(&import, file_dir, manifest) {
                for member in module_files(&candidate) {
                    let member = normalize_path(&member);
                    if known.insert(member.clone()) {
                        staged.insert(member.clone(), staged_own(&member, manifest));
                        queue.push(member);
                    }
                }
            }
            if let Some(loc) = own_loc {
                rewrites
                    .entry(normalize_path(&file))
                    .or_default()
                    .push((import, loc));
            }
        }
    }
    known.remove(&normalize_path(entry));
    staged.remove(&normalize_path(entry));
    let files = known
        .into_iter()
        .map(|source| {
            let staged_path = staged
                .get(&source)
                .cloned()
                .unwrap_or_else(|| staged_own(&source, manifest));
            ProgramFile {
                source,
                staged: staged_path,
            }
        })
        .collect();
    Ok(Discovery { files, rewrites })
}

/// Stage the entry and the discovered program files under `stage_root`.
/// Package files keep their package-relative layout; dependency modules land
/// under `_deps/<module path>/`, one directory per module. Copies of files
/// whose imports name a staged dependency module are written with those
/// imports rewritten to the relative staged path (the user's sources are
/// never touched). Returns the staged entry.
pub(crate) fn stage_program(
    stage_root: &Path,
    source_base: &Path,
    entry: &Path,
    discovery: &Discovery,
) -> Result<PathBuf> {
    if stage_root.exists() {
        std::fs::remove_dir_all(stage_root).with_context(|| {
            format!("cannot clear stale program stage {}", stage_root.display())
        })?;
    }
    // A virtual project boundary for the seed's filesystem door. Each asset
    // was checked against its ORIGINAL caller package before copying; the
    // relocated tree must now admit legal ../ paths between staged folders.
    // Without a marker an installed driver gives each source directory its
    // own boundary (no ancestor manifest), rejecting resources already staged
    // inside this tree. This is metadata, never a program source unit.
    std::fs::create_dir_all(stage_root)?;
    let stage_manifest = stage_root.join("nova.toml");
    std::fs::write(&stage_manifest, "[workspace]\nmembers = []\n")?;
    let entry_rel = relative_to_base(entry, source_base);
    let mut destinations = crate::embed_stage::Destinations::new();
    destinations.insert(
        crate::embed_stage::destination_key(&stage_manifest),
        stage_manifest.clone(),
    );
    for (source, rel) in std::iter::once((entry, entry_rel.as_str())).chain(
        discovery
            .files
            .iter()
            .map(|f| (f.source.as_path(), f.staged.as_str())),
    ) {
        destinations.insert(
            crate::embed_stage::destination_key(&stage_root.join(rel)),
            source.to_path_buf(),
        );
    }
    let mut staged_entry = PathBuf::new();
    for (source, rel) in std::iter::once((entry, entry_rel.as_str())).chain(
        discovery
            .files
            .iter()
            .map(|file| (file.source.as_path(), file.staged.as_str())),
    ) {
        let target = stage_root.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("cannot create program stage directory {}", parent.display())
            })?;
        }
        let bytes =
            std::fs::read(source).with_context(|| format!("cannot read {}", source.display()))?;
        let staged_dir = parent_dir_of(rel);
        let out: Vec<u8> = match discovery.rewrites.get(&normalize_path(source)) {
            Some(pairs) => {
                // A rewritten copy: decode (the BOM is not part of the
                // text), rewrite, and re-emit with the BOM restored, so a
                // BOM-carrying source keeps it exactly as a plain copy
                // would have.
                let bom = bytes.starts_with(b"\xef\xbb\xbf");
                let text = String::from_utf8(if bom { bytes[3..].to_vec() } else { bytes })
                    .with_context(|| {
                        format!("program source is not UTF-8: {}", source.display())
                    })?;
                let mut rewritten = rewrite_imports(&text, &staged_dir, pairs).into_bytes();
                if bom {
                    let mut with_bom = b"\xef\xbb\xbf".to_vec();
                    with_bom.append(&mut rewritten);
                    with_bom
                } else {
                    rewritten
                }
            }
            // No rewrite: the staged copy is byte for byte the source.
            None => bytes,
        };
        let text = std::str::from_utf8(&out)
            .with_context(|| format!("program source is not UTF-8: {}", source.display()))?;
        let out =
            crate::embed_stage::stage_embeds(source, &target, stage_root, text, &mut destinations)?;
        std::fs::write(&target, out).with_context(|| {
            format!(
                "cannot stage program file {} -> {}",
                source.display(),
                target.display()
            )
        })?;
        if normalize_path(source) == normalize_path(entry) {
            staged_entry = target;
        }
    }
    Ok(staged_entry)
}

/// The staged path of an own-package file: its layout relative to the
/// package's source root, `/`-separated; a file outside the source root
/// keeps its file name only (Carina B1 reports any module it then cannot
/// reach).
fn staged_own(source: &Path, manifest: &Manifest) -> String {
    relative_to_base(source, &manifest.source_root)
}

fn relative_to_base(source: &Path, base: &Path) -> String {
    match source.strip_prefix(base) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

/// The staged directory of a dependency module: `_deps/<dotted module path
/// as directories>`.
fn dep_staged_dir(module: &str) -> String {
    format!("{DEPS_PREFIX}/{}", module.replace('.', "/"))
}

/// The directory part of a staged relative path (`""` for the stage root).
fn parent_dir_of(rel: &str) -> String {
    match rel.rfind('/') {
        Some(at) => rel[..at].to_owned(),
        None => String::new(),
    }
}

/// Rewrite every import token of `text` that `pairs` lists to the relative
/// path of the dependency module's staged directory, keeping the rest of the
/// line (the brace list included) byte for byte. The relative path always
/// ends with the module's last segment, because the seed's import visibility
/// matches on exactly that (274.11 E.10's named simplification).
fn rewrite_imports(text: &str, staged_dir: &str, pairs: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    for raw_line in text.split_inclusive('\n') {
        let (body, eol) = match raw_line.strip_suffix('\n') {
            Some(without_lf) => match without_lf.strip_suffix('\r') {
                Some(without_cr) => (without_cr, "\r\n"),
                None => (without_lf, "\n"),
            },
            None => (raw_line, ""),
        };
        out.push_str(&rewrite_import_line(body, staged_dir, pairs));
        out.push_str(eol);
    }
    out
}

fn rewrite_import_line(body: &str, staged_dir: &str, pairs: &[(String, String)]) -> String {
    let indent = body.len() - body.trim_start().len();
    let after = &body[indent..];
    if after.starts_with("//") {
        return body.to_owned();
    }
    let keyword = if after.starts_with("import ") {
        "import ".len()
    } else if after.starts_with("export import ") {
        "export import ".len()
    } else {
        return body.to_owned();
    };
    let token_start = indent + keyword;
    let token_len: usize = body[token_start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '\\'))
        .map(char::len_utf8)
        .sum();
    let token_raw = &body[token_start..token_start + token_len];
    let token = token_raw.trim_end_matches('.');
    for (written, staged_module) in pairs {
        if written == token {
            // The pair names the module's staged location (a `_deps/…`
            // directory for a dependency, a package-relative path for an
            // own module); spell it relative to this copy's directory.
            if let Some(rel) = rel_module_dir(staged_dir, staged_module) {
                // `token.len()`, not `token_raw.len()`: a trailing dot before
                // the brace list stays in place.
                return format!(
                    "{}{}{}",
                    &body[..token_start],
                    rel,
                    &body[token_start + token.len()..]
                );
            }
        }
    }
    body.to_owned()
}

/// The relative import path from staged directory `from_dir` to staged
/// directory `to_dir`: `./`/`../`-prefixed, ending with `to_dir`'s last
/// segment even when `to_dir` is an ancestor of `from_dir` (a bare `../..`
/// carries no segment, and the seed's visibility match needs the module's
/// last one). `None` when both are the same directory (a module never
/// imports itself) or the target has no module segment.
fn rel_module_dir(from_dir: &str, to_dir: &str) -> Option<String> {
    let from: Vec<&str> = from_dir.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = to_dir.split('/').filter(|s| !s.is_empty()).collect();
    if to.is_empty() || from == to {
        return None;
    }
    let mut common = 0;
    while common < from.len() && common < to.len() && from[common] == to[common] {
        common += 1;
    }
    if common == to.len() {
        // Name the ancestor from its parent: ascend one extra directory
        // before descending through the last segment shared by both paths.
        common -= 1;
    }
    let ups = from.len() - common;
    let down = &to[common..];
    let mut out = String::new();
    if ups == 0 {
        out.push_str("./");
    } else {
        for _ in 0..ups {
            out.push_str("../");
        }
    }
    out.push_str(&down.join("/"));
    Some(out)
}

/// Is this import token a package-qualified import of the package's OWN
/// modules — `mypkg.helper` where `mypkg` is `[package].name`? Relative
/// (`./`, `../`), `std.*` and dependency tokens are not: the first two
/// already spell what the seed reads, the last two belong to
/// `resolve_dep_import`.
fn own_qualified(token: &str, manifest: &Manifest) -> bool {
    if token.starts_with("./") || token.starts_with("../") {
        return false;
    }
    token.split(['.', '/']).next().unwrap_or("") == manifest.package_name
}

/// The staged location of the own-package module a qualified import names:
/// the package-relative path, extension-less for a single-file module, so
/// both a folder-module (`helper/`) and a file-module (`helper.nv`) end in
/// the module's last segment — what the seed's import visibility matches on
/// (274.11 E.10).
///
/// `None` — keep today's text — when the token names the package root
/// itself (no last segment to spell) or a module in the importing file's
/// OWN staged directory (the seed groups a directory into one unit, so the
/// peers already share the namespace and no edge is needed), or when no
/// such module exists on disk (the seed refuses the import by name, as it
/// does today).
fn own_staged_module_loc(
    token: &str,
    manifest: &Manifest,
    importer_staged_dir: &str,
) -> Option<String> {
    let rest = token
        .strip_prefix(manifest.package_name.as_str())
        .unwrap_or("")
        .trim_start_matches(['.', '/']);
    if rest.is_empty() {
        return None;
    }
    let mut target = manifest.source_root.clone();
    for segment in rest.split(['.', '/', '\\']) {
        if !segment.is_empty() {
            target.push(segment);
        }
    }
    let candidates = [target.clone(), target.with_extension("nv")];
    for candidate in &candidates {
        if candidate.is_dir() {
            let loc = relative_to_base(candidate, &manifest.source_root);
            return (!loc.is_empty() && loc != importer_staged_dir).then_some(loc);
        }
        if candidate.is_file() {
            let rel = relative_to_base(candidate, &manifest.source_root);
            let loc = rel.strip_suffix(".nv").unwrap_or(&rel);
            return (parent_dir_of(loc) != importer_staged_dir).then_some(loc.to_owned());
        }
    }
    None
}

/// The staged directory of one program file: the directory part of its
/// package-relative staged path (the stage root itself for a root file).
fn staged_dir_of(file: &Path, manifest: &Manifest) -> String {
    parent_dir_of(&staged_own(file, manifest))
}

/// Resolve an import token against the dependency roots. `Some((module,
/// files))` when the token's first segment names a dependency: the module's
/// dotted name (the token itself, or the module line of the resolved files)
/// and the module's source files. `None` for relative, own-package, std and
/// unknown imports — the caller's own-package scan answers those.
fn resolve_dep_import(token: &str, deps: &DepRoots) -> Result<Option<(String, Vec<PathBuf>)>> {
    if token.starts_with("./")
        || token.starts_with("../")
        || token.starts_with("std.")
        || token == "std"
    {
        return Ok(None);
    }
    let first = token.split(['.', '/']).next().unwrap_or("");
    let Some(source_root) = deps.source_root(first) else {
        return Ok(None);
    };
    let rest = token
        .strip_prefix(first)
        .unwrap_or("")
        .trim_start_matches(['.', '/']);
    let members = if rest.is_empty() {
        // A bare dependency name addresses the dependency's root peers: the
        // files directly in its source root declaring `module <name>` (D78
        // rev-4, mirroring the oracle's `collect_root_peers` — never slow,
        // never test, current target only).
        module_peer_files(source_root, first, false)?
    } else {
        let mut target = source_root.to_path_buf();
        for segment in rest.split(['.', '/', '\\']) {
            if !segment.is_empty() {
                target.push(segment);
            }
        }
        let mut candidates = vec![target.clone()];
        if target.extension().is_none() {
            candidates.push(target.with_extension("nv"));
        }
        let mut out = Vec::new();
        for candidate in &candidates {
            out.extend(module_files(candidate));
        }
        out
    };
    if members.is_empty() {
        // The dependency has no such module: nothing is staged, and the
        // seed's refusal names the unhanded module as it does today.
        return Ok(None);
    }
    // The staged layout keys on the module the FILES declare, not on the
    // token's spelling: the two agree in a D78-clean package, and the
    // file's own word is the safer one when they do not.
    let module = module_line(&read_text(&members[0])?).unwrap_or_else(|| token.to_owned());
    Ok(Some((module, members)))
}

/// The raw import path tokens of one file: `./geo`, `../source`, `std.fs`,
/// `nova_examples.tour.greeter`. Shallow by contract (module docs above):
/// a line whose first token is `import` (or `export import`) contributes the
/// dotted/slashed token right after the keyword, before the brace list.
fn scan_import_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with("//") {
            continue;
        }
        let rest = if let Some(rest) = line.strip_prefix("import ") {
            rest
        } else if let Some(rest) = line.strip_prefix("export import ") {
            rest
        } else {
            continue;
        };
        let token: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '\\'))
            .collect();
        let token = token.trim_end_matches('.');
        if !token.is_empty() {
            out.push(token.to_owned());
        }
    }
    out
}

/// The declared module of one file: the first line `module <dotted>`.
fn module_line(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        return line
            .strip_prefix("module ")
            .map(|rest| rest.trim().to_owned());
    }
    None
}

/// Resolve one raw import token to candidate module paths (a directory for
/// a folder-module, or a `.nv` file), still unverified.
fn resolve_import(token: &str, file_dir: &Path, manifest: &Manifest) -> Vec<PathBuf> {
    let mut rest = token;
    let base: PathBuf;
    if rest.starts_with("./") || rest.starts_with("../") {
        let mut dir = file_dir.to_path_buf();
        loop {
            if let Some(tail) = rest.strip_prefix("./") {
                rest = tail;
            } else if let Some(tail) = rest.strip_prefix("../") {
                dir.pop();
                rest = tail;
            } else {
                break;
            }
        }
        base = dir;
    } else {
        let first = rest.split(['.', '/']).next().unwrap_or("");
        if first == manifest.package_name {
            rest = rest
                .strip_prefix(first)
                .unwrap_or(rest)
                .trim_start_matches(['.', '/']);
            base = manifest.source_root.clone();
        } else {
            // std is handed to the seed through NOVA_STD_PATH; external
            // packages are the dependency roots `resolve_dep_import` stages
            // (module docs above).
            return Vec::new();
        }
    }
    let mut target = base;
    for segment in rest.split(['.', '/', '\\']) {
        if !segment.is_empty() {
            target.push(segment);
        }
    }
    let mut out = vec![target.clone()];
    if target.extension().is_none() {
        out.push(target.with_extension("nv"));
    }
    out
}

/// The files of one module candidate: every direct `.nv` of a folder-module
/// (tests stay out, as the seed's own reader excludes them), or the single
/// file itself. Both forms may answer one import (D78 Rule E); whichever
/// exists is handed over, and the seed remains the judge of ambiguity.
fn module_files(candidate: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if candidate.is_dir() {
        if let Ok(entries) = std::fs::read_dir(candidate) {
            let mut names: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|path| {
                    path.is_file()
                        && path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(peer_file_included)
                })
                .collect();
            names.sort();
            out.extend(names);
        }
    }
    if candidate.is_file() {
        out.push(candidate.to_path_buf());
    }
    out
}

/// Peer-file inclusion for a build-time scan, mirroring the oracle's
/// `peer_file_included` (imports.rs, [M-d376-slow-suffix-folder-module-peer-merge])
/// with `include_test_peers = false`: a `*.nv` name counts unless it carries
/// the `_slow` suffix (a self-contained slow-lane entry, never part of
/// someone else's compile unit), the `_test` suffix, or an OS suffix for a
/// target other than the current one. Suffixes peel outermost first:
/// `<core>[_<os>][_test][_slow]`.
fn peer_file_included(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".nv") else {
        return false;
    };
    if stem.strip_suffix("_slow").is_some() {
        return false;
    }
    if stem.strip_suffix("_test").is_some() {
        return false;
    }
    peer_active_for_target(stem, current_target_os())
}

/// The `_slow`-peeled, `_test`-agnostic inclusion used for the peers of a
/// slow-lane ENTRY (its folder peers merge as usual per the oracle's
/// entry-sibling scan): same as [`peer_file_included`] but `_slow` stays.
fn slow_entry_peer_included(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".nv") else {
        return false;
    };
    let no_slow = stem.strip_suffix("_slow").unwrap_or(stem);
    if no_slow.strip_suffix("_test").is_some() {
        return false;
    }
    peer_active_for_target(no_slow, current_target_os())
}

/// Plan 42.12 Ф.1 filename OS-suffix filter, mirrored from the oracle's
/// `peer_active_for_target`: no suffix is always active; `_unix`/`_posix`
/// cover linux, macos and unix targets.
fn peer_active_for_target(stem: &str, target: &str) -> bool {
    let suffix = if stem.ends_with("_windows") {
        Some("windows")
    } else if stem.ends_with("_linux") {
        Some("linux")
    } else if stem.ends_with("_macos") {
        Some("macos")
    } else if stem.ends_with("_unix") {
        Some("unix")
    } else if stem.ends_with("_posix") {
        Some("posix")
    } else {
        None
    };
    match suffix {
        None => true,
        Some("windows") => target == "windows",
        Some("linux") => target == "linux",
        Some("macos") => target == "macos",
        Some("unix") | Some("posix") => target == "linux" || target == "macos" || target == "unix",
        Some(_) => true,
    }
}

/// The target OS of the filename suffix filter: `NOVA_TARGET_OS` wins
/// (validated like the oracle's `current_target_os`), else the host — the
/// Carina build is pinned to windows-x86_64, so the host IS the target.
fn current_target_os() -> &'static str {
    if let Ok(value) = std::env::var("NOVA_TARGET_OS") {
        return match value.as_str() {
            "windows" => "windows",
            "linux" => "linux",
            "macos" => "macos",
            "unix" | "posix" => "unix",
            _ => "unknown",
        };
    }
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_family = "unix") {
        "unix"
    } else {
        "unknown"
    }
}

/// The peer files of a folder-module directory declaring `module` — used for
/// the entry's own directory, where every file is its own module unless it
/// declares the entry's module (D78: peers declare one shared name), and for
/// a dependency's root peers (a bare `import dep`). `include_slow` is set
/// only for the folder of a `_slow` entry itself (the oracle's entry-sibling
/// scan); every import/library resolution passes `false`
/// ([M-d376-slow-suffix-folder-module-peer-merge]).
fn module_peer_files(dir: &Path, module: &str, include_slow: bool) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("cannot list the entry's directory {}", dir.display()))?;
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let included = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            if include_slow {
                slow_entry_peer_included(n)
            } else {
                peer_file_included(n)
            }
        });
        if !included {
            continue;
        }
        if module_line(&read_text(&path)?).as_deref() == Some(module) {
            out.push(path);
        }
    }
    Ok(out)
}

fn read_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let text = String::from_utf8(bytes)
        .with_context(|| format!("program source is not UTF-8: {}", path.display()))?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

/// Lexical normalization (`.`/`..` resolved) so the same file reached two
/// ways compares equal; no filesystem access, no symlink resolution.
fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        collect_dep_roots, discover_program_files, module_line, peer_active_for_target,
        rel_module_dir, rewrite_imports, scan_import_paths, stage_program, DepRoots,
    };
    use nova_driver_support::manifest::Manifest;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    fn test_dir() -> PathBuf {
        let root = std::env::var_os("NOVA_TEST_TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!("nova-driver-program-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn manifest(dir: &Path) -> Manifest {
        let text = "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \".\"\n";
        write(&dir.join("nova.toml"), text);
        nova_driver_support::manifest::parse_manifest(&dir.join("nova.toml"), dir).unwrap()
    }

    fn no_deps() -> DepRoots {
        DepRoots {
            roots: HashMap::new(),
        }
    }

    fn remove_dir(path: &Path) {
        if path.exists() {
            std::fs::remove_dir_all(path).unwrap();
        }
    }

    #[test]
    fn scan_finds_relative_qualified_and_export_imports() {
        let text = "module m.main\n\
                    import ./helper.{greet}\n\
                    import ../shared/util.{U}\n\
                    export import ./facade.{F}\n\
                    import std.fs.{read}\n\
                    import probe.net.http.{get}\n\
                    // import ./commented.{out}\n\
                    fn main() {}\n";
        let found = scan_import_paths(text);
        assert_eq!(
            found,
            vec![
                "./helper",
                "../shared/util",
                "./facade",
                "std.fs",
                "probe.net.http"
            ]
        );
    }

    #[test]
    fn module_line_reads_the_first_declaration() {
        assert_eq!(
            module_line("// comment\nmodule probe.helper\n\nfn f() {}\n"),
            Some("probe.helper".to_owned())
        );
        assert_eq!(module_line("fn main() {}\n"), None);
    }

    #[test]
    fn discovery_walks_folder_modules_and_skips_tests_and_aliens() {
        let dir = test_dir();
        let entry = dir.join("main.nv");
        write(
            &entry,
            "module probe.main\nimport ./helper.{greet}\nfn main() { println(greet()) }\n",
        );
        write(
            &dir.join("helper/a.nv"),
            "module probe.helper\nexport fn greet() -> int => 1\n",
        );
        write(
            &dir.join("helper/b.nv"),
            "module probe.helper\nexport fn other() -> int => 2\n",
        );
        write(
            &dir.join("helper/a_test.nv"),
            "module probe.helper\nfn t() {}\n",
        );
        // A sibling of the entry with its OWN module is not the program's.
        write(&dir.join("other.nv"), "module probe.other\nfn main() {}\n");
        let found = discover_program_files(&entry, &manifest(&dir), &no_deps()).unwrap();
        let sources: Vec<PathBuf> = found.files.iter().map(|f| f.source.clone()).collect();
        assert_eq!(
            sources,
            vec![dir.join("helper/a.nv"), dir.join("helper/b.nv")]
        );
        remove_dir(&dir);
    }

    #[test]
    fn discovery_includes_same_module_peers_of_the_entry() {
        let dir = test_dir();
        let entry = dir.join("one.nv");
        write(
            &entry,
            "module probe.shared\nfn main() { println(part()) }\n",
        );
        write(
            &dir.join("two.nv"),
            "module probe.shared\nexport fn part() -> int => 1\n",
        );
        write(&dir.join("alien.nv"), "module probe.alien\nfn main() {}\n");
        let found = discover_program_files(&entry, &manifest(&dir), &no_deps()).unwrap();
        let sources: Vec<PathBuf> = found.files.iter().map(|f| f.source.clone()).collect();
        assert_eq!(sources, vec![dir.join("two.nv")]);
        remove_dir(&dir);
    }

    #[test]
    fn staging_embed_manifest_bytes_do_not_overwrite_virtual_project_boundary() {
        let dir = test_dir();
        let entry = dir.join("main.nv");
        write(&entry, "fn bytes() -> []u8 => embed(\"nova.toml\")\n");
        let m = manifest(&dir);
        let original_manifest = std::fs::read(dir.join("nova.toml")).unwrap();
        let found = discover_program_files(&entry, &m, &no_deps()).unwrap();
        let stage = dir.join("stage");
        let staged = stage_program(&stage, &dir, &entry, &found).unwrap();
        let text = std::fs::read_to_string(staged).unwrap();
        let name = text.split('"').nth(1).unwrap();
        assert!(name.starts_with("__nova_embed_"), "{text}");
        assert_eq!(std::fs::read(stage.join(name)).unwrap(), original_manifest);
        assert_eq!(
            std::fs::read_to_string(stage.join("nova.toml")).unwrap(),
            "[workspace]\nmembers = []\n"
        );
        remove_dir(&dir);
    }

    #[test]
    fn staging_embed_absolute_in_package_path_is_relocated_without_reading_live_tree() {
        let dir = test_dir();
        let entry = dir.join("main.nv");
        let asset = dir.join("data.bin");
        write(&asset, "absolute resource");
        let absolute = asset.to_string_lossy().replace('\\', "/");
        write(
            &entry,
            &format!("fn bytes() -> []u8 => embed(\"{absolute}\")\n"),
        );
        let found = discover_program_files(&entry, &manifest(&dir), &no_deps()).unwrap();
        let stage = dir.join("stage");
        let staged = stage_program(&stage, &dir, &entry, &found).unwrap();
        let text = std::fs::read_to_string(staged).unwrap();
        let name = text.split('"').nth(1).unwrap();
        assert!(name.starts_with("__nova_embed_"), "{text}");
        assert_eq!(
            std::fs::read(stage.join(name)).unwrap(),
            b"absolute resource"
        );
        remove_dir(&dir);
    }

    #[test]
    fn staging_embed_symlink_cannot_escape_the_callers_package() {
        let dir = test_dir();
        let package = dir.join("package");
        let outside = dir.join("outside");
        let entry = package.join("main.nv");
        write(&entry, "fn bytes() -> []u8 => embed(\"link/data.bin\")\n");
        write(&outside.join("data.bin"), "must not copy");
        let m = manifest(&package);
        let link = package.join("link");
        #[cfg(windows)]
        {
            let output = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(link.to_string_lossy().replace('/', "\\"))
                .arg(outside.to_string_lossy().replace('/', "\\"))
                .output()
                .unwrap();
            assert!(output.status.success(), "junction setup: {:?}", output);
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let found = discover_program_files(&entry, &m, &no_deps()).unwrap();
        let stage = dir.join("stage");
        let error = stage_program(&stage, &package, &entry, &found)
            .unwrap_err()
            .to_string();
        assert!(error.contains("outside package root"), "{error}");
        assert!(!stage.join("link/data.bin").exists());
        assert_eq!(
            std::fs::read(outside.join("data.bin")).unwrap(),
            b"must not copy"
        );
        // Unlink the junction rather than letting recursive cleanup traverse it.
        #[cfg(windows)]
        std::fs::remove_dir(&link).unwrap();
        #[cfg(unix)]
        std::fs::remove_file(&link).unwrap();
        remove_dir(&dir);
    }

    #[test]
    fn staging_embed_parent_path_stays_relative_and_sources_stay_unchanged() {
        let dir = test_dir();
        let entry = dir.join("src/main.nv");
        let helper = dir.join("src/helper/helper.nv");
        write(&entry, "module probe.main\nimport ./helper.{help}\n");
        let text = "module probe.helper\nfn help() -> []u8 => embed(\"../assets/data.bin\")\n";
        write(&helper, text);
        write(&dir.join("src/assets/data.bin"), "parent resource");
        let found = discover_program_files(&entry, &manifest(&dir), &no_deps()).unwrap();
        let stage = dir.join("stage");
        stage_program(&stage, &dir, &entry, &found).unwrap();
        assert_eq!(
            std::fs::read(stage.join("src/assets/data.bin")).unwrap(),
            b"parent resource"
        );
        assert_eq!(
            std::fs::read_to_string(stage.join("src/helper/helper.nv")).unwrap(),
            text
        );
        assert_eq!(std::fs::read_to_string(&helper).unwrap(), text);
        remove_dir(&dir);
    }

    #[test]
    fn staging_embed_checks_the_callers_package_not_entry_or_workspace() {
        let dir = test_dir();
        let root = dir.join("consumer");
        let dep = dir.join("dependency");
        write(&dir.join("nova.toml"), "[workspace]\nmembers = []\n");
        write(&root.join("nova.toml"), "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \".\"\n[dependencies]\ndep = { path = \"../dependency\" }\n");
        write(
            &dep.join("nova.toml"),
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n[lib]\nsrc = \"src\"\n",
        );
        let entry = root.join("main.nv");
        write(&entry, "module probe.main\nimport dep.{bytes}\n");
        let dep_source = dep.join("src/dep.nv");
        let text = "module dep\nexport fn bytes() -> []u8 => embed(\"../assets/data.bin\")\n";
        write(&dep_source, text);
        write(&dep.join("assets/data.bin"), "dependency bytes");
        let m =
            nova_driver_support::manifest::parse_manifest(&root.join("nova.toml"), &root).unwrap();
        let found = discover_program_files(&entry, &m, &collect_dep_roots(&m)).unwrap();
        let stage = dir.join("stage");
        stage_program(&stage, &root, &entry, &found).unwrap();
        assert_eq!(
            std::fs::read(stage.join("_deps/assets/data.bin")).unwrap(),
            b"dependency bytes"
        );
        assert_eq!(std::fs::read_to_string(&dep_source).unwrap(), text);
        // The sibling is inside the workspace but OUTSIDE this dependency.
        write(&dir.join("outside.bin"), "must not copy");
        write(
            &dep_source,
            "module dep\nexport fn bytes() -> []u8 => embed(\"../../outside.bin\")\n",
        );
        let error = stage_program(&stage, &root, &entry, &found)
            .unwrap_err()
            .to_string();
        assert!(error.contains("outside package root"), "{error}");
        assert!(!stage.join("outside.bin").exists());
        remove_dir(&dir);
    }

    #[test]
    fn staging_embed_missing_directory_and_non_calls_do_not_sweep_files() {
        let dir = test_dir();
        let entry = dir.join("main.nv");
        let text = "module probe.main\n// embed(\"unrelated.txt\")\n/* embed(\"unrelated.txt\") */\nfn main() { ro s = \"embed(\\\"unrelated.txt\\\")\"; thing.embed(\"unrelated.txt\"); ro b = embed(\"absent.bin\"); ro d = embed(\"data\") }\n";
        write(&entry, text);
        write(&dir.join("unrelated.txt"), "must not copy");
        write(&dir.join("data/unrelated.txt"), "must not copy");
        let found = discover_program_files(&entry, &manifest(&dir), &no_deps()).unwrap();
        let stage = dir.join("stage");
        stage_program(&stage, &dir, &entry, &found).unwrap();
        assert!(!stage.join("unrelated.txt").exists());
        assert!(!stage.join("absent.bin").exists());
        assert!(stage.join("data").is_dir());
        assert_eq!(std::fs::read_dir(stage.join("data")).unwrap().count(), 0);
        assert!(std::fs::read_to_string(stage.join("main.nv"))
            .unwrap()
            .contains("__nova_missing_embed_"));
        assert_eq!(std::fs::read_to_string(&entry).unwrap(), text);
        remove_dir(&dir);
    }

    #[test]
    fn staging_embed_rejects_dependency_destination_collisions() {
        let dir = test_dir();
        let entry = dir.join("main.nv");
        write(&entry, "module probe.main\n");
        manifest(&dir);
        let mut files = Vec::new();
        for name in ["a", "b"] {
            let root = dir.join(name);
            manifest(&root);
            let source = root.join("src/module.nv");
            write(&source, "fn bytes() -> []u8 => embed(\"../data.bin\")\n");
            write(&root.join("data.bin"), name);
            files.push(super::ProgramFile {
                source,
                staged: format!("_deps/{name}/module.nv"),
            });
        }
        let discovery = super::Discovery {
            files,
            rewrites: HashMap::new(),
        };
        let error = stage_program(&dir.join("stage"), &dir, &entry, &discovery)
            .unwrap_err()
            .to_string();
        assert!(error.contains("destination collision"), "{error}");
        remove_dir(&dir);
    }

    #[test]
    fn staging_preserves_explicit_embed_assets_without_sweeping_directories() {
        let dir = test_dir();
        let entry = dir.join("main.nv");
        write(&entry, "module probe.main\nimport ./helper.{help}\n");
        let helper = dir.join("helper/helper.nv");
        let text = "module probe.helper\nro shell = embed(\"shell.tpl.c\")\nro cert = embed(\"certs/localhost_cert.pem\")\nro data = embed(\"assets/data.nv\")\n";
        write(&helper, text);
        write(&dir.join("helper/shell.tpl.c"), "shell bytes\n");
        write(
            &dir.join("helper/certs/localhost_cert.pem"),
            "public fixture bytes\n",
        );
        write(
            &dir.join("helper/assets/data.nv"),
            "not a module: embedded bytes\n",
        );
        write(&dir.join("helper/unreferenced.txt"), "must not be staged");
        write(&dir.join("helper/target/build.bin"), "must not be staged");
        let found = discover_program_files(&entry, &manifest(&dir), &no_deps()).unwrap();
        let stage = dir.join("stage");
        stage_program(&stage, &dir, &entry, &found).unwrap();
        assert_eq!(
            std::fs::read(stage.join("helper/shell.tpl.c")).unwrap(),
            b"shell bytes\n"
        );
        assert_eq!(
            std::fs::read(stage.join("helper/certs/localhost_cert.pem")).unwrap(),
            b"public fixture bytes\n"
        );
        let staged_helper = std::fs::read_to_string(stage.join("helper/helper.nv")).unwrap();
        let data_name = staged_helper
            .lines()
            .find(|s| s.starts_with("ro data"))
            .unwrap()
            .split('"')
            .nth(1)
            .unwrap();
        assert!(data_name.ends_with(".bin"));
        assert_eq!(
            std::fs::read(stage.join("helper").join(data_name)).unwrap(),
            b"not a module: embedded bytes\n"
        );
        assert!(!stage.join("helper/unreferenced.txt").exists());
        assert!(!stage.join("helper/target").exists());
        assert_eq!(std::fs::read_to_string(&helper).unwrap(), text);
        remove_dir(&dir);
    }

    #[test]
    fn staging_embed_str_shares_the_embed_door_and_skips_non_calls() {
        let dir = test_dir();
        let entry = dir.join("main.nv");
        write(&entry, "module probe.main\nimport ./helper.{help}\n");
        let helper = dir.join("helper/helper.nv");
        let text = r#"module probe.helper
// embed_str("unrelated.txt")
/* embed_str("unrelated.txt") */
ro s = "embed_str(\"unrelated.txt\")"
ro t = thing.embed_str("unrelated.txt")
ro a = embed_str("assets/text.txt")
ro c = "ok ${if flag { embed_str("assets/slot.txt") } else { "}" }} after"
ro d = "bytes ${embed("assets/slot.bin",).len()}"
ro e = "escaped \${embed_str(\"unrelated.txt\")}"
ro f = "${thing.embed_str("unrelated.txt")}"
ro b = embed_str("assets/other.txt",)
"#;
        write(&helper, text);
        write(&dir.join("helper/assets/text.txt"), "hello text\n");
        write(&dir.join("helper/assets/other.txt"), "second file");
        write(&dir.join("helper/assets/slot.txt"), "read in a slot");
        write(&dir.join("helper/assets/slot.bin"), "binary");
        write(&dir.join("helper/unrelated.txt"), "must not be staged");
        let found = discover_program_files(&entry, &manifest(&dir), &no_deps()).unwrap();
        let stage = dir.join("stage");
        stage_program(&stage, &dir, &entry, &found).unwrap();
        assert_eq!(
            std::fs::read(stage.join("helper/assets/text.txt")).unwrap(),
            b"hello text\n"
        );
        assert_eq!(
            std::fs::read(stage.join("helper/assets/other.txt")).unwrap(),
            b"second file"
        );
        assert_eq!(
            std::fs::read_to_string(stage.join("helper/helper.nv")).unwrap(),
            text
        );
        assert_eq!(
            std::fs::read(stage.join("helper/assets/slot.txt")).unwrap(),
            b"read in a slot"
        );
        assert_eq!(
            std::fs::read(stage.join("helper/assets/slot.bin")).unwrap(),
            b"binary"
        );
        assert!(!stage.join("helper/unrelated.txt").exists());
        remove_dir(&dir);
    }

    #[test]
    fn staging_mirrors_the_package_relative_layout() {
        let dir = test_dir();
        write(
            &dir.join("nova.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \"src\"\n",
        );
        let manifest =
            nova_driver_support::manifest::parse_manifest(&dir.join("nova.toml"), &dir).unwrap();
        let entry = dir.join("src/main.nv");
        let helper = dir.join("src/helper/helper.nv");
        write(&entry, "module probe.main\nimport ./helper.{help}\n");
        write(&helper, "module probe.helper\n");
        let stage = dir.join("stage");
        let discovery = discover_program_files(&entry, &manifest, &no_deps()).unwrap();
        let staged = stage_program(&stage, &dir.join("src"), &entry, &discovery).unwrap();
        assert_eq!(staged, stage.join("main.nv"));
        assert!(stage.join("helper/helper.nv").is_file());
        remove_dir(&dir);
    }

    #[test]
    fn dependency_modules_are_staged_one_directory_per_module_with_rewritten_imports() {
        let dir = test_dir();
        // The root package `probe` with a path dependency `dep`.
        let root = dir.join("root");
        let dep = dir.join("dep");
        write(
            &root.join("nova.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \".\"\n\
             [dependencies]\ndep = { path = \"../dep\" }\n",
        );
        write(
            &dep.join("nova.toml"),
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n[lib]\nsrc = \"src\"\n",
        );
        let entry = root.join("main.nv");
        write(
            &entry,
            "module probe.main\nimport dep.{greet}\nimport dep.types.{T}\n\
             fn main() { println(greet()) }\n",
        );
        write(
            &dep.join("src/dep.nv"),
            "module dep\nimport dep.types.{T}\nexport fn greet() -> int => 1\n",
        );
        write(
            &dep.join("src/types.nv"),
            "module dep.types\nexport type T { n int }\n",
        );
        // A test file of the dependency is not an interface.
        write(
            &dep.join("src/types_test.nv"),
            "module dep.types\nfn t() {}\n",
        );
        // A `_slow` root peer is a self-contained slow-lane entry, never
        // part of an importer's unit ([M-d376-slow-suffix-folder-module-peer-merge]).
        write(
            &dep.join("src/leak_test_slow.nv"),
            "module dep\nfn slow_lane() {}\n",
        );

        let root_manifest =
            nova_driver_support::manifest::parse_manifest(&root.join("nova.toml"), &root).unwrap();
        let deps = collect_dep_roots(&root_manifest);
        assert_eq!(deps.source_root("dep"), Some(dep.join("src").as_path()));

        let found = discover_program_files(&entry, &root_manifest, &deps).unwrap();
        let mut staged_paths: Vec<String> = found.files.iter().map(|f| f.staged.clone()).collect();
        staged_paths.sort();
        assert_eq!(
            staged_paths,
            vec!["_deps/dep/dep.nv", "_deps/dep/types/types.nv"]
        );

        let stage = dir.join("stage");
        let staged_entry = stage_program(&stage, &root, &entry, &found).unwrap();
        let staged_entry_text = std::fs::read_to_string(&staged_entry).unwrap();
        assert!(
            staged_entry_text.contains("import ./_deps/dep.{greet}"),
            "staged entry: {staged_entry_text}"
        );
        assert!(
            staged_entry_text.contains("import ./_deps/dep/types.{T}"),
            "staged entry: {staged_entry_text}"
        );
        // The dependency's own qualified import became relative between the
        // staged module directories.
        let staged_dep = std::fs::read_to_string(stage.join("_deps/dep/dep.nv")).unwrap();
        assert!(
            staged_dep.contains("import ./types.{T}"),
            "staged dep module: {staged_dep}"
        );
        // The user's sources keep their text byte for byte.
        assert!(std::fs::read_to_string(&entry)
            .unwrap()
            .contains("import dep.{greet}"));
        remove_dir(&dir);
    }

    #[test]
    fn staging_preserves_the_bom_of_rewritten_and_plain_copies() {
        let dir = test_dir();
        let root = dir.join("root");
        let dep = dir.join("dep");
        write(
            &root.join("nova.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \".\"\n\
             [dependencies]\ndep = { path = \"../dep\" }\n",
        );
        write(
            &dep.join("nova.toml"),
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n[lib]\nsrc = \".\"\n",
        );
        let entry = root.join("main.nv");
        // BOM on the importing entry AND on the imported dependency module.
        std::fs::write(
            &entry,
            b"\xef\xbb\xbfmodule probe.main\nimport dep.{greet}\nfn main() {}\n",
        )
        .unwrap();
        std::fs::write(
            &dep.join("dep.nv"),
            b"\xef\xbb\xbfmodule dep\nexport fn greet() -> int => 1\n",
        )
        .unwrap();
        let root_manifest =
            nova_driver_support::manifest::parse_manifest(&root.join("nova.toml"), &root).unwrap();
        let deps = collect_dep_roots(&root_manifest);
        let found = discover_program_files(&entry, &root_manifest, &deps).unwrap();
        let stage = dir.join("stage");
        let staged_entry = stage_program(&stage, &root, &entry, &found).unwrap();
        // The rewritten copy keeps its BOM and carries the rewritten import.
        let entry_bytes = std::fs::read(&staged_entry).unwrap();
        assert!(entry_bytes.starts_with(b"\xef\xbb\xbf"), "entry BOM lost");
        assert!(
            String::from_utf8_lossy(&entry_bytes).contains("import ./_deps/dep.{greet}"),
            "entry rewrite missing: {}",
            String::from_utf8_lossy(&entry_bytes)
        );
        // The plain copy is byte for byte the source.
        let staged_dep = std::fs::read(stage.join("_deps/dep/dep.nv")).unwrap();
        assert_eq!(
            staged_dep,
            b"\xef\xbb\xbfmodule dep\nexport fn greet() -> int => 1\n"
        );
        remove_dir(&dir);
    }

    #[test]
    fn peer_suffix_filter_matches_the_oracle_matrix() {
        // peer_active_for_target mirrors imports.rs (Plan 42.12 Ф.1).
        assert!(peer_active_for_target("util", "windows"));
        assert!(peer_active_for_target("util_windows", "windows"));
        assert!(!peer_active_for_target("util_linux", "windows"));
        assert!(!peer_active_for_target("util_windows", "linux"));
        assert!(peer_active_for_target("util_unix", "linux"));
        assert!(peer_active_for_target("util_posix", "macos"));
        assert!(peer_active_for_target("util_unix", "unix"));
        assert!(!peer_active_for_target("util_unix", "windows"));
        assert!(!peer_active_for_target("util_macos", "linux"));
    }

    #[test]
    fn rewrite_keeps_the_module_last_segment_for_ancestor_targets() {
        // A bare `..` loses the name, while `../dep` selects a child of the target.
        assert_eq!(
            rel_module_dir("_deps/dep/sub", "_deps/dep"),
            Some("../../dep".to_owned())
        );
        assert_eq!(
            rel_module_dir("_deps/dep/sub/nested", "_deps/dep"),
            Some("../../../dep".to_owned())
        );
        assert_eq!(
            rel_module_dir("", "_deps/dep/types"),
            Some("./_deps/dep/types".to_owned())
        );
        assert_eq!(
            rel_module_dir("_deps/dep", "_deps/dep/types"),
            Some("./types".to_owned())
        );
        assert_eq!(
            rel_module_dir("_deps/a/x", "_deps/b"),
            Some("../../b".to_owned())
        );
        assert_eq!(rel_module_dir("_deps/dep", "_deps/dep"), None);
    }

    #[test]
    fn rewritten_imports_resolve_to_the_original_staged_directory() {
        let root = test_dir();
        // Keep a namesake just below each ancestor: a short path may silently
        // select it, so testing existence or only the last segment is insufficient.
        let modules = [
            "",
            "_deps/dep",
            "_deps/dep/dep",
            "_deps/dep/sub",
            "_deps/dep/sub/sub",
            "_deps/dep/sub/nested/leaf",
            "_deps/other",
            "models",
            "models/models",
            "models/detail",
        ];
        for dir in modules {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for from in modules {
            for to in modules {
                let rel = rel_module_dir(from, to);
                if from == to || to.is_empty() {
                    assert_eq!(rel, None);
                    continue;
                }
                let rel = rel.unwrap();
                assert!(rel.starts_with("./") || rel.starts_with("../"));
                assert_eq!(Path::new(&rel).file_name(), Path::new(to).file_name());
                assert_eq!(
                    root.join(from).join(&rel).canonicalize().unwrap(),
                    root.join(to).canonicalize().unwrap(),
                    "{from} via {rel} must reach {to}"
                );
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn nested_reexport_keeps_the_ancestor_and_the_suffix() {
        let pairs = vec![("dep".to_owned(), "_deps/dep".to_owned())];
        assert_eq!(
            rewrite_imports(
                "  export import dep.{T} // forwarded\r\nimport dep as Root\n",
                "_deps/dep/sub/inner",
                &pairs,
            ),
            "  export import ../../../dep.{T} // forwarded\r\nimport ../../../dep as Root\n"
        );
    }

    #[test]
    fn rewrite_touches_only_the_listed_tokens_and_keeps_line_endings() {
        let text = "module probe.main\r\n\
                    import dep.types.{T}\r\n\
                    import std.fs.{read}\r\n\
                    // import dep.types.{T} in a comment stays\r\n\
                    fn main() {}\r\n";
        let pairs = vec![("dep.types".to_owned(), "_deps/dep/types".to_owned())];
        let rewritten = rewrite_imports(text, "", &pairs);
        assert!(rewritten.contains("import ./_deps/dep/types.{T}\r\n"));
        assert!(rewritten.contains("import std.fs.{read}\r\n"));
        assert!(rewritten.contains("// import dep.types.{T} in a comment stays\r\n"));
    }

    #[test]
    fn own_qualified_imports_are_rewritten_in_the_staged_copies_only() {
        // Registry №1924 carrier shape: the entry imports its own package's
        // modules by package-qualified path; the staged copy must carry the
        // relative spelling, the user's sources stay byte for byte.
        let dir = test_dir();
        write(
            &dir.join("nova.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \".\"\n",
        );
        let manifest =
            nova_driver_support::manifest::parse_manifest(&dir.join("nova.toml"), &dir).unwrap();
        let entry = dir.join("main.nv");
        write(
            &entry,
            "module probe.main\n\
             import probe.helper.{greet}\n\
             import probe.sub.util.{triple}\n\
             fn main() { println(greet()) }\n",
        );
        // A folder-module (the carrier of №1924) and a single-file module in
        // a subdirectory (cross-unit too).
        write(
            &dir.join("helper/helper.nv"),
            "module probe.helper\nexport fn greet() -> str => \"hi\"\n",
        );
        write(
            &dir.join("sub/util.nv"),
            "module probe.sub.util\nexport fn triple(x int) -> int => x * 3\n",
        );
        let found = discover_program_files(&entry, &manifest, &no_deps()).unwrap();
        let stage = dir.join("stage");
        let staged_entry = stage_program(&stage, &dir, &entry, &found).unwrap();
        let staged_entry_text = std::fs::read_to_string(&staged_entry).unwrap();
        assert!(
            staged_entry_text.contains("import ./helper.{greet}"),
            "staged entry: {staged_entry_text}"
        );
        assert!(
            staged_entry_text.contains("import ./sub/util.{triple}"),
            "staged entry: {staged_entry_text}"
        );
        // The user's sources keep their qualified spelling byte for byte.
        assert!(std::fs::read_to_string(&entry)
            .unwrap()
            .contains("import probe.helper.{greet}"));
        remove_dir(&dir);
    }

    #[test]
    fn own_qualified_import_from_a_nested_directory_spells_upward() {
        let dir = test_dir();
        write(
            &dir.join("nova.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \".\"\n",
        );
        let manifest =
            nova_driver_support::manifest::parse_manifest(&dir.join("nova.toml"), &dir).unwrap();
        let entry = dir.join("deep/inside/main.nv");
        write(
            &entry,
            "module probe.deep.inside\nimport probe.helper.{greet}\nfn main() {}\n",
        );
        write(
            &dir.join("helper/helper.nv"),
            "module probe.helper\nexport fn greet() -> str => \"hi\"\n",
        );
        let found = discover_program_files(&entry, &manifest, &no_deps()).unwrap();
        let stage = dir.join("stage");
        let staged_entry = stage_program(&stage, &dir, &entry, &found).unwrap();
        let staged_entry_text = std::fs::read_to_string(&staged_entry).unwrap();
        // Up two levels, ending on the module's last segment (274.11 E.10).
        assert!(
            staged_entry_text.contains("import ../../helper.{greet}"),
            "staged entry: {staged_entry_text}"
        );
        remove_dir(&dir);
    }

    #[test]
    fn same_unit_and_root_own_imports_are_not_rewritten() {
        // A module in the importing file's own directory shares the unit's
        // namespace (the seed groups one directory into one unit): no edge,
        // no rewrite. A qualified import of the package root has no last
        // segment to spell and keeps its text too (documented boundary).
        let dir = test_dir();
        write(
            &dir.join("nova.toml"),
            "[package]\nname = \"probe\"\nversion = \"0.1.0\"\n[lib]\nsrc = \".\"\n",
        );
        let manifest =
            nova_driver_support::manifest::parse_manifest(&dir.join("nova.toml"), &dir).unwrap();
        let entry = dir.join("main.nv");
        write(
            &entry,
            "module probe.main\n\
             import probe.peer.{same}\n\
             import probe.{root}\n\
             fn main() {}\n",
        );
        write(
            &dir.join("peer.nv"),
            "module probe.peer\nexport fn same() -> int => 1\n",
        );
        let found = discover_program_files(&entry, &manifest, &no_deps()).unwrap();
        assert!(
            found.rewrites.is_empty(),
            "no rewrite expected, got {:?}",
            found.rewrites
        );
        remove_dir(&dir);
    }
}
