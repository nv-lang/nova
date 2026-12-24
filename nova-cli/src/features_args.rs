//! D99 amendment 2026-12-15: the enabled feature set read by `feature.<name>`.
//!
//! An explicit `--features` list replaces `NOVA_FEATURES` outright; it never
//! adds to it. The list is written to that variable once, right after the
//! arguments are parsed and before any compilation starts, so the parser,
//! the import loader, the build cache key and every child process (test
//! executables, the Carina seed) all see one set. The library keeps a single
//! reader (`nova_codegen::imports::enabled_features`) and never mutates the
//! environment itself.

/// The `NOVA_FEATURES` value this process runs with, or `None` when the flag
/// is absent and the variable must stay as inherited.
///
/// Repeated flags form one list. An explicitly empty list (`--features=`) is
/// the empty set, even when the variable names features. Names are not
/// normalised here: both sources go through the same reader, which trims
/// them, drops empty ones and merges repeats.
pub fn effective_features_env(cli: &[String], env: Option<&str>) -> Option<String> {
    if cli.is_empty() {
        return None;
    }
    let _ = env;
    Some(cli.join(","))
}

/// Apply the flag to the process environment. No-op without `--features`.
pub fn apply(cli: &[String]) {
    if let Some(list) = effective_features_env(cli, std::env::var("NOVA_FEATURES").ok().as_deref()) {
        std::env::set_var("NOVA_FEATURES", list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D99: `NOVA_FEATURES=a` with `--features b` gives `{b}`.
    #[test]
    fn cli_replaces_env_outright() {
        let got = effective_features_env(&["b".to_string()], Some("a"));
        assert_eq!(got.as_deref(), Some("b"));
    }

    #[test]
    fn no_flag_keeps_env_untouched() {
        assert_eq!(effective_features_env(&[], Some("a,b")), None);
        assert_eq!(effective_features_env(&[], None), None);
    }

    /// D99: an empty list is the empty set.
    #[test]
    fn empty_list_is_the_empty_set_even_with_env() {
        assert_eq!(effective_features_env(&[String::new()], Some("a")).as_deref(), Some(""));
        assert_eq!(effective_features_env(&[String::new()], None).as_deref(), Some(""));
    }

    #[test]
    fn repeated_flags_form_one_list() {
        let got = effective_features_env(&["a".to_string(), "b".to_string()], None);
        assert_eq!(got.as_deref(), Some("a,b"));
    }

    /// A flag given beside an empty list stays in the list: the reader drops
    /// the empty name.
    #[test]
    fn empty_name_among_others_is_dropped_by_the_same_syntax() {
        let got = effective_features_env(&[String::new(), "a".to_string()], Some("z"));
        assert_eq!(got.as_deref(), Some(",a"));
    }
}
