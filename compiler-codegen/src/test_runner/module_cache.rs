// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{hash_map::DefaultHasher, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use nova_driver_support::fs_lock::{lock_exclusive, FileLock};

use super::{resolve_cc_absolute, rt_archive_compiler_fingerprint, run_with_timeout};

pub(super) struct ModuleSources {
    pub source_dir: PathBuf,
    dependencies: PathBuf,
    _lock: FileLock,
}

impl ModuleSources {
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let lock = lock_exclusive(&root.join("build.lock"))?;
        let source_dir = root.join("source");
        let dependencies = root.join("dependencies");
        fs::create_dir_all(&source_dir)?;
        fs::create_dir_all(&dependencies)?;
        Ok(Self { source_dir, dependencies, _lock: lock })
    }

    pub(super) fn dependency_profile(
        &self,
        compiler: &str,
        flags: &[OsString],
    ) -> io::Result<PathBuf> {
        // The preprocessor's dependency graph can change with any compiler
        // option, include path, forced include or compiler environment.
        let mut digest = DefaultHasher::new();
        compiler.hash(&mut digest);
        flags.hash(&mut digest);
        let path = self.dependencies.join(format!("{:016x}", digest.finish()));
        fs::create_dir_all(&path)?;
        Ok(path)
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

#[derive(Default)]
pub(super) struct DependencyHashes(HashMap<PathBuf, Option<u64>>);

impl DependencyHashes {
    pub(super) fn fingerprint(&mut self, depfile: &Path, source: &Path) -> Option<String> {
        let dependencies = fs::read_to_string(depfile).ok()?;
        let dependencies = dependencies.strip_prefix("nova:")?;
        let mut digest = DefaultHasher::new();
        let paths: BTreeSet<_> = make_words(dependencies).into_iter().collect();
        if paths.is_empty() { return None; }
        for path in paths {
            // The object key already hashes the generated source bytes.
            if Path::new(&path) == source { continue; }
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
