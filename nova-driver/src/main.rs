use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::Command;

mod carina_build;
mod embed_stage;
mod program;

#[derive(Parser)]
#[command(name = "nova", version, about = "Nova language CLI")]
#[allow(dead_code)]
struct Cli {
    #[arg(long, global = true, default_value = "auto", value_parser = ["auto", "always", "never"])]
    color: String,
    #[arg(long = "strict-effects", global = true)]
    strict_effects: bool,
    #[arg(long = "verify", global = true)]
    verify: bool,
    #[arg(long = "no-field-cache", global = true)]
    no_field_cache: bool,
    #[arg(long = "no-field-cache-licm", global = true)]
    no_field_cache_licm: bool,
    #[arg(long = "no-field-cache-pure", global = true)]
    no_field_cache_pure: bool,
    #[arg(long = "no-field-cache-chain", global = true)]
    no_field_cache_chain: bool,
    #[arg(long = "no-field-cache-ipa", global = true)]
    no_field_cache_ipa: bool,
    #[arg(long = "field-cache-threshold", global = true, value_name = "N")]
    field_cache_threshold: Option<usize>,
    #[arg(long = "field-cache-licm-threshold", global = true, value_name = "N")]
    field_cache_licm_threshold: Option<usize>,
    #[arg(long = "field-cache-pure-threshold", global = true, value_name = "N")]
    field_cache_pure_threshold: Option<usize>,
    #[arg(long = "field-cache-chain-threshold", global = true, value_name = "N")]
    field_cache_chain_threshold: Option<usize>,
    #[arg(long = "field-cache-max", global = true, value_name = "N")]
    field_cache_max: Option<usize>,
    #[arg(long = "field-cache-licm-max", global = true, value_name = "N")]
    field_cache_licm_max: Option<usize>,
    #[arg(long = "field-cache-chain-depth", global = true, value_name = "N")]
    field_cache_chain_depth: Option<usize>,
    #[arg(long = "field-cache-ipa-iter", global = true, value_name = "N")]
    field_cache_ipa_iter: Option<usize>,
    #[command(subcommand)]
    command: Option<CommandLine>,
}

#[derive(Subcommand)]
enum CommandLine {
    Build {
        file: PathBuf,
        #[arg(short = 'o')]
        output: Option<PathBuf>,
        #[arg(long, default_value = "dev", value_parser = ["dev", "release"])]
        mode: String,
        #[arg(long, default_value = "auto", value_parser = ["auto", "clang", "msvc", "gcc"])]
        toolchain: String,
        #[arg(long)]
        vcvars: Option<PathBuf>,
        #[arg(long)]
        clang: Option<PathBuf>,
        #[arg(long, default_value_t = 120)]
        timeout: u64,
        #[arg(long = "keep-artifacts")]
        keep_artifacts: bool,
        #[arg(long = "mono-depth")]
        mono_depth: Option<usize>,
        #[arg(long, value_parser = ["checked", "optimized"])]
        contracts: Option<String>,
    },
}

fn main() {
    match dispatch() {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("nova: {error:#}");
            std::process::exit(1);
        }
    }
}

/// The Registry-2093 door (the silent-handle class, No575/No578): the Carina
/// build path does not implement strict effects (plan 274.17), so asking for
/// the mode must be refused BY NAME instead of being parsed and dropped. The
/// RAW arguments are judged, not the parsed command: the parse in `dispatch`
/// slices from the subcommand, so a flag standing BEFORE `build` never
/// reaches clap at all, and one standing after it lands in a field the build
/// call never reads -- both positions were silent. Called only on the Carina
/// build path; every delegated command (check/test/... and every non-Windows
/// host) keeps the flag: the Oracle paths implement it.
fn refuse_strict_effects_on_carina_build(raw: &[std::ffi::OsString]) -> Result<()> {
    if raw.iter().any(|arg| arg == "--strict-effects") {
        return Err(anyhow!(
            "--strict-effects is not supported by the Carina build path (plan 274.17)"
        ));
    }
    Ok(())
}

