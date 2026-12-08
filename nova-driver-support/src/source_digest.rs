// SPDX-License-Identifier: MIT OR Apache-2.0

//! Content digest of a native source tree.
//!
//! Every native cache in the driver keys an OBJECT, and an object is
//! compiled from its translation unit PLUS every header that unit reaches.
//! A key that hashes only the top-level directory therefore serves a stale
//! object after a nested header changes: the runtime archive
//! (`target/rt-archive-cache`) hashed `nova_rt/*.{c,h}` and nothing below,
//! while `fs.c`/`net.c`/`process.c`/`eventloop.c` all include
//! `nova_rt/libuv/include/uv.h`. An edit to that header left the archive key
//! unchanged and the old objects were linked (registry 221.1, CX5).
//!
//! The rule this module enforces: hash CONTENT, of every matching file, at
//! every depth under the root, by relative path. No mtime shortcut -- a
//! stamp-based memo re-reads nothing when size and mtime agree, and a
//! same-size write inside the filesystem's timestamp granularity is exactly
//! the edit-poll-rebuild loop an agent runs.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use std::collections::hash_map::DefaultHasher;

/// Collect every file under `root` (recursively) whose extension is in
/// `extensions`, keyed by path relative to `root`. Sorted, so the traversal
/// order of the directory reads does not reach the digest.
///
/// `None` only when a directory cannot be listed or an entry cannot be
/// resolved — a caller treats it as "no cache", never as "same key".
pub fn source_files(root: &Path, extensions: &[&str]) -> Option<BTreeMap<PathBuf, PathBuf>> {
    let mut out = BTreeMap::new();
    let mut pending = vec![(root.to_path_buf(), PathBuf::new())];
    while let Some((dir, rel)) = pending.pop() {
        let entries = fs::read_dir(&dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = rel.join(entry.file_name());
            // A symlink is resolved to what it points at: a link to a
            // directory is walked, so the tree is what the compiler sees.
            let is_dir = fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false);
            if is_dir {
                pending.push((path, rel));
            } else if extension_is(&path, extensions) {
                out.insert(rel, path);
            }
        }
    }
    Some(out)
}

