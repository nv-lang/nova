// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{hash_map::DefaultHasher, HashMap};
use std::ffi::OsString;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use nova_driver_support::fs_lock::{lock_exclusive, FileLock};

use super::{resolve_cc_absolute, rt_archive_compiler_fingerprint, run_with_timeout};

pub(super) struct ModuleCache {
    pub source_dir: PathBuf,
    objects: PathBuf,
    _lock: FileLock,
}

impl ModuleCache {
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let lock = lock_exclusive(&root.join("build.lock"))?;
        let source_dir = root.join("source");
        let objects = root.join("objects");
        fs::create_dir_all(&source_dir)?;
        fs::create_dir_all(&objects)?;
        Ok(Self { source_dir, objects, _lock: lock })
    }

    pub(super) fn cached_object(
        &self,
        key: &str,
        hashes: &mut DependencyHashes,
    ) -> Option<PathBuf> {
        let obj = self.objects.join(format!("{key}.o"));
        let depfile = obj.with_extension("d");
        let stored = fs::read_to_string(obj.with_extension("hash")).ok()?;
        let current = hashes.fingerprint(&depfile)?;
        (stored == current && obj.is_file()).then_some(obj)
    }

    pub(super) fn store_object(
        &self,
        key: &str,
        obj: &Path,
        hashes: &mut DependencyHashes,
    ) -> io::Result<()> {
        let depfile = obj.with_extension("d");
        let Some(fingerprint) = hashes.fingerprint(&depfile) else {
            return Ok(());
        };
        let destination = self.objects.join(format!("{key}.o"));
        let stamp = destination.with_extension("hash");
        // Publish the stamp last. An interrupted write is a cache miss.
        match fs::remove_file(&stamp) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::copy(obj, &destination)?;
        fs::copy(&depfile, destination.with_extension("d"))?;
        write_if_changed(&stamp, fingerprint.as_bytes())
    }
}

pub(super) fn write_if_changed(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::read(path).is_ok_and(|previous| previous == bytes) {
        return Ok(());
    }
    let pending = path.with_extension("pending");
    fs::write(&pending, bytes)?;
    #[cfg(windows)]
    if path.exists() {
        fs::remove_file(path)?;
    }
    fs::rename(pending, path)
}

pub(super) fn compiler_fingerprint(
    compiler: &Path,
    env: &[(OsString, OsString)],
    timeout: std::time::Duration,
) -> Option<String> {
    let compiler_path = resolve_cc_absolute(compiler.to_str()?);
    let mut command = Command::new(compiler);
    if !env.is_empty() {
        command.env_clear().envs(env.iter().cloned());
    }
    command.arg("--version");
    let report = run_with_timeout(command, timeout).ok()?;
    if !report.status?.success() {
        return None;
    }
    let mut digest = DefaultHasher::new();
    compiler_path.hash(&mut digest);
    rt_archive_compiler_fingerprint(&compiler_path)?.hash(&mut digest);
    report.stdout.hash(&mut digest);
    report.stderr.hash(&mut digest);
    std::env::current_dir().ok()?.hash(&mut digest);
    // Include search paths and environment variables documented by both
    // drivers as changing compilation inputs.
    if env.is_empty() {
        for name in [
            "PATH", "CPATH", "C_INCLUDE_PATH", "INCLUDE", "SDKROOT",
            "MACOSX_DEPLOYMENT_TARGET", "GCC_EXEC_PREFIX", "COMPILER_PATH",
            "SOURCE_DATE_EPOCH", "CCC_OVERRIDE_OPTIONS",
        ] {
            std::env::var_os(name).hash(&mut digest);
        }
    } else {
        env.hash(&mut digest);
    }
    Some(format!("{:016x}", digest.finish()))
}

pub(super) fn object_key(
    compiler: &str,
    source: &str,
    common_h: &str,
    flags: &[String],
    includes: &[PathBuf],
    force_includes: &[PathBuf],
    path: &Path,
) -> String {
    let mut digest = DefaultHasher::new();
    ("nova-module-object-v1", compiler, source, common_h, flags, includes, force_includes, path)
        .hash(&mut digest);
    format!("{:016x}", digest.finish())
}

#[derive(Default)]
pub(super) struct DependencyHashes(HashMap<PathBuf, Option<u64>>);

impl DependencyHashes {
    fn fingerprint(&mut self, depfile: &Path) -> Option<String> {
        let dependencies = fs::read_to_string(depfile).ok()?;
        let dependencies = dependencies.strip_prefix("nova:")?;
        let mut digest = DefaultHasher::new();
        for path in make_words(dependencies) {
            let hash = self.0.entry(PathBuf::from(&path)).or_insert_with(|| {
                let content = fs::read(&path).ok()?;
                let mut file = DefaultHasher::new();
                content.hash(&mut file);
                Some(file.finish())
            });
            path.hash(&mut digest);
            (*hash)?.hash(&mut digest);
        }
        Some(format!("{:016x}", digest.finish()))
    }
}

fn make_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match (ch, chars.peek().copied()) {
            ('\\', Some('\r' | '\n')) => {
                if chars.next() == Some('\r') && chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            ('\\', Some(' ' | '\t' | '#' | '\\')) | ('$', Some('$')) => {
                word.push(chars.next().expect("escaped character"));
            }
            (ch, _) if ch.is_ascii_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            (ch, _) => word.push(ch),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}