fn dispatch() -> Result<i32> {
    let raw: Vec<_> = std::env::args_os().skip(1).collect();
    let command_index = selected_command(&raw);
    if command_index.is_none() || !cfg!(target_os = "windows") {
        return delegate(&raw);
    }
    if raw[command_index.unwrap()..]
        .iter()
        .any(|arg| arg == "--help" || arg == "-h")
    {
        return delegate(&raw);
    }
    // Registry 2093: refuse the mode the Carina build does not implement, in
    // either flag position, before any parsing drops it (the door's doc).
    refuse_strict_effects_on_carina_build(&raw)?;
    let parsed = Cli::try_parse_from(
        std::iter::once("nova".into()).chain(raw[command_index.unwrap()..].iter().cloned()),
    )?;
    match parsed.command {
        Some(CommandLine::Build {
            file,
            output,
            mode,
            toolchain,
            vcvars,
            clang,
            timeout,
            keep_artifacts,
            mono_depth,
            contracts,
        }) => {
            carina_build::build(
                &file,
                output.as_deref(),
                &mode,
                &toolchain,
                vcvars.as_deref(),
                clang.as_deref(),
                timeout,
                keep_artifacts,
                mono_depth,
                contracts.as_deref().unwrap_or("checked"),
            )?;
            Ok(0)
        }
        None => delegate(&raw),
    }
}

fn selected_command(args: &[std::ffi::OsString]) -> Option<usize> {
    const VALUE_OPTIONS: &[&str] = &[
        "--color",
        "--field-cache-threshold",
        "--field-cache-licm-threshold",
        "--field-cache-pure-threshold",
        "--field-cache-chain-threshold",
        "--field-cache-max",
        "--field-cache-licm-max",
        "--field-cache-chain-depth",
        "--field-cache-ipa-iter",
    ];
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let value = arg.to_string_lossy();
        if value == "--" {
            return None;
        }
        if value.starts_with('-') {
            if VALUE_OPTIONS.iter().any(|option| value == *option) {
                index += 2; // its following value is not the subcommand
                continue;
            }
            index += 1;
            continue;
        }
        return (value == "build").then_some(index);
    }
    None
}

fn delegate(args: &[std::ffi::OsString]) -> Result<i32> {
    let executable = std::env::var_os("NOVA_COMPAT_PATH")
        .map(PathBuf::from)
        .unwrap_or(std::env::current_exe()?.with_file_name(if cfg!(windows) {
            "nova-compat.exe"
        } else {
            "nova-compat"
        }));
    if !executable.is_file() {
        return Err(anyhow!(
            "compatibility CLI is missing: {}",
            executable.display()
        ));
    }
    let current = std::env::current_exe()
        .context("could not identify the nova driver executable")?
        .canonicalize()?;
    let target = executable.canonicalize()?;
    if current == target {
        return Err(anyhow!(
            "compatibility CLI resolves to the nova driver itself: {}",
            target.display()
        ));
    }
    let status = Command::new(&executable)
        .args(args)
        .status()
        .with_context(|| format!("could not start compatibility CLI {}", executable.display()))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::selected_command;
    use std::ffi::OsString;

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn selects_build_after_global_options_and_skips_option_values() {
        assert_eq!(
            selected_command(&args(&[
                "--strict-effects",
                "--color",
                "always",
                "build",
                "main.nv"
            ])),
            Some(3)
        );
        assert_eq!(
            selected_command(&args(&["--field-cache-threshold", "8", "build", "main.nv"])),
            Some(2)
        );
    }

    #[test]
    fn positional_build_word_does_not_capture_other_commands() {
        assert_eq!(
            selected_command(&args(&["test", "--filter", "build"])),
            None
        );
        assert_eq!(selected_command(&args(&["--version"])), None);
    }
}

#[cfg(test)]
mod strict_effects_refusal_tests {
    use super::refuse_strict_effects_on_carina_build;
    use std::ffi::OsString;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    /// Registry 2093, position 1: the flag AFTER `build` was parsed into a
    /// field the build call never read -- silent acceptance.
    #[test]
    fn flag_after_build_is_refused_by_name() {
        let raw = args(&["build", "hello.nv", "--strict-effects"]);
        let err = refuse_strict_effects_on_carina_build(&raw).unwrap_err();
        assert!(
            format!("{:#}", err)
                .contains("--strict-effects is not supported by the Carina build path"),
            "the refusal must name the flag and the path: {err}"
        );
    }

    /// Registry 2093, position 2: the flag BEFORE `build` was dropped by the
    /// argument slice before clap ever saw it -- silent acceptance too.
    #[test]
    fn flag_before_build_is_refused_by_name() {
        let raw = args(&["--strict-effects", "build", "hello.nv"]);
        let err = refuse_strict_effects_on_carina_build(&raw).unwrap_err();
        assert!(
            format!("{:#}", err)
                .contains("--strict-effects is not supported by the Carina build path"),
            "the refusal must name the flag and the path: {err}"
        );
    }

    /// The control: a build WITHOUT the flag passes this door untouched --
    /// the refusal is the flag's, not the path's.
    #[test]
    fn plain_build_passes_the_door() {
        let raw = args(&["build", "hello.nv", "-o", "hello.exe"]);
        assert!(refuse_strict_effects_on_carina_build(&raw).is_ok());
    }
}