fn extension_is(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// Digest of the CONTENT of every matching file under `root`, each
/// contribution being the relative path followed by the bytes. Deterministic
/// across runs and independent of where `root` itself lives (the absolute
/// path is the caller's dimension, not the content's).
///
/// `None` when the tree cannot be listed or a file vanishes mid-read (a
/// concurrent checkout) — the caller must then miss, not reuse.
pub fn tree_digest(root: &Path, extensions: &[&str]) -> Option<String> {
    let mut h = DefaultHasher::new();
    "nova-tree-digest-v1".hash(&mut h);
    let files = source_files(root, extensions)?;
    files.len().hash(&mut h);
    for (rel, path) in &files {
        rel.to_string_lossy().hash(&mut h);
        let bytes = fs::read(path).ok()?;
        bytes.hash(&mut h);
    }
    Some(format!("{:016x}", h.finish()))
}

/// Environment variables that both cc drivers document as changing a
/// compilation's inputs (include search, forced defines, target). The
/// runtime archive and libuv are built by `cc`/`$CC` with the inherited
/// environment, so a change in any of them changes the objects while no
/// source file does. Names, not values: hashing the environment wholesale
/// would bust the cache on every unrelated variable.
pub const COMPILER_ENV_INPUTS: [&str; 10] = [
    "PATH",
    "CPATH",
    "C_INCLUDE_PATH",
    "INCLUDE",
    "SDKROOT",
    "MACOSX_DEPLOYMENT_TARGET",
    "GCC_EXEC_PREFIX",
    "COMPILER_PATH",
    "SOURCE_DATE_EPOCH",
    "CCC_OVERRIDE_OPTIONS",
];

/// Hash one named environment input into `h`. An unset variable hashes as
/// the unit type: "unset" and "empty" are different inputs to the drivers and
/// stay different here.
pub fn hash_env_input(h: &mut impl Hasher, name: &str, value: Option<&OsStr>) {
    name.hash(h);
    value.hash(h);
}

/// Hash every variable of [`COMPILER_ENV_INPUTS`], as read from the current
/// environment, into `h`.
pub fn hash_compiler_env(h: &mut impl Hasher) {
    for name in COMPILER_ENV_INPUTS {
        hash_env_input(h, name, std::env::var_os(name).as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "nova_source_digest_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&root);
        root
    }

    #[test]
    fn nested_header_changes_the_digest_same_size_and_all() {
        let root = scratch("nested");
        let deep = root.join("lib").join("include");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(root.join("a.h"), b"int a;").unwrap();
        std::fs::write(deep.join("uv.h"), b"int uv;").unwrap();
        let before = tree_digest(&root, &["c", "h"]).unwrap();

        // Nested, SAME LENGTH: an mtime/size shortcut would have to get this
        // right by timestamp alone; content does not rely on one.
        std::fs::write(deep.join("uv.h"), b"int uw;").unwrap();
        let after = tree_digest(&root, &["c", "h"]).unwrap();
        assert_ne!(before, after, "a nested header is part of the digest");

        // A file outside the extension filter is not an input.
        std::fs::write(deep.join("notes.txt"), b"not compiled").unwrap();
        assert_eq!(tree_digest(&root, &["c", "h"]).unwrap(), after);

        // A new matching file at any depth is an input.
        std::fs::write(deep.join("new.inc"), b"x").unwrap();
        assert_eq!(tree_digest(&root, &["c", "h"]).unwrap(), after);
        assert_ne!(tree_digest(&root, &["c", "h", "inc"]).unwrap(), after);

        std::fs::write(root.join("b.c"), b"int b;").unwrap();
        assert_ne!(tree_digest(&root, &["c", "h"]).unwrap(), after);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn digest_is_stable_across_runs_and_root_location() {
        let a = scratch("stable_a");
        let b = scratch("stable_b");
        for root in [&a, &b] {
            std::fs::create_dir_all(root.join("sub")).unwrap();
            std::fs::write(root.join("x.h"), b"int x;").unwrap();
            std::fs::write(root.join("sub").join("y.c"), b"int y;").unwrap();
        }
        let d1 = tree_digest(&a, &["c", "h"]).unwrap();
        assert_eq!(d1, tree_digest(&a, &["c", "h"]).unwrap(), "stable across runs");
        assert_eq!(d1, tree_digest(&b, &["c", "h"]).unwrap(), "root path is not content");

        std::fs::write(b.join("sub").join("y.c"), b"int z;").unwrap();
        assert_ne!(d1, tree_digest(&b, &["c", "h"]).unwrap());
        for root in [&a, &b] {
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn unreadable_tree_is_none_not_a_stable_key() {
        let root = scratch("missing");
        std::fs::remove_dir(&root).unwrap();
        assert!(tree_digest(&root, &["c", "h"]).is_none(), "no root -> no digest");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("x.h"), b"int x;").unwrap();
        assert!(tree_digest(&root, &["c", "h"]).is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn compiler_env_hash_follows_a_listed_variable_only() {
        let read = |inputs: &[(&str, Option<&str>)]| {
            let mut h = DefaultHasher::new();
            for (name, value) in inputs {
                hash_env_input(&mut h, name, value.map(OsStr::new));
            }
            h.finish()
        };
        let baseline_inputs: Vec<(&str, Option<&str>)> =
            COMPILER_ENV_INPUTS.iter().map(|n| (*n, Some("cx5_base"))).collect();
        let baseline = read(&baseline_inputs);
        assert_eq!(baseline, read(&baseline_inputs), "stable for equal inputs");
        for (index, name) in COMPILER_ENV_INPUTS.iter().enumerate() {
            let mut changed = baseline_inputs.clone();
            changed[index].1 = Some("cx5_other");
            assert_ne!(baseline, read(&changed), "`{name}` must reach the key");
            changed[index].1 = None;
            assert_ne!(baseline, read(&changed), "unset `{name}` differs from a value");
            changed[index].1 = Some("");
            assert_ne!(read(&changed), read(&baseline_inputs), "empty `{name}` is a value");
        }
        // The real reader covers the whole table.
        let mut direct = DefaultHasher::new();
        for name in COMPILER_ENV_INPUTS {
            hash_env_input(&mut direct, name, std::env::var_os(name).as_deref());
        }
        let mut via_env = DefaultHasher::new();
        hash_compiler_env(&mut via_env);
        assert_eq!(direct.finish(), via_env.finish());
    }
}
